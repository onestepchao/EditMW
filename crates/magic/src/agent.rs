//! Port of `Magic/MagicAgent.swift` tailored for Windows **Codex CLI** (`codex exec --json`)
//! as the primary AI agent, plus Local offline Magic and optional Claude Code CLI.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use editroom_analysis::data_subdir;
use editroom_core::{ClipKind, Project};
use editroom_mcp::{
    agent_color_hex, codex_uses_custom_provider, default_home_dir, find_antigravity_cli,
    find_claude_cli, find_codex_cli, McpBackend, McpServer,
};
use editroom_media::MediaStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::auto_planner::{run_local_magic, MagicReplayStep};
use crate::local_brain::parse_local_recipe;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MagicTab {
    Codex,
    Gemini,
    Local,
    Claude,
}

impl MagicTab {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Gemini => "Gemini",
            Self::Local => "Local",
            Self::Claude => "Claude",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MagicPointers {
    pub playhead: f64,
    #[serde(default)]
    pub selected: Vec<String>,
    #[serde(default)]
    pub in_point: Option<f64>,
    #[serde(default)]
    pub out_point: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MagicNote {
    pub agent: MagicTab,
    pub text: String,
    pub changed: bool,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MagicStatus {
    pub running: bool,
    pub tab: Option<MagicTab>,
    pub status: Option<String>,
    pub note: Option<MagicNote>,
    pub error: Option<String>,
    pub tool_calls: usize,
    pub elapsed_sec: f64,
    pub replay_steps: Vec<MagicReplayStep>,
}

impl Default for MagicStatus {
    fn default() -> Self {
        Self {
            running: false,
            tab: None,
            status: None,
            note: None,
            error: None,
            tool_calls: 0,
            elapsed_sec: 0.0,
            replay_steps: Vec::new(),
        }
    }
}

/// Builds the exact editor brief sent to Codex CLI / Claude Code over stdin.
pub fn build_agent_brief(request: &str, project: &Project, ptr: &MagicPointers) -> String {
    let ask = request.trim();
    let visual_count = project.clips.iter().filter(|c| c.kind != ClipKind::Audio).count();
    let has_edit = visual_count > 0;

    let mut lines: Vec<String> = Vec::new();
    lines.push(
        "You're the video editor inside EditMW on Windows. Use only the editmw MCP tools, and don't stop \
         to ask questions: nobody can answer until you finish. If what they wrote isn't about the video \
         (just a question or chat), answer concisely without changing the timeline."
            .into(),
    );

    if ask.is_empty() {
        lines.push(if has_edit {
            "They didn't ask for anything specific: polish and tighten the current timeline like a skilled editor.".into()
        } else {
            "They didn't ask for anything specific: build the best short video from the media library.".into()
        });
    } else {
        lines.push(format!("What they asked for: \"{ask}\""));
    }

    if has_edit {
        lines.push(format!(
            "The timeline already has an edit ({visual_count} visual clips, {:.1}s total). Work on that edit \
             unless they asked to start over.",
            project.duration()
        ));
    } else {
        lines.push("The timeline is empty: build the cut from the media library.".into());
    }

    let mut where_lines = Vec::new();
    where_lines.push(format!("- Playhead: {:.2}s", ptr.playhead));
    if !ptr.selected.is_empty() {
        where_lines.push(format!("- Selected clip IDs: {}", ptr.selected.join(", ")));
    }
    if let (Some(a), Some(b)) = (ptr.in_point, ptr.out_point) {
        where_lines.push(format!("- In/out range: {a:.2}s to {b:.2}s"));
    }
    lines.push(format!(
        "Editor state when asked:\n{}\nUse playhead/selection/range only when their words point at them (e.g. \"here\", \"this clip\", @playhead, @selected, @in-out).",
        where_lines.join("\n")
    ));

    lines.push(
        "Your edits go into a hidden draft that is committed onto the timeline as a single undoable step when \
         you finish. Start with get_project and list_media; use analyze_media, look_at_media, search_media, \
         and get_frame to inspect footage; save notes with note_media. When finished, reply in 1-2 short plain \
         sentences saying what you changed (no raw UUIDs)."
            .into(),
    );

    lines.join("\n\n")
}

/// Human-friendly verb shown in the Magic pill while an AI calls an MCP tool.
pub fn describe_tool_activity(tool: &str) -> &'static str {
    match tool {
        "list_media" | "get_project" | "list_looks" => "reading",
        "look_at_media" => "watching",
        "note_media" => "noting",
        "analyze_media" => "studying",
        "get_transcript" => "listening",
        "add_clip" | "trim_clip" | "move_clip" | "split_clip" | "delete_clips" | "remove_range" | "set_sequence" | "add_track" => "cutting",
        "set_grade" => "grading",
        "add_title" | "set_title_style" => "titling",
        "search_media" => "searching",
        "set_marker" | "delete_markers" | "set_in_out" => "marking",
        "set_audio" | "set_transition" => "finishing",
        "get_frame" | "playback" | "history" => "checking",
        _ => "editing",
    }
}

/// Parses one JSONL line emitted by `codex exec --json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodexStreamEvent {
    ToolStarted(String),
    AgentMessage(String),
    Failed(String),
    Other,
}

pub fn parse_codex_jsonl_line(line: &str) -> CodexStreamEvent {
    let Ok(val) = serde_json::from_str::<Value>(line) else {
        return CodexStreamEvent::Other;
    };
    let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let item = val.get("item");
    let item_type = item.and_then(|i| i.get("type")).and_then(|v| v.as_str()).unwrap_or("");

    match (ev_type, item_type) {
        ("item.started", "mcp_tool_call") => {
            let tool = item
                .and_then(|i| i.get("tool"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            CodexStreamEvent::ToolStarted(tool)
        }
        ("item.completed", "agent_message") => {
            let txt = item
                .and_then(|i| i.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if txt.is_empty() {
                CodexStreamEvent::Other
            } else {
                CodexStreamEvent::AgentMessage(txt)
            }
        }
        ("turn.failed", _) => {
            let msg = val
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("Codex stopped unexpectedly.")
                .to_string();
            CodexStreamEvent::Failed(msg)
        }
        ("error", _) => {
            let msg = val
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("Codex error.")
                .to_string();
            CodexStreamEvent::Failed(msg)
        }
        _ => CodexStreamEvent::Other,
    }
}

/// Manages active Magic runs (Local offline planner, Codex CLI, or Claude Code CLI).
pub struct MagicRunner {
    status: Arc<Mutex<MagicStatus>>,
    cancel_flag: Arc<AtomicBool>,
    active_child: Arc<Mutex<Option<u32>>>, // child PID for clean cancellation
    active_draft_token: Arc<Mutex<Option<String>>>,
}

impl Default for MagicRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl MagicRunner {
    pub fn new() -> Self {
        Self {
            status: Arc::new(Mutex::new(MagicStatus::default())),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            active_child: Arc::new(Mutex::new(None)),
            active_draft_token: Arc::new(Mutex::new(None)),
        }
    }

    pub fn status(&self) -> MagicStatus {
        self.status.lock().clone()
    }

    pub fn clear_note(&self) {
        let mut st = self.status.lock();
        st.note = None;
        st.error = None;
        st.replay_steps.clear();
    }

    pub fn stop(&self, mcp: &McpServer) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        if let Some(token) = self.active_draft_token.lock().take() {
            mcp.drafts.close(&token);
        }
        if let Some(pid) = self.active_child.lock().take() {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let mut st = self.status.lock();
        st.running = false;
        st.status = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        tab: MagicTab,
        request: String,
        model: Option<String>,
        effort: Option<String>,
        pointers: MagicPointers,
        mcp: Arc<McpServer>,
        backend: Arc<dyn McpBackend>,
        media: Arc<MediaStore>,
    ) -> Result<MagicStatus, String> {
        {
            let st = self.status.lock();
            if st.running {
                return Err("A Magic edit is already running.".into());
            }
        }
        self.cancel_flag.store(false, Ordering::SeqCst);

        let initial = MagicStatus {
            running: true,
            tab: Some(tab),
            status: Some(format!("{} is starting…", tab.display_name())),
            note: None,
            error: None,
            tool_calls: 0,
            elapsed_sec: 0.0,
            replay_steps: Vec::new(),
        };
        *self.status.lock() = initial.clone();

        let status_arc = Arc::clone(&self.status);
        let cancel_arc = Arc::clone(&self.cancel_flag);
        let child_arc = Arc::clone(&self.active_child);
        let draft_tok_arc = Arc::clone(&self.active_draft_token);

        std::thread::Builder::new()
            .name("editmw-magic".into())
            .spawn(move || {
                let t0 = Instant::now();
                let res = match tab {
                    MagicTab::Local => run_local_worker(
                        &request,
                        &backend,
                        &media,
                        &status_arc,
                        t0,
                    ),
                    MagicTab::Codex => run_codex_worker(
                        &request,
                        model.as_deref(),
                        effort.as_deref(),
                        &pointers,
                        &mcp,
                        &backend,
                        &status_arc,
                        &cancel_arc,
                        &child_arc,
                        &draft_tok_arc,
                        t0,
                    ),
                    MagicTab::Gemini => run_gemini_worker(
                        &request,
                        model.as_deref(),
                        effort.as_deref(),
                        &pointers,
                        &mcp,
                        &backend,
                        &status_arc,
                        &cancel_arc,
                        &child_arc,
                        &draft_tok_arc,
                        t0,
                    ),
                    MagicTab::Claude => run_claude_worker(
                        &request,
                        model.as_deref(),
                        effort.as_deref(),
                        &pointers,
                        &mcp,
                        &backend,
                        &status_arc,
                        &cancel_arc,
                        &child_arc,
                        &draft_tok_arc,
                        t0,
                    ),
                };

                let elapsed = t0.elapsed().as_secs_f64();
                let mut st = status_arc.lock();
                st.running = false;
                st.status = None;
                st.elapsed_sec = elapsed;
                if cancel_arc.load(Ordering::Relaxed) {
                    st.error = None;
                    return;
                }
                match res {
                    Ok((note, steps)) => {
                        st.note = Some(note);
                        st.replay_steps = steps;
                        st.error = None;
                    }
                    Err(e) => {
                        st.error = Some(e);
                    }
                }
            })
            .map_err(|e| format!("failed to spawn Magic worker: {e}"))?;

        Ok(initial)
    }
}

fn run_local_worker(
    request: &str,
    backend: &Arc<dyn McpBackend>,
    media: &Arc<MediaStore>,
    status_arc: &Arc<Mutex<MagicStatus>>,
    t0: Instant,
) -> Result<(MagicNote, Vec<MagicReplayStep>), String> {
    {
        let mut st = status_arc.lock();
        st.status = Some("Local is planning…".into());
    }
    let (project, _) = backend.project_snapshot();
    let recipe = parse_local_recipe(request, &project.assets);
    let (updated, steps, note_text) = run_local_magic(&project, media, &recipe)?;
    let changed = updated != project;
    if changed {
        let committed = updated.clone();
        backend.mutate_project(Box::new(move |p| {
            *p = committed;
        }))?;
    }
    let elapsed = t0.elapsed().as_secs_f64();
    let note = MagicNote {
        agent: MagicTab::Local,
        text: note_text,
        changed,
        detail: format!("Offline · {:.1}s", elapsed),
    };
    Ok((note, steps))
}

#[allow(clippy::too_many_arguments)]
fn run_codex_worker(
    request: &str,
    model: Option<&str>,
    effort: Option<&str>,
    pointers: &MagicPointers,
    mcp: &Arc<McpServer>,
    backend: &Arc<dyn McpBackend>,
    status_arc: &Arc<Mutex<MagicStatus>>,
    cancel_arc: &Arc<AtomicBool>,
    child_arc: &Arc<Mutex<Option<u32>>>,
    draft_tok_arc: &Arc<Mutex<Option<String>>>,
    t0: Instant,
) -> Result<(MagicNote, Vec<MagicReplayStep>), String> {
    let home = default_home_dir();
    let cli = find_codex_cli(&home)
        .ok_or_else(|| "Codex CLI (`codex`) was not found on PATH or in %APPDATA%\\npm.".to_string())?;
    let (project, _) = backend.project_snapshot();
    let draft = mcp.drafts.open(project.clone(), pointers.playhead);
    let token = draft.lock().token.clone();
    *draft_tok_arc.lock() = Some(token.clone());

    let draft_url = format!("{}?draft={token}", mcp.endpoint());
    let work_dir = data_subdir("Magic");
    let brief = build_agent_brief(request, &project, pointers);

    let mut args: Vec<String> = vec![
        "exec".into(),
        "--json".into(),
        "--ephemeral".into(),
        "--skip-git-repo-check".into(),
        "-s".into(),
        "read-only".into(),
        "-C".into(),
        work_dir.to_string_lossy().into_owned(),
        "-c".into(),
        format!("mcp_servers.editmw.url=\"{draft_url}\""),
        "-c".into(),
        "mcp_servers.editmw.tool_timeout_sec=300".into(),
        "-c".into(),
        "mcp_servers.editmw.startup_timeout_sec=30".into(),
        "-c".into(),
        "approval_policy=\"never\"".into(),
    ];
    if !codex_uses_custom_provider(&home) {
        args.push("--ignore-user-config".into());
    }
    if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
        args.push("-m".into());
        args.push(m.to_string());
    }
    if let Some(e) = effort.filter(|s| !s.trim().is_empty()) {
        args.push("-c".into());
        args.push(format!("model_reasoning_effort=\"{e}\""));
    }
    args.push("-".into());

    {
        let mut st = status_arc.lock();
        st.status = Some("Codex is thinking…".into());
    }

    let mut child = spawn_cli(&cli, &args, &work_dir)?;
    *child_arc.lock() = Some(child.id());

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(brief.as_bytes());
    }

    let mut last_message = String::new();
    let mut failure: Option<String> = None;

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if cancel_arc.load(Ordering::Relaxed) {
                break;
            }
            match parse_codex_jsonl_line(&line) {
                CodexStreamEvent::ToolStarted(tool) => {
                    let verb = describe_tool_activity(&tool);
                    let mut st = status_arc.lock();
                    st.tool_calls += 1;
                    st.status = Some(format!("Codex is {verb}…"));
                    st.elapsed_sec = t0.elapsed().as_secs_f64();
                }
                CodexStreamEvent::AgentMessage(msg) => {
                    last_message = msg;
                }
                CodexStreamEvent::Failed(err) => {
                    failure = Some(err);
                }
                CodexStreamEvent::Other => {}
            }
        }
    }

    let mut stderr_text = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = std::io::Read::read_to_string(&mut stderr, &mut stderr_text);
    }
    let exit_status = child.wait().map_err(|e| e.to_string())?;
    *child_arc.lock() = None;
    *draft_tok_arc.lock() = None;
    let closed_draft = mcp.drafts.close(&token);

    if cancel_arc.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }

    let (changed, final_proj, replay_steps) = if let Some(d) = closed_draft {
        let g = d.lock();
        let steps: Vec<MagicReplayStep> = g
            .steps
            .iter()
            .map(|s| MagicReplayStep {
                agent: "Codex".into(),
                color: agent_color_hex("Codex"),
                tool: s.tool.clone(),
                label: s.label.clone(),
                clip_id: s.clip_id.map(|u| u.to_string().to_uppercase()),
                time_sec: s.time_sec,
                track: s.track.clone(),
            })
            .collect();
        (g.has_changes(), g.project.clone(), steps)
    } else {
        (false, project, Vec::new())
    };

    if !changed {
        if let Some(err) = failure {
            return Err(err);
        }
        if !exit_status.success() {
            let tail: String = stderr_text.trim().chars().rev().take(500).collect::<String>().chars().rev().collect();
            return Err(if tail.is_empty() {
                format!("Codex exited with code {:?}.", exit_status.code())
            } else {
                tail
            });
        }
    }

    if changed {
        backend.mutate_project(Box::new(move |p| {
            *p = final_proj;
        }))?;
    }

    let elapsed = t0.elapsed().as_secs_f64();
    let detail = match (model.filter(|s| !s.is_empty()), effort.filter(|s| !s.is_empty())) {
        (Some(m), Some(e)) => format!("{m} · {e} · {elapsed:.0}s"),
        (Some(m), None) => format!("{m} · {elapsed:.0}s"),
        _ => format!("Codex · {elapsed:.0}s"),
    };
    let text = if last_message.is_empty() {
        if changed {
            format!("Codex applied {} edit step(s).", replay_steps.len())
        } else {
            "Codex finished with no timeline changes.".into()
        }
    } else {
        last_message
    };

    Ok((
        MagicNote {
            agent: MagicTab::Codex,
            text,
            changed,
            detail,
        },
        replay_steps,
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_gemini_worker(
    request: &str,
    model: Option<&str>,
    effort: Option<&str>,
    pointers: &MagicPointers,
    mcp: &Arc<McpServer>,
    backend: &Arc<dyn McpBackend>,
    status_arc: &Arc<Mutex<MagicStatus>>,
    cancel_arc: &Arc<AtomicBool>,
    child_arc: &Arc<Mutex<Option<u32>>>,
    draft_tok_arc: &Arc<Mutex<Option<String>>>,
    t0: Instant,
) -> Result<(MagicNote, Vec<MagicReplayStep>), String> {
    let home = default_home_dir();
    let cli = find_antigravity_cli(&home)
        .ok_or_else(|| "Antigravity CLI (`agy`) was not found on PATH or in %LOCALAPPDATA%\\Programs\\Antigravity.".to_string())?;
    let (project, _) = backend.project_snapshot();
    let draft = mcp.drafts.open(project.clone(), pointers.playhead);
    let token = draft.lock().token.clone();
    *draft_tok_arc.lock() = Some(token.clone());

    let draft_url = format!("{}?draft={token}", mcp.endpoint());
    let work_dir = data_subdir("Magic").join("antigravity");
    let agents_dir = work_dir.join(".agents");
    let _ = std::fs::create_dir_all(&agents_dir);
    let mcp_cfg = format!(r#"{{"mcpServers":{{"editroom_magic":{{"url":"{draft_url}"}}}}}}"#);
    let _ = std::fs::write(agents_dir.join("mcp_config.json"), mcp_cfg);

    let brief = format!(
        "{}\n\nEditMW's tools are the editroom_magic MCP server.",
        build_agent_brief(request, &project, pointers)
    );
    let mut args: Vec<String> = vec![
        "-p".into(),
        brief,
        "--output-format".into(),
        "stream-json".into(),
        "--settings".into(),
        r#"{"permissions":{"allow":["mcp(editroom_magic/*)"]}}"#.into(),
    ];
    if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
        args.push("--model".into());
        if let Some(e) = effort.filter(|s| !s.trim().is_empty()) {
            args.push(format!("{m}-{e}"));
        } else {
            args.push(m.to_string());
        }
    }

    {
        let mut st = status_arc.lock();
        st.status = Some("Gemini is thinking…".into());
    }

    let mut child = spawn_cli(&cli, &args, &work_dir)?;
    *child_arc.lock() = Some(child.id());
    drop(child.stdin.take());

    let mut last_message = String::new();
    let mut failure: Option<String> = None;

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if cancel_arc.load(Ordering::Relaxed) {
                break;
            }
            let Ok(val) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match val.get("event").and_then(|v| v.as_str()).unwrap_or("") {
                "step_update" => {
                    if let Some(step) = val.get("step_update") {
                        if step.get("state").and_then(|v| v.as_str()) == Some("ACTIVE") {
                            if let Some(tool) = step
                                .get("tool_info")
                                .and_then(|t| t.get("parameters"))
                                .and_then(|p| p.get("ToolName"))
                                .and_then(|n| n.as_str())
                            {
                                let verb = describe_tool_activity(tool);
                                let mut st = status_arc.lock();
                                st.tool_calls += 1;
                                st.status = Some(format!("Gemini is {verb}…"));
                                st.elapsed_sec = t0.elapsed().as_secs_f64();
                            }
                        }
                        if step.get("step_type").and_then(|v| v.as_str()) == Some("agent_response") {
                            if let Some(delta) = step.get("text_delta").and_then(|v| v.as_str()) {
                                if step.get("state").and_then(|v| v.as_str()) == Some("DONE")
                                    && last_message.is_empty()
                                {
                                    last_message = delta.to_string();
                                } else {
                                    last_message.push_str(delta);
                                }
                            }
                        }
                    }
                }
                "result" => {
                    if let Some(res) = val.get("result") {
                        if let Some(txt) = res.get("response").and_then(|v| v.as_str()) {
                            if !txt.trim().is_empty() {
                                last_message = txt.trim().to_string();
                            }
                        }
                        if let Some(st) = res.get("status").and_then(|v| v.as_str()) {
                            if st != "SUCCESS" {
                                failure = res
                                    .get("error")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string)
                                    .or_else(|| {
                                        Some(if last_message.is_empty() {
                                            format!("Gemini stopped ({}).", st.to_lowercase())
                                        } else {
                                            last_message.clone()
                                        })
                                    });
                            }
                        }
                    }
                }
                "error" => {
                    if let Some(msg) = val
                        .get("message")
                        .or_else(|| val.get("error"))
                        .and_then(|v| v.as_str())
                    {
                        failure = Some(msg.to_string());
                    }
                }
                _ => {}
            }
        }
    }

    let exit_status = child.wait().map_err(|e| e.to_string())?;
    *child_arc.lock() = None;
    *draft_tok_arc.lock() = None;
    let closed_draft = mcp.drafts.close(&token);

    if cancel_arc.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }

    let (changed, final_proj, replay_steps) = if let Some(d) = closed_draft {
        let g = d.lock();
        let steps: Vec<MagicReplayStep> = g
            .steps
            .iter()
            .map(|s| MagicReplayStep {
                agent: "Antigravity".into(),
                color: agent_color_hex("Antigravity"),
                tool: s.tool.clone(),
                label: s.label.clone(),
                clip_id: s.clip_id.map(|u| u.to_string().to_uppercase()),
                time_sec: s.time_sec,
                track: s.track.clone(),
            })
            .collect();
        (g.has_changes(), g.project.clone(), steps)
    } else {
        (false, project, Vec::new())
    };

    if !changed {
        if let Some(err) = failure {
            return Err(err);
        }
        if !exit_status.success() {
            return Err(format!("Antigravity CLI exited with code {:?}.", exit_status.code()));
        }
    }

    if changed {
        backend.mutate_project(Box::new(move |p| {
            *p = final_proj;
        }))?;
    }

    let elapsed = t0.elapsed().as_secs_f64();
    let detail = match model.filter(|s| !s.is_empty()) {
        Some(m) => format!("{m} · {elapsed:.0}s"),
        None => format!("Gemini · {elapsed:.0}s"),
    };
    Ok((
        MagicNote {
            agent: MagicTab::Gemini,
            text: if last_message.is_empty() {
                if changed {
                    format!("Gemini applied {} edit step(s).", replay_steps.len())
                } else {
                    "Gemini finished with no timeline changes.".into()
                }
            } else {
                last_message
            },
            changed,
            detail,
        },
        replay_steps,
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_claude_worker(
    request: &str,
    model: Option<&str>,
    effort: Option<&str>,
    pointers: &MagicPointers,
    mcp: &Arc<McpServer>,
    backend: &Arc<dyn McpBackend>,
    status_arc: &Arc<Mutex<MagicStatus>>,
    cancel_arc: &Arc<AtomicBool>,
    child_arc: &Arc<Mutex<Option<u32>>>,
    draft_tok_arc: &Arc<Mutex<Option<String>>>,
    t0: Instant,
) -> Result<(MagicNote, Vec<MagicReplayStep>), String> {
    let home = default_home_dir();
    let cli = find_claude_cli(&home)
        .ok_or_else(|| "Claude Code CLI (`claude`) is not installed.".to_string())?;
    let (project, _) = backend.project_snapshot();
    let draft = mcp.drafts.open(project.clone(), pointers.playhead);
    let token = draft.lock().token.clone();
    *draft_tok_arc.lock() = Some(token.clone());

    let draft_url = format!("{}?draft={token}", mcp.endpoint());
    let work_dir = data_subdir("Magic");
    let brief = build_agent_brief(request, &project, pointers);
    let mcp_cfg = format!(r#"{{"mcpServers":{{"editmw":{{"type":"http","url":"{draft_url}"}}}}}}"#);

    let mut args: Vec<String> = vec![
        "-p".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--no-session-persistence".into(),
        "--mcp-config".into(),
        mcp_cfg,
        "--strict-mcp-config".into(),
        "--permission-mode".into(),
        "dontAsk".into(),
        "--allowedTools".into(),
        "mcp__editmw".into(),
    ];
    if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
        args.push("--model".into());
        args.push(m.to_string());
    }
    if let Some(e) = effort.filter(|s| !s.trim().is_empty()) {
        args.push("--effort".into());
        args.push(e.to_string());
    }

    {
        let mut st = status_arc.lock();
        st.status = Some("Claude is thinking…".into());
    }

    let mut child = spawn_cli(&cli, &args, &work_dir)?;
    *child_arc.lock() = Some(child.id());
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(brief.as_bytes());
    }

    let mut last_message = String::new();
    let mut failure: Option<String> = None;

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if cancel_arc.load(Ordering::Relaxed) {
                break;
            }
            if let Ok(val) = serde_json::from_str::<Value>(&line) {
                match val.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                    "result" => {
                        if let Some(r) = val.get("result").and_then(|v| v.as_str()) {
                            last_message = r.to_string();
                        }
                        if val.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
                            failure = Some(last_message.clone());
                        }
                    }
                    "assistant" => {
                        if let Some(content) = val
                            .get("message")
                            .and_then(|m| m.get("content"))
                            .and_then(|c| c.as_array())
                        {
                            for item in content {
                                if item.get("type").and_then(|v| v.as_str()) == Some("tool_use") {
                                    let tname = item
                                        .get("name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .replace("mcp__editmw__", "");
                                    let mut st = status_arc.lock();
                                    st.tool_calls += 1;
                                    st.status = Some(format!(
                                        "Claude is {}…",
                                        describe_tool_activity(&tname)
                                    ));
                                } else if item.get("type").and_then(|v| v.as_str()) == Some("text") {
                                    if let Some(txt) = item.get("text").and_then(|v| v.as_str()) {
                                        if !txt.trim().is_empty() {
                                            last_message = txt.trim().to_string();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let exit_status = child.wait().map_err(|e| e.to_string())?;
    *child_arc.lock() = None;
    *draft_tok_arc.lock() = None;
    let closed_draft = mcp.drafts.close(&token);

    if cancel_arc.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }

    let (changed, final_proj, replay_steps) = if let Some(d) = closed_draft {
        let g = d.lock();
        let steps: Vec<MagicReplayStep> = g
            .steps
            .iter()
            .map(|s| MagicReplayStep {
                agent: "Claude".into(),
                color: agent_color_hex("Claude"),
                tool: s.tool.clone(),
                label: s.label.clone(),
                clip_id: s.clip_id.map(|u| u.to_string().to_uppercase()),
                time_sec: s.time_sec,
                track: s.track.clone(),
            })
            .collect();
        (g.has_changes(), g.project.clone(), steps)
    } else {
        (false, project, Vec::new())
    };

    if !changed {
        if let Some(err) = failure {
            return Err(err);
        }
        if !exit_status.success() {
            return Err(format!("Claude exited with code {:?}.", exit_status.code()));
        }
    }

    if changed {
        backend.mutate_project(Box::new(move |p| {
            *p = final_proj;
        }))?;
    }

    let elapsed = t0.elapsed().as_secs_f64();
    Ok((
        MagicNote {
            agent: MagicTab::Claude,
            text: if last_message.is_empty() {
                format!("Claude applied {} edit step(s).", replay_steps.len())
            } else {
                last_message
            },
            changed,
            detail: format!("Claude · {elapsed:.0}s"),
        },
        replay_steps,
    ))
}

fn spawn_cli(cli: &Path, args: &[String], work_dir: &Path) -> Result<Child, String> {
    let is_batch = cli
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    let mut cmd = if is_batch {
        let mut c = Command::new("cmd.exe");
        c.arg("/C").arg(cli);
        c
    } else {
        Command::new(cli)
    };
    cmd.args(args)
        .current_dir(work_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.spawn()
        .map_err(|e| format!("failed to launch {}: {e}", cli.display()))
}

#[allow(dead_code)]
fn _uuid_unused_anchor(_: Uuid) {}
