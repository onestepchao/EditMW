// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod mcp_host;
mod playback;
mod preview;
mod single_instance;
mod updater;
mod win_capture;
mod win_dialog;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use editroom_analysis::ensure_voice_stems;
use editroom_audio::{LoudnessResult, MeterSnapshot};
use editroom_core::{
    BlendMode, ClipSection, DragPayload, MarkerTint, MediaAsset, Project, TabSummary, Track,
    TrackKind, TrackToken, WorkspaceState,
};
use editroom_export::{export_project, ExportResult, ExportSettings};
use editroom_magic::{
    parse_local_recipe, run_local_magic, MagicPointers, MagicRunner, MagicStatus, MagicTab,
};
use editroom_mcp::{
    agent_color_hex, agent_statuses, codex_models, connect_antigravity, connect_claude_code,
    connect_claude_desktop, connect_codex, default_appdata_dir, default_home_dir,
    disconnect_antigravity, disconnect_claude_code, disconnect_claude_desktop, disconnect_codex,
    run_stdio_bridge, AgentApp, AgentCursorEvent, AgentStatusItem, CodexModelOption, McpServer,
    McpServerStatus, DEFAULT_MCP_PORT,
};
use editroom_media::Waveform;
use editroom_render::{built_in_look_names, LayerPlacement, ViewportRect};
use mcp_host::TauriMcpBackend;
use parking_lot::Mutex;
use playback::ProjectPlayback;
use preview::{PreviewEngine, PreviewMetrics};
use serde::Serialize;
use tauri::ipc::Response;
use tauri::{Manager, State};
use uuid::Uuid;

static SMOKE_TEST: AtomicBool = AtomicBool::new(false);
static P1_BENCH: AtomicBool = AtomicBool::new(false);
static P4_VERIFY: AtomicBool = AtomicBool::new(false);
static P5_VERIFY: AtomicBool = AtomicBool::new(false);
static P6_VERIFY: AtomicBool = AtomicBool::new(false);
static P7_VERIFY: AtomicBool = AtomicBool::new(false);
static BENCH_STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportJobStatus {
    pub id: String,
    pub status: String, // "running" | "done" | "failed" | "cancelled"
    pub progress: f64,
    pub output_path: String,
    pub encoder: Option<String>,
    pub loudness: Option<LoudnessResult>,
    pub file_bytes: Option<u64>,
    pub error: Option<String>,
}

struct AppState {
    workspace: Arc<Mutex<WorkspaceState>>,
    playback: Arc<ProjectPlayback>,
    preview: Mutex<Option<Arc<PreviewEngine>>>,
    export_status: Arc<Mutex<Option<ExportJobStatus>>>,
    export_cancel: Arc<AtomicBool>,
    project_rev: Arc<AtomicU64>,
    mcp_backend: Arc<TauriMcpBackend>,
    mcp_server: Arc<McpServer>,
    magic: Arc<MagicRunner>,
    _instance_guard: Mutex<Option<single_instance::PrimaryInstanceGuard>>,
}

fn default_recovery_dir() -> PathBuf {
    updater::app_data_root().join("Recovery")
}

/// 把会阻塞的解码/导入工作丢到 blocking 线程池，避免卡住 Tauri 主线程。
async fn run_blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("background task error: {e}"))
}

/// 在后台线程改工程并重混音频，避免 `sync_project` 卡住界面。
async fn run_project_edit<F>(
    workspace: Arc<Mutex<WorkspaceState>>,
    playback: Arc<ProjectPlayback>,
    edit: F,
) -> Result<EditorSnapshot, String>
where
    F: FnOnce(&mut WorkspaceState) + Send + 'static,
{
    run_blocking(move || {
        let mut ws = workspace.lock();
        edit(&mut ws);
        let snap = build_snapshot(&ws);
        drop(ws);
        playback.sync_project(&snap.project);
        snap
    })
    .await
}

#[derive(Serialize)]
struct AppInfo {
    name: &'static str,
    version: &'static str,
    upstream: &'static str,
    ffmpeg: &'static str,
    project_extensions: &'static [&'static str],
    install_mode: &'static str,
    data_dir: String,
    install_dir: String,
    p6_verify: bool,
    p7_verify: bool,
}

#[tauri::command]
fn app_info(app: tauri::AppHandle) -> AppInfo {
    let info = AppInfo {
        name: "EditMW",
        version: env!("CARGO_PKG_VERSION"),
        upstream: editroom_core::UPSTREAM_VERSION,
        ffmpeg: editroom_media::ffmpeg_version(),
        project_extensions: editroom_core::PROJECT_EXTENSIONS,
        install_mode: if updater::is_portable_install() {
            "portable"
        } else {
            "installed"
        },
        data_dir: updater::app_data_root().to_string_lossy().into_owned(),
        install_dir: updater::install_dir().to_string_lossy().into_owned(),
        p6_verify: P6_VERIFY.load(Ordering::SeqCst),
        p7_verify: P7_VERIFY.load(Ordering::SeqCst),
    };

    if SMOKE_TEST.swap(false, Ordering::SeqCst) {
        println!(
            "SMOKE_OK version={} upstream={} ffmpeg={}",
            info.version, info.upstream, info.ffmpeg
        );
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.close();
            } else {
                app.exit(0);
            }
        });
    }

    info
}

#[tauri::command]
fn set_preview_viewport(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) {
    let vp = ViewportRect {
        x,
        y,
        width: width.max(2),
        height: height.max(2),
    };
    if let Some(eng) = state.preview.lock().clone() {
        eng.set_viewport(vp);
        if P1_BENCH.load(Ordering::SeqCst) && !BENCH_STARTED.swap(true, Ordering::SeqCst) {
            spawn_p1_bench(app, eng);
        }
    }
}

#[tauri::command]
async fn pull_preview_frame(state: State<'_, AppState>, last_seq: u64) -> Result<Response, String> {
    let preview = state.preview.lock().clone();
    run_blocking(move || {
        if let Some(eng) = preview {
            if let Some(pkt) = eng.pull_frame_if_newer(last_seq) {
                return Response::new((*pkt).clone());
            }
        }
        Response::new(Vec::new())
    })
    .await
}

#[tauri::command]
async fn set_playback(state: State<'_, AppState>, playing: bool) -> Result<(), String> {
    let preview = state.preview.lock().clone();
    run_blocking(move || {
        if let Some(eng) = preview {
            eng.set_playing(playing);
        }
    })
    .await
}

#[tauri::command]
async fn scrub_timeline(state: State<'_, AppState>, time_sec: f64) -> Result<Response, String> {
    let preview = state.preview.lock().clone();
    run_blocking(move || {
        if let Some(eng) = preview {
            let (_ms, pkt) = eng.scrub_and_packet(time_sec);
            return Response::new((*pkt).clone());
        }
        Response::new(Vec::new())
    })
    .await
}

#[tauri::command]
fn report_client_scrub_ms(state: State<'_, AppState>, ms: f64) {
    if let Some(eng) = state.preview.lock().clone() {
        eng.record_scrub_ms(ms);
    }
}

#[tauri::command]
fn set_layer2_transform(
    state: State<'_, AppState>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    opacity: f32,
) {
    if let Some(eng) = state.preview.lock().clone() {
        eng.set_layer2(LayerPlacement {
            rect: [x, y, width, height],
            opacity,
            ..Default::default()
        });
    }
}

#[tauri::command]
fn preview_metrics(state: State<'_, AppState>) -> PreviewMetrics {
    if let Some(eng) = state.preview.lock().clone() {
        eng.metrics()
    } else {
        PreviewMetrics::default()
    }
}

// MARK: - Workspace & Project Commands (P2 Core)

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EditorSnapshot {
    project: Project,
    tabs: Vec<TabSummary>,
    selection: Vec<String>,
    playhead: f64,
}

fn build_snapshot(ws: &WorkspaceState) -> EditorSnapshot {
    let ed = ws.active();
    EditorSnapshot {
        project: ed.project.clone(),
        tabs: ws.summaries(),
        selection: ed
            .selection
            .iter()
            .map(|id| id.to_string().to_uppercase())
            .collect(),
        playhead: ed.playhead,
    }
}

fn ensure_project_assets_loaded(playback: &ProjectPlayback, project: &Project) {
    for asset in &project.assets {
        if playback.media.get(asset.id).is_none() {
            let p = Path::new(asset.effective_path());
            if p.exists() && editroom_media::is_supported_media_path(p) {
                let _ = playback.import_file(p, Some(asset.id));
            }
        }
    }
}

#[tauri::command]
fn editor_snapshot(state: State<'_, AppState>) -> EditorSnapshot {
    let ws = state.workspace.lock();
    build_snapshot(&ws)
}

#[tauri::command]
fn workspace_tabs(state: State<'_, AppState>) -> Vec<TabSummary> {
    state.workspace.lock().summaries()
}

#[tauri::command]
fn active_project(state: State<'_, AppState>) -> Project {
    state.workspace.lock().active().project.clone()
}

#[tauri::command]
async fn new_tab(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let mut ws = workspace.lock();
        ws.new_tab();
        let snap = build_snapshot(&ws);
        drop(ws);
        playback.sync_project(&snap.project);
        snap
    })
    .await
}

#[tauri::command]
async fn select_tab(state: State<'_, AppState>, index: usize) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let mut ws = workspace.lock();
        ws.select(index);
        let snap = build_snapshot(&ws);
        drop(ws);
        ensure_project_assets_loaded(&playback, &snap.project);
        playback.sync_project(&snap.project);
        snap
    })
    .await
}

#[tauri::command]
fn move_tab(state: State<'_, AppState>, from_index: usize, to_index: usize) -> EditorSnapshot {
    let mut ws = state.workspace.lock();
    ws.move_tab(from_index, to_index);
    build_snapshot(&ws)
}

#[tauri::command]
async fn close_tab(state: State<'_, AppState>, index: usize) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let mut ws = workspace.lock();
        ws.close_tab(index);
        let snap = build_snapshot(&ws);
        drop(ws);
        ensure_project_assets_loaded(&playback, &snap.project);
        playback.sync_project(&snap.project);
        snap
    })
    .await
}

#[tauri::command]
async fn close_other_tabs(state: State<'_, AppState>, index: usize) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let mut ws = workspace.lock();
        ws.select(index);
        let keep_slot = ws.active().slot.clone();
        let mut i = 0;
        while ws.tabs.len() > 1 && i < ws.tabs.len() {
            if ws.tabs[i].slot != keep_slot {
                ws.close_tab(i);
            } else {
                i += 1;
            }
        }
        let snap = build_snapshot(&ws);
        drop(ws);
        playback.sync_project(&snap.project);
        snap
    })
    .await
}

#[tauri::command]
async fn open_project_file(
    state: State<'_, AppState>,
    path: String,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let mut ws = workspace.lock();
        ws.open_project(Path::new(&path))?;
        let snap = build_snapshot(&ws);
        drop(ws);
        ensure_project_assets_loaded(&playback, &snap.project);
        playback.sync_project(&snap.project);
        Ok(snap)
    })
    .await?
}

#[tauri::command]
async fn save_project_file(
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    run_blocking(move || {
        let mut ws = workspace.lock();
        let rdir = ws.recovery_dir.clone();
        let target = match path {
            Some(p) => PathBuf::from(p),
            None => ws
                .active()
                .file_path
                .clone()
                .ok_or_else(|| "project has no file path; pass an explicit path".to_string())?,
        };
        ws.active_mut().save_to(&target, Some(&rdir))?;
        Ok(build_snapshot(&ws))
    })
    .await?
}

#[tauri::command]
async fn project_undo(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let mut ws = workspace.lock();
        ws.active_mut().undo();
        let snap = build_snapshot(&ws);
        drop(ws);
        playback.sync_project(&snap.project);
        snap
    })
    .await
}

#[tauri::command]
async fn project_redo(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let mut ws = workspace.lock();
        ws.active_mut().redo();
        let snap = build_snapshot(&ws);
        drop(ws);
        playback.sync_project(&snap.project);
        snap
    })
    .await
}

#[tauri::command]
async fn project_apply(
    state: State<'_, AppState>,
    project: Project,
    live: bool,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let mut ws = workspace.lock();
        let ed = ws.active_mut();
        if live {
            ed.live(|p| *p = project);
        } else {
            ed.mutate(|p| *p = project);
        }
        let snap = build_snapshot(&ws);
        drop(ws);
        if live {
            // 拖动滑杆时只更新增益/EQ 和预览快照，整段混音留到松手后再做。
            let gains: std::collections::HashMap<Uuid, f32> = snap
                .project
                .audio_tracks
                .iter()
                .map(|t| (t.id, editroom_core::db_to_linear(t.gain_db) as f32))
                .collect();
            playback.audio.set_track_gains(&gains);
            playback
                .audio
                .set_equalizers(&snap.project.equalizer_spans());
            playback.sync_project_live(&snap.project);
        } else {
            playback.sync_project(&snap.project);
        }
        snap
    })
    .await
}

#[tauri::command]
async fn project_commit_live(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let mut ws = workspace.lock();
        ws.active_mut().commit_live();
        let snap = build_snapshot(&ws);
        drop(ws);
        playback.flush_decoders();
        playback.sync_project(&snap.project);
        snap
    })
    .await
}

#[tauri::command]
fn project_set_blend_preview(
    state: State<'_, AppState>,
    clip_id: Option<String>,
    mode: Option<BlendMode>,
) {
    let parsed = clip_id
        .and_then(|s| Uuid::parse_str(&s).ok())
        .zip(mode);
    state.playback.set_blend_preview(parsed);
}

#[tauri::command]
async fn project_flush_decoders(state: State<'_, AppState>) -> Result<(), String> {
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        playback.flush_decoders();
    })
    .await
}

#[tauri::command]
fn project_set_selection(state: State<'_, AppState>, ids: Vec<String>) {
    let mut ws = state.workspace.lock();
    ws.active_mut().selection = ids
        .into_iter()
        .filter_map(|s| Uuid::parse_str(&s).ok())
        .collect();
}

#[tauri::command]
async fn project_add_at_playhead(
    state: State<'_, AppState>,
    payload: DragPayload,
    playhead: Option<f64>,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        let ed = ws.active_mut();
        if let Some(t) = playhead {
            ed.playhead = t.max(0.0);
        }
        ed.add_at_playhead(payload);
    })
    .await
}

#[tauri::command]
async fn project_drop_payload(
    state: State<'_, AppState>,
    payload: DragPayload,
    start: f64,
    track_id: Option<String>,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        let ed = ws.active_mut();
        let t = start.max(0.0);
        let requested = track_id.and_then(|s| Uuid::parse_str(&s).ok());
        let dur = ed.payload_duration(payload);
        let v_track = requested
            .filter(|id| ed.project.video_tracks.iter().any(|tr| tr.id == *id))
            .or_else(|| ed.project.free_track(TrackKind::Video, t, dur))
            .unwrap_or(TrackToken::NEW_VIDEO);
        let a_track = requested
            .filter(|id| ed.project.audio_tracks.iter().any(|tr| tr.id == *id))
            .or_else(|| ed.project.free_track(TrackKind::Audio, t, dur))
            .unwrap_or(TrackToken::NEW_AUDIO);
        let clips = ed.make_clips(payload, t, v_track, a_track);
        ed.insert(clips);
    })
    .await
}

#[tauri::command]
async fn project_split_at_playhead(
    state: State<'_, AppState>,
    playhead: Option<f64>,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        let ed = ws.active_mut();
        if let Some(t) = playhead {
            ed.playhead = t.max(0.0);
        }
        ed.split_at_playhead();
    })
    .await
}

#[tauri::command]
async fn project_split_clip(
    state: State<'_, AppState>,
    clip_id: String,
    time_sec: f64,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        if let Ok(id) = Uuid::parse_str(&clip_id) {
            ws.active_mut().split_clip(id, time_sec.max(0.0));
        }
    })
    .await
}

#[tauri::command]
async fn project_delete_selection(
    state: State<'_, AppState>,
    ripple: bool,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        ws.active_mut().delete_selection(ripple);
    })
    .await
}

#[tauri::command]
async fn project_delete_assets(
    state: State<'_, AppState>,
    asset_ids: Vec<String>,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        let ids: std::collections::HashSet<Uuid> = asset_ids
            .into_iter()
            .filter_map(|s| Uuid::parse_str(&s).ok())
            .collect();
        if !ids.is_empty() {
            ws.active_mut().mutate(|p| {
                p.assets.retain(|a| !ids.contains(&a.id));
                p.clips
                    .retain(|c| c.asset_id.map_or(true, |aid| !ids.contains(&aid)));
            });
        }
    })
    .await
}

#[tauri::command]
async fn project_ripple_trim(
    state: State<'_, AppState>,
    head: bool,
    playhead: Option<f64>,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        let ed = ws.active_mut();
        if let Some(t) = playhead {
            ed.playhead = t.max(0.0);
        }
        ed.ripple_trim(head);
    })
    .await
}

#[tauri::command]
async fn project_detach_audio(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        ws.active_mut().detach_audio();
    })
    .await
}

#[tauri::command]
async fn project_duplicate_selection(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        let ed = ws.active_mut();
        if let Some(cb) = ed.copy_selection() {
            let end = cb
                .clips
                .iter()
                .map(|c| c.start + c.duration)
                .fold(0.0_f64, f64::max);
            let at = ed
                .project
                .clips
                .iter()
                .filter(|c| ed.selection.contains(&c.id))
                .map(|c| c.end())
                .fold(ed.playhead, f64::max);
            let placed = ed.placed(&cb.clips, if end > 0.0 { at } else { ed.playhead });
            ed.insert(placed);
        }
    })
    .await
}

#[tauri::command]
async fn project_add_dissolve(
    state: State<'_, AppState>,
    playhead: Option<f64>,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        let ed = ws.active_mut();
        let t = playhead.unwrap_or(ed.playhead);
        let sel = ed.selection.clone();
        ed.mutate(|p| {
            let eps = 2.0 / p.fps.max(1.0);
            let mut target_pair: Option<(Uuid, Uuid)> = None;
            for a in &p.clips {
                if a.kind == editroom_core::ClipKind::Audio {
                    continue;
                }
                if (a.end() - t).abs() <= 0.35 || sel.contains(&a.id) {
                    if let Some(b) = p.clips.iter().find(|b| {
                        b.id != a.id
                            && b.track_id == a.track_id
                            && (b.start - a.end()).abs() <= eps
                    }) {
                        target_pair = Some((a.id, b.id));
                        break;
                    }
                }
            }
            if let Some((_a_id, b_id)) = target_pair {
                let dur = 0.5_f64;
                if let Some(b) = p.clips.iter_mut().find(|c| c.id == b_id) {
                    b.transition_in = Some(editroom_core::Transition {
                        kind: editroom_core::TransitionKind::Dissolve,
                        duration: dur,
                    });
                }
            }
        });
    })
    .await
}

#[tauri::command]
async fn project_freeze_frame(
    state: State<'_, AppState>,
    hold: Option<f64>,
    playhead: Option<f64>,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        let ed = ws.active_mut();
        if let Some(t) = playhead {
            ed.playhead = t.max(0.0);
        }
        ed.freeze_frame(hold.unwrap_or(2.0));
    })
    .await
}

#[tauri::command]
async fn project_reverse_selection(
    state: State<'_, AppState>,
    as_group: Option<bool>,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        ws.active_mut()
            .reverse_selection_grouped(as_group.unwrap_or(false));
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InspectorClipboardStatus {
    can_paste_properties: bool,
    pasteable_section: Option<ClipSection>,
    pasteable_section_label: Option<&'static str>,
}

#[tauri::command]
fn project_inspector_clipboard(state: State<'_, AppState>) -> InspectorClipboardStatus {
    let ws = state.workspace.lock();
    let ed = ws.active();
    let can_props = ed.can_paste_properties(ws.inspector_copy.as_ref());
    let sec = ed.pasteable_section(ws.inspector_copy.as_ref());
    InspectorClipboardStatus {
        can_paste_properties: can_props,
        pasteable_section: sec,
        pasteable_section_label: sec.map(|s| s.label()),
    }
}

#[tauri::command]
fn project_copy_properties(state: State<'_, AppState>) -> InspectorClipboardStatus {
    let mut ws = state.workspace.lock();
    if let Some(copy) = ws.active().copy_properties() {
        ws.inspector_copy = Some(copy);
    }
    let ed = ws.active();
    let sec = ed.pasteable_section(ws.inspector_copy.as_ref());
    InspectorClipboardStatus {
        can_paste_properties: ed.can_paste_properties(ws.inspector_copy.as_ref()),
        pasteable_section: sec,
        pasteable_section_label: sec.map(|s| s.label()),
    }
}

#[tauri::command]
async fn project_paste_properties(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        if let Some(copy) = ws.inspector_copy.clone() {
            let ed = ws.active_mut();
            if !ed.paste_properties(&copy) {
                ed.paste_section(&copy, true);
            }
        }
    })
    .await
}

#[tauri::command]
fn project_copy_section(
    state: State<'_, AppState>,
    section: ClipSection,
    clip_id: String,
) -> InspectorClipboardStatus {
    let mut ws = state.workspace.lock();
    if let Ok(cid) = Uuid::parse_str(&clip_id) {
        if let Some(copy) = ws.active().copy_section(section, cid) {
            ws.inspector_copy = Some(copy);
        }
    }
    let ed = ws.active();
    let sec = ed.pasteable_section(ws.inspector_copy.as_ref());
    InspectorClipboardStatus {
        can_paste_properties: ed.can_paste_properties(ws.inspector_copy.as_ref()),
        pasteable_section: sec,
        pasteable_section_label: sec.map(|s| s.label()),
    }
}

#[tauri::command]
async fn project_paste_section(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        if let Some(copy) = ws.inspector_copy.clone() {
            ws.active_mut().paste_section(&copy, true);
        }
    })
    .await
}

#[tauri::command]
fn project_copy_grade(state: State<'_, AppState>) -> InspectorClipboardStatus {
    let mut ws = state.workspace.lock();
    if let Some(copy) = ws.active().copy_grade() {
        ws.inspector_copy = Some(copy);
    }
    let ed = ws.active();
    let sec = ed.pasteable_section(ws.inspector_copy.as_ref());
    InspectorClipboardStatus {
        can_paste_properties: ed.can_paste_properties(ws.inspector_copy.as_ref()),
        pasteable_section: sec,
        pasteable_section_label: sec.map(|s| s.label()),
    }
}

#[tauri::command]
async fn project_reset_all_effects(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        ws.active_mut().reset_all_effects();
    })
    .await
}

#[tauri::command]
async fn project_remove_all_effects(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        ws.active_mut().remove_all_effects();
    })
    .await
}

#[tauri::command]
async fn project_close_all_gaps(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        ws.active_mut().close_all_gaps(None);
    })
    .await
}

#[tauri::command]
async fn project_add_track(
    state: State<'_, AppState>,
    kind: String,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        ws.active_mut().mutate(|p| {
            if kind == "audio" {
                p.audio_tracks.push(Track::new(TrackKind::Audio));
            } else {
                p.video_tracks.push(Track::new(TrackKind::Video));
            }
        });
    })
    .await
}

#[tauri::command]
async fn project_delete_track(
    state: State<'_, AppState>,
    track_id: String,
) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_project_edit(workspace, playback, move |ws| {
        if let Ok(id) = Uuid::parse_str(&track_id) {
            ws.active_mut().mutate(|p| {
                if p.video_tracks.len() > 1 {
                    if let Some(pos) = p.video_tracks.iter().position(|t| t.id == id) {
                        p.video_tracks.remove(pos);
                        p.clips.retain(|c| c.track_id != id);
                        return;
                    }
                }
                if p.audio_tracks.len() > 1 {
                    if let Some(pos) = p.audio_tracks.iter().position(|t| t.id == id) {
                        p.audio_tracks.remove(pos);
                        p.clips.retain(|c| c.track_id != id);
                    }
                }
            });
        }
    })
    .await
}

#[tauri::command]
fn project_add_marker(
    state: State<'_, AppState>,
    time_sec: f64,
    name: String,
    tint: Option<String>,
) -> EditorSnapshot {
    let mut ws = state.workspace.lock();
    let parsed_tint = match tint.as_deref() {
        Some("white") => MarkerTint::White,
        Some("red") => MarkerTint::Red,
        Some("yellow") | Some("amber") => MarkerTint::Yellow,
        Some("green") => MarkerTint::Green,
        Some("blue") => MarkerTint::Blue,
        Some("purple") | Some("violet") => MarkerTint::Purple,
        _ => MarkerTint::Yellow,
    };
    ws.active_mut().add_marker(time_sec, name, parsed_tint);
    build_snapshot(&ws)
}

#[tauri::command]
fn project_delete_marker(state: State<'_, AppState>, id: String) -> EditorSnapshot {
    let mut ws = state.workspace.lock();
    if let Ok(uid) = Uuid::parse_str(&id) {
        ws.active_mut().delete_marker(uid);
    }
    build_snapshot(&ws)
}

#[tauri::command]
fn project_set_in_out(
    state: State<'_, AppState>,
    in_point: Option<f64>,
    out_point: Option<f64>,
) -> EditorSnapshot {
    let mut ws = state.workspace.lock();
    let ed = ws.active_mut();
    ed.mutate(|p| {
        p.in_point = in_point.map(|t| t.max(0.0));
        p.out_point = out_point.map(|t| t.max(0.0));
    });
    build_snapshot(&ws)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaybackStatus {
    playing: bool,
    time_sec: f64,
}

#[tauri::command]
async fn project_playback_control(
    state: State<'_, AppState>,
    playing: Option<bool>,
    time_sec: Option<f64>,
    audible_scrub: Option<bool>,
    looping: Option<bool>,
) -> Result<PlaybackStatus, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        if let Some(l) = looping {
            playback.set_looping(l);
        }
        if let Some(t) = time_sec {
            if audible_scrub.unwrap_or(false) && !playing.unwrap_or(false) {
                playback.scrub(t.max(0.0), true);
            } else {
                playback.seek(t.max(0.0));
            }
            workspace.lock().active_mut().playhead = t.max(0.0);
        }
        if let Some(p) = playing {
            playback.set_playing(p);
        }
        PlaybackStatus {
            playing: playback.is_playing(),
            time_sec: playback.position_sec(),
        }
    })
    .await
}

#[tauri::command]
fn project_playback_status(state: State<'_, AppState>) -> PlaybackStatus {
    let t = state.playback.position_sec();
    let playing = state.playback.is_playing();
    if playing {
        state.workspace.lock().active_mut().playhead = t;
    }
    PlaybackStatus {
        playing,
        time_sec: t,
    }
}

#[tauri::command]
fn dialog_pick_media() -> Vec<String> {
    win_dialog::open_files(
        "Import Media",
        &[
            (
                "Media Files (*.mp4;*.mov;*.mkv;*.webm;*.mxf;*.avi;*.wav;*.m4a;*.mp3;*.aac;*.flac;*.jpg;*.jpeg;*.png;*.webp)",
                "*.mp4;*.mov;*.mkv;*.webm;*.mxf;*.avi;*.wav;*.m4a;*.mp3;*.aac;*.flac;*.jpg;*.jpeg;*.png;*.webp",
            ),
            ("All Files (*.*)", "*.*"),
        ],
        true,
    )
    .into_iter()
    .map(|p| p.to_string_lossy().into_owned())
    .collect()
}

#[tauri::command]
fn dialog_open_project() -> Option<String> {
    win_dialog::open_files(
        "Open EditMW Project",
        &[("EditMW / Editroom Project (*.room;*.cutplay)", "*.room;*.cutplay")],
        false,
    )
    .into_iter()
    .next()
    .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
fn dialog_save_project(default_name: Option<String>) -> Option<String> {
    let base = default_name.unwrap_or_else(|| "Untitled".to_string());
    win_dialog::save_file(
        "Save EditMW Project",
        &format!("{base}.room"),
        "room",
        &[("EditMW Project (*.room)", "*.room")],
    )
    .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
fn dialog_pick_folder() -> Option<String> {
    win_dialog::pick_folder("Choose Export Folder")
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
fn dialog_pick_lut() -> Option<String> {
    win_dialog::open_files(
        "Choose 3D LUT (.cube)",
        &[("3D LUT (*.cube)", "*.cube"), ("All Files (*.*)", "*.*")],
        false,
    )
    .into_iter()
    .next()
    .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
fn built_in_looks() -> Vec<&'static str> {
    built_in_look_names().to_vec()
}

#[tauri::command]
fn default_export_dir() -> String {
    dirs::desktop_dir()
        .or_else(dirs::video_dir)
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir)
        .to_string_lossy()
        .into_owned()
}

#[tauri::command]
fn start_export(
    state: State<'_, AppState>,
    settings: ExportSettings,
    output_path: String,
) -> Result<ExportJobStatus, String> {
    {
        let guard = state.export_status.lock();
        if let Some(st) = guard.as_ref() {
            if st.status == "running" {
                return Err("An export is already running.".into());
            }
        }
    }

    let project = state.workspace.lock().active().project.clone();
    let media = Arc::clone(&state.playback.media);
    let status_arc = Arc::clone(&state.export_status);
    let cancel_arc = Arc::clone(&state.export_cancel);
    cancel_arc.store(false, Ordering::SeqCst);

    let job_id = Uuid::new_v4().to_string().to_uppercase();
    let initial = ExportJobStatus {
        id: job_id.clone(),
        status: "running".into(),
        progress: 0.0,
        output_path: output_path.clone(),
        encoder: None,
        loudness: None,
        file_bytes: None,
        error: None,
    };
    *status_arc.lock() = Some(initial.clone());

    std::thread::Builder::new()
        .name("editmw-export".into())
        .spawn(move || {
            let status_prog = Arc::clone(&status_arc);
            let res: Result<ExportResult, String> = export_project(
                &project,
                &media,
                &settings,
                Path::new(&output_path),
                &[],
                &cancel_arc,
                |p| {
                    if let Some(st) = status_prog.lock().as_mut() {
                        st.progress = p.clamp(0.0, 1.0);
                    }
                },
            );
            let mut guard = status_arc.lock();
            if let Some(st) = guard.as_mut() {
                match res {
                    Ok(done) => {
                        st.status = "done".into();
                        st.progress = 1.0;
                        st.output_path = done.output_path;
                        st.encoder = Some(done.encoder);
                        st.loudness = done.loudness;
                        st.file_bytes = Some(done.file_bytes);
                    }
                    Err(e) => {
                        st.status = if cancel_arc.load(Ordering::Relaxed) {
                            "cancelled".into()
                        } else {
                            "failed".into()
                        };
                        st.error = Some(e);
                    }
                }
            }
        })
        .map_err(|e| format!("failed to spawn export thread: {e}"))?;

    Ok(initial)
}

#[tauri::command]
fn export_status(state: State<'_, AppState>) -> Option<ExportJobStatus> {
    state.export_status.lock().clone()
}

#[tauri::command]
fn cancel_export(state: State<'_, AppState>) -> bool {
    state.export_cancel.store(true, Ordering::SeqCst);
    true
}

// MARK: - MCP Server, Codex AgentConnect, Magic AI & Offline Analysis Commands (P6)

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LiveSyncPayload {
    project_rev: u64,
    cursors: Vec<AgentCursorEvent>,
}

#[tauri::command]
fn mcp_status(state: State<'_, AppState>) -> McpServerStatus {
    state.mcp_server.status()
}

#[tauri::command]
fn mcp_set_enabled(state: State<'_, AppState>, enabled: bool) -> McpServerStatus {
    state.mcp_server.set_enabled(enabled);
    state.mcp_server.status()
}

#[tauri::command]
fn mcp_live_sync(
    state: State<'_, AppState>,
    since_cursor_seq: u64,
) -> LiveSyncPayload {
    let rev = state.project_rev.load(Ordering::SeqCst);
    let cursors: Vec<AgentCursorEvent> = state
        .mcp_backend
        .cursor_events
        .lock()
        .iter()
        .filter(|e| e.seq > since_cursor_seq)
        .cloned()
        .collect();
    LiveSyncPayload {
        project_rev: rev,
        cursors,
    }
}

#[tauri::command]
fn agent_connect_status() -> Vec<AgentStatusItem> {
    agent_statuses(&default_home_dir(), &default_appdata_dir())
}

#[tauri::command]
fn agent_connect(state: State<'_, AppState>, app: AgentApp) -> Result<Vec<AgentStatusItem>, String> {
    let home = default_home_dir();
    let appdata = default_appdata_dir();
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("editmw.exe"));
    match app {
        AgentApp::Codex => {
            connect_codex(&home, &exe)?;
        }
        AgentApp::Antigravity => {
            connect_antigravity(&home, &exe)?;
        }
        AgentApp::ClaudeDesktop => {
            connect_claude_desktop(&appdata, &exe)?;
        }
        AgentApp::ClaudeCode => {
            connect_claude_code(&home, &state.mcp_server.endpoint())?;
        }
    }
    Ok(agent_statuses(&home, &appdata))
}

#[tauri::command]
fn agent_disconnect(app: AgentApp) -> Result<Vec<AgentStatusItem>, String> {
    let home = default_home_dir();
    let appdata = default_appdata_dir();
    match app {
        AgentApp::Codex => disconnect_codex(&home)?,
        AgentApp::Antigravity => disconnect_antigravity(&home)?,
        AgentApp::ClaudeDesktop => disconnect_claude_desktop(&appdata)?,
        AgentApp::ClaudeCode => disconnect_claude_code(&home)?,
    }
    Ok(agent_statuses(&home, &appdata))
}

#[tauri::command]
fn get_codex_models() -> Vec<CodexModelOption> {
    codex_models(&default_home_dir())
}

#[tauri::command]
fn magic_start(
    state: State<'_, AppState>,
    tab: MagicTab,
    request: String,
    model: Option<String>,
    effort: Option<String>,
) -> Result<MagicStatus, String> {
    let pointers = {
        let ws = state.workspace.lock();
        let ed = ws.active();
        MagicPointers {
            playhead: ed.playhead,
            selected: ed
                .selection
                .iter()
                .map(|id| id.to_string().to_uppercase())
                .collect(),
            in_point: ed.project.in_point,
            out_point: ed.project.out_point,
        }
    };
    state.playback.set_playing(false);
    state.magic.start(
        tab,
        request,
        model,
        effort,
        pointers,
        Arc::clone(&state.mcp_server),
        Arc::clone(&state.mcp_backend) as Arc<dyn editroom_mcp::McpBackend>,
        Arc::clone(&state.playback.media),
    )
}

#[tauri::command]
fn magic_status(state: State<'_, AppState>) -> MagicStatus {
    state.magic.status()
}

#[tauri::command]
fn magic_stop(state: State<'_, AppState>) -> MagicStatus {
    state.magic.stop(&state.mcp_server);
    state.magic.status()
}

#[tauri::command]
fn magic_clear_note(state: State<'_, AppState>) -> MagicStatus {
    state.magic.clear_note();
    state.magic.status()
}

#[tauri::command]
async fn ai_enhance_voice(state: State<'_, AppState>, asset_id: String) -> Result<bool, String> {
    let workspace = Arc::clone(&state.workspace);
    run_blocking(move || {
        let id = Uuid::parse_str(&asset_id).map_err(|_| "invalid asset_id".to_string())?;
        let path = {
            let ws = workspace.lock();
            ws.active()
                .project
                .asset(Some(id))
                .map(|a| PathBuf::from(a.effective_path()))
                .ok_or_else(|| "asset not found".to_string())?
        };
        let stems = ensure_voice_stems(&path)?;
        Ok(stems.is_ready())
    })
    .await?
}

// MARK: - Updates, Licenses & Packaging Helpers (P7)

#[tauri::command]
async fn check_updates(feed_url: Option<String>) -> updater::UpdateCheckResult {
    let current = env!("CARGO_PKG_VERSION").to_string();
    tauri::async_runtime::spawn_blocking(move || {
        updater::check_for_updates(&current, feed_url.as_deref())
    })
    .await
    .unwrap_or_else(|e| updater::UpdateCheckResult {
        status: "error".into(),
        current_version: env!("CARGO_PKG_VERSION").into(),
        latest_version: None,
        release_notes: None,
        download_url: None,
        portable_url: None,
        sha256: None,
        published_at: None,
        feed_url: updater::DEFAULT_UPDATE_FEED_URL.into(),
        checked_at: 0.0,
        error: Some(format!("update check task error: {e}")),
    })
}

#[tauri::command]
async fn download_update(url: String, sha256: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        updater::download_and_open_update(&url, sha256.as_deref())
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("download task error: {e}"))?
}

#[tauri::command]
fn get_licenses() -> updater::LicenseBundle {
    updater::bundled_licenses()
}

#[tauri::command]
fn open_app_folder(which: String) -> Result<(), String> {
    let path = if which == "install" {
        updater::install_dir()
    } else {
        updater::app_data_root()
    };
    updater::open_folder_in_explorer(&path)
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    updater::open_external_url(&url)
}

fn import_media_files_inner(
    workspace: &Mutex<WorkspaceState>,
    playback: &ProjectPlayback,
    paths: Vec<String>,
) -> Result<Vec<MediaAsset>, String> {
    let paths: Vec<String> = paths
        .into_iter()
        .filter(|p| editroom_media::is_supported_media_path(p))
        .collect();
    if paths.is_empty() {
        return Err("No supported media files".into());
    }
    let existing_by_path: std::collections::HashMap<String, Uuid> = {
        let ws = workspace.lock();
        ws.active()
            .project
            .assets
            .iter()
            .map(|a| (a.path.clone(), a.id))
            .collect()
    };
    let mut imported = Vec::with_capacity(paths.len());
    for p in paths {
        let existing_id = existing_by_path.get(&p).copied();
        let asset = playback.import_file(Path::new(&p), existing_id)?;
        imported.push(asset);
    }
    let mut ws = workspace.lock();
    let ed = ws.active_mut();
    for a in &imported {
        if let Some(slot) = ed.project.assets.iter_mut().find(|x| x.id == a.id || x.path == a.path) {
            *slot = a.clone();
        } else {
            ed.project.assets.push(a.clone());
            ed.is_dirty = true;
        }
    }
    let snap = ed.project.clone();
    drop(ws);
    playback.sync_project(&snap);
    Ok(imported)
}

#[tauri::command]
async fn import_sample_media(state: State<'_, AppState>) -> Result<EditorSnapshot, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let media_dir = find_tests_dir().join("media");
        let sample_names = [
            "sdr_h264_1080p30.mov",
            "hlg_hevc10_1080p30.mov",
            "portrait_rot90_1080x1920.mov",
            "photo_4032x3024.jpg",
            "tone_220hz_-6db.wav",
            "pinknoise.m4a",
        ];
        let mut paths = Vec::new();
        for name in sample_names {
            let p = media_dir.join(name);
            if p.exists() {
                paths.push(p.to_string_lossy().into_owned());
            }
        }
        if paths.is_empty() {
            return Err(format!("No sample media found in {}", media_dir.display()));
        }
        import_media_files_inner(&workspace, &playback, paths)?;
        let ws = workspace.lock();
        Ok(build_snapshot(&ws))
    })
    .await?
}

// MARK: - MediaStore, Meters & Project Playback Commands (P3)

#[tauri::command]
async fn import_media_files(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<MediaAsset>, String> {
    let workspace = Arc::clone(&state.workspace);
    let playback = Arc::clone(&state.playback);
    run_blocking(move || import_media_files_inner(&workspace, &playback, paths)).await?
}

#[tauri::command]
async fn media_thumbnail(state: State<'_, AppState>, asset_id: String) -> Result<Response, String> {
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        if let Ok(id) = Uuid::parse_str(&asset_id) {
            if let Some(rt) = playback.media.get(id) {
                if let Some(png) = rt.thumbnail_png {
                    return Response::new((*png).clone());
                }
            }
        }
        Response::new(Vec::new())
    })
    .await
}

#[tauri::command]
async fn media_waveform(
    state: State<'_, AppState>,
    asset_id: String,
    reversed: bool,
) -> Result<Option<Waveform>, String> {
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        let id = Uuid::parse_str(&asset_id).ok()?;
        playback
            .media
            .waveform(id, reversed)
            .map(|w| (*w).clone())
    })
    .await
}

#[tauri::command]
async fn media_scrub_strip_frame(
    state: State<'_, AppState>,
    asset_id: String,
    fraction: f64,
) -> Result<Response, String> {
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        if let Ok(id) = Uuid::parse_str(&asset_id) {
            if let Some(rt) = playback.media.get(id) {
                if let Some(strip) = rt.scrub_strip {
                    if let Some(frame) = strip.frame_at_fraction(fraction) {
                        return Response::new(frame.png_bytes.clone());
                    }
                }
            }
        }
        Response::new(Vec::new())
    })
    .await
}

#[tauri::command]
async fn audio_meters(state: State<'_, AppState>) -> Result<MeterSnapshot, String> {
    let playback = Arc::clone(&state.playback);
    run_blocking(move || playback.update_and_read_meters()).await
}

#[tauri::command]
async fn project_set_video_scopes(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    state.playback.set_scopes_enabled(enabled);
    Ok(())
}

#[tauri::command]
async fn project_video_scopes(state: State<'_, AppState>) -> Result<Response, String> {
    let playback = Arc::clone(&state.playback);
    run_blocking(move || Response::new(playback.latest_scopes())).await
}

#[tauri::command]
async fn project_render_frame(
    state: State<'_, AppState>,
    time_sec: f64,
    width: u32,
    height: u32,
    scrubbing: bool,
) -> Result<Response, String> {
    let playback = Arc::clone(&state.playback);
    run_blocking(move || {
        if scrubbing {
            playback.scrub(time_sec, true);
        }
        match playback.render_project_frame(time_sec, width, height, scrubbing) {
            Ok(bytes) => Response::new(bytes),
            Err(_) => Response::new(Vec::new()),
        }
    })
    .await
}

#[derive(Serialize)]
struct P1BenchReport {
    gpu_adapter: String,
    audio_device: String,
    v1_video_visible: bool,
    v1_red_patch_rgb: [u8; 3],
    v2_pip_visible: bool,
    v2_pip_sample_rgb: [u8; 3],
    html_overlay_visible: bool,
    html_overlay_rgb: [u8; 3],
    sustained_playback_fps: f64,
    dropped_frames: u64,
    av_drift_mean_abs_ms: f64,
    av_drift_max_abs_ms: f64,
    scrub_mean_ms: f64,
    scrub_p50_ms: f64,
    scrub_p95_ms: f64,
    scrub_max_ms: f64,
    screenshot_path: String,
}

fn find_tests_dir() -> PathBuf {
    let manifest_tests = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests");
    if manifest_tests.exists() {
        manifest_tests
    } else {
        PathBuf::from("tests")
    }
}

fn spawn_p1_bench(app: tauri::AppHandle, eng: Arc<PreviewEngine>) {
    std::thread::Builder::new()
        .name("p1-bench".into())
        .spawn(move || {
            // Wait for WebView2 rAF loop + exact 4K frame at 0.50s to paint onto WebGL2 canvas
            std::thread::sleep(Duration::from_millis(450));
            let _ = eng.scrub_and_packet(0.50);
            std::thread::sleep(Duration::from_millis(450));

            let vp = eng.viewport();
            let tests_dir = find_tests_dir();
            let shot_path = tests_dir.join("p1_window_capture.png");

            let mut v1_rgb = [0u8; 3];
            let mut v1_ok = false;
            let mut v2_rgb = [0u8; 3];
            let mut v2_ok = false;
            let mut overlay_rgb = [0u8; 3];
            let mut overlay_ok = false;

            if let Some(win) = app.get_webview_window("main") {
                match win_capture::capture_client_area(&win) {
                    Ok(cap) => {
                        if let Err(e) = cap.save_png(&shot_path) {
                            eprintln!("save_png error: {e}");
                        }

                        // 1) Sample Patch 2 (red: ~200, 40, 40) on Layer V1 outside V2 PiP & HUD
                        let rx = vp.x + (vp.width * 42) / 100;
                        let ry = vp.y + (vp.height * 24) / 100;
                        let p = cap.pixel(rx, ry);
                        v1_rgb = [p[0], p[1], p[2]];
                        v1_ok = p[0] > 150 && p[1] < 90 && p[2] < 90;

                        // 2) Sample inside Layer V2 4K PiP rect (x ~ 0.75, y ~ 0.70 of viewport)
                        // Note: without V2, x=0.75 sits in Patch 4 (blue: ~40, 60, 200). With V2 testsrc2, it differs!
                        let v2x = vp.x + (vp.width * 62) / 100;
                        let v2y = vp.y + (vp.height * 60) / 100;
                        let p2 = cap.pixel(v2x, v2y);
                        v2_rgb = [p2[0], p2[1], p2[2]];
                        // Verify V2 pixel is non-black and distinct from pure V1 blue patch (40, 60, 200)
                        let dist_blue = (p2[0] as i32 - 40).abs()
                            + (p2[1] as i32 - 60).abs()
                            + (p2[2] as i32 - 200).abs();
                        v2_ok = (p2[0] as u16 + p2[1] as u16 + p2[2] as u16) > 40 && dist_blue > 45;

                        // 3) Scan vertical strip crossing top border of HTML V2 frame (#FF4A1C)
                        let ox = vp.x + (vp.width * 72) / 100;
                        let oy_center = vp.y + (vp.height * 48) / 100;
                        for dy in -10i32..=10i32 {
                            let sy = (oy_center as i32 + dy).max(0) as u32;
                            let px = cap.pixel(ox, sy);
                            if px[0] > 210 && px[1] > 45 && px[1] < 120 && px[2] < 65 {
                                overlay_ok = true;
                                overlay_rgb = [px[0], px[1], px[2]];
                                break;
                            }
                        }
                    }
                    Err(e) => eprintln!("capture_client_area error: {e}"),
                }
            }

            // 2) Real-time 2-layer 4K30 playback + audio sync check (2.6 seconds)
            let _ = eng.scrub_and_packet(0.0);
            std::thread::sleep(Duration::from_millis(120));
            eng.set_playing(true);

            let mut drifts = Vec::with_capacity(50);
            let mut fps_samples = Vec::new();
            for i in 0..50 {
                std::thread::sleep(Duration::from_millis(50));
                let m = eng.metrics();
                if i >= 6 {
                    drifts.push(m.av_drift_ms.abs());
                    if m.render_fps > 1.0 {
                        fps_samples.push(m.render_fps);
                    }
                }
            }
            let final_play_metrics = eng.metrics();
            eng.set_playing(false);

            let sustained_fps = if fps_samples.is_empty() {
                final_play_metrics.render_fps
            } else {
                fps_samples.iter().sum::<f64>() / fps_samples.len() as f64
            };
            let drift_mean = if drifts.is_empty() {
                0.0
            } else {
                drifts.iter().sum::<f64>() / drifts.len() as f64
            };
            let drift_max = drifts.iter().copied().fold(0.0f64, f64::max);

            // 3) Playhead scrub latency across 30 timeline jumps
            let dur = final_play_metrics.duration_sec.max(1.0);
            let mut scrub_times = Vec::with_capacity(30);
            for i in 0..30 {
                let frac = ((i as f64 * 0.61803398875) % 1.0).clamp(0.02, 0.96);
                let (ms, _) = eng.scrub_and_packet(frac * dur);
                scrub_times.push(ms);
            }
            scrub_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let scrub_mean = scrub_times.iter().sum::<f64>() / scrub_times.len() as f64;
            let scrub_p50 = scrub_times[scrub_times.len() / 2];
            let scrub_p95 = scrub_times[(scrub_times.len() * 95) / 100];
            let scrub_max = *scrub_times.last().unwrap_or(&0.0);

            let report = P1BenchReport {
                gpu_adapter: final_play_metrics.gpu_adapter,
                audio_device: final_play_metrics.audio_device,
                v1_video_visible: v1_ok,
                v1_red_patch_rgb: v1_rgb,
                v2_pip_visible: v2_ok,
                v2_pip_sample_rgb: v2_rgb,
                html_overlay_visible: overlay_ok,
                html_overlay_rgb: overlay_rgb,
                sustained_playback_fps: (sustained_fps * 10.0).round() / 10.0,
                dropped_frames: final_play_metrics.dropped_frames,
                av_drift_mean_abs_ms: (drift_mean * 100.0).round() / 100.0,
                av_drift_max_abs_ms: (drift_max * 100.0).round() / 100.0,
                scrub_mean_ms: (scrub_mean * 100.0).round() / 100.0,
                scrub_p50_ms: (scrub_p50 * 100.0).round() / 100.0,
                scrub_p95_ms: (scrub_p95 * 100.0).round() / 100.0,
                scrub_max_ms: (scrub_max * 100.0).round() / 100.0,
                screenshot_path: shot_path.display().to_string(),
            };

            let json = serde_json::to_string_pretty(&report).unwrap_or_default();
            let _ = std::fs::write(tests_dir.join("p1_report.json"), &json);
            println!("P1_BENCH_REPORT {json}");

            std::thread::sleep(Duration::from_millis(150));
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.close();
            } else {
                app.exit(0);
            }
        })
        .expect("spawn p1-bench");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // Early `--mcp` stdio bridge mode (used by Codex CLI & Claude Desktop): never opens GUI!
    if args.iter().any(|a| a == "--mcp") {
        let from = args
            .windows(2)
            .find(|w| w[0] == "--from")
            .map(|w| w[1].as_str());
        let port = args
            .windows(2)
            .find(|w| w[0] == "--port")
            .and_then(|w| w[1].parse::<u16>().ok());
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("editmw.exe"));
        run_stdio_bridge(&exe, from, port);
        return;
    }

    for arg in &args {
        if arg == "--smoke-test" {
            SMOKE_TEST.store(true, Ordering::SeqCst);
        } else if arg == "--p1-bench" {
            P1_BENCH.store(true, Ordering::SeqCst);
        } else if arg == "--p4-verify" {
            P4_VERIFY.store(true, Ordering::SeqCst);
        } else if arg == "--p5-verify" {
            P5_VERIFY.store(true, Ordering::SeqCst);
        } else if arg == "--p6-verify" {
            P6_VERIFY.store(true, Ordering::SeqCst);
        } else if arg == "--p7-verify" {
            P7_VERIFY.store(true, Ordering::SeqCst);
        }
    }

    let initial_project_paths = single_instance::extract_project_paths(&args);
    let instance_guard = if single_instance::should_bypass_single_instance(&args) {
        None
    } else {
        match single_instance::PrimaryInstanceGuard::acquire_or_forward(&initial_project_paths) {
            Ok(Some(g)) => Some(g),
            Ok(None) => return, // Already running: forwarded args & focus request to primary.
            Err(_) => None,
        }
    };

    let workspace_arc = Arc::new(Mutex::new(WorkspaceState::new(default_recovery_dir())));
    let playback_arc = Arc::new(ProjectPlayback::new());
    let export_status_arc = Arc::new(Mutex::new(None));
    let export_cancel_arc = Arc::new(AtomicBool::new(false));
    let project_rev_arc = Arc::new(AtomicU64::new(0));
    let mcp_backend_arc = Arc::new(TauriMcpBackend {
        workspace: Arc::clone(&workspace_arc),
        playback: Arc::clone(&playback_arc),
        export_status: Arc::clone(&export_status_arc),
        export_cancel: Arc::clone(&export_cancel_arc),
        project_rev: Arc::clone(&project_rev_arc),
        cursor_seq: Arc::new(AtomicU64::new(0)),
        cursor_events: Arc::new(Mutex::new(Vec::new())),
    });
    let mcp_server_arc = Arc::new(
        McpServer::start(
            Arc::clone(&mcp_backend_arc) as Arc<dyn editroom_mcp::McpBackend>,
            DEFAULT_MCP_PORT,
        )
        .unwrap_or_else(|_| {
            McpServer::new_in_memory(Arc::clone(&mcp_backend_arc) as Arc<dyn editroom_mcp::McpBackend>)
        }),
    );

    tauri::Builder::default()
        .manage(AppState {
            workspace: Arc::clone(&workspace_arc),
            playback: Arc::clone(&playback_arc),
            preview: Mutex::new(None),
            export_status: export_status_arc,
            export_cancel: export_cancel_arc,
            project_rev: Arc::clone(&project_rev_arc),
            mcp_backend: mcp_backend_arc,
            mcp_server: mcp_server_arc,
            magic: Arc::new(MagicRunner::new()),
            _instance_guard: Mutex::new(None),
        })
        .setup(move |app| {
            // Open any `.room` / `.cutplay` files passed on initial CLI launch (e.g. Explorer double-click).
            if !initial_project_paths.is_empty() {
                let ws_ref = Arc::clone(&workspace_arc);
                let pb_ref = Arc::clone(&playback_arc);
                let rev_ref = Arc::clone(&project_rev_arc);
                let paths = initial_project_paths.clone();
                std::thread::Builder::new()
                    .name("editmw-open-cli".into())
                    .spawn(move || {
                        let mut opened_any = false;
                        for p in &paths {
                            if p.exists() {
                                let mut ws = ws_ref.lock();
                                if ws.open_project(p).is_ok() {
                                    let proj = ws.active().project.clone();
                                    drop(ws);
                                    ensure_project_assets_loaded(&pb_ref, &proj);
                                    pb_ref.sync_project(&proj);
                                    opened_any = true;
                                }
                            }
                        }
                        if opened_any {
                            rev_ref.fetch_add(1, Ordering::SeqCst);
                        }
                    })
                    .ok();
            }

            // Listen for future secondary launches (double-clicking another `.room` while EditMW is open).
            if let Some(guard) = instance_guard {
                let handle = app.handle().clone();
                let ws_ref = Arc::clone(&workspace_arc);
                let pb_ref = Arc::clone(&playback_arc);
                let rev_ref = Arc::clone(&project_rev_arc);
                guard.start_listener(move |msg| {
                    let mut opened_any = false;
                    for raw in &msg.paths {
                        let p = Path::new(raw);
                        if p.exists() {
                            let mut ws = ws_ref.lock();
                            if ws.open_project(p).is_ok() {
                                let proj = ws.active().project.clone();
                                drop(ws);
                                ensure_project_assets_loaded(&pb_ref, &proj);
                                pb_ref.sync_project(&proj);
                                opened_any = true;
                            }
                        }
                    }
                    if opened_any {
                        rev_ref.fetch_add(1, Ordering::SeqCst);
                    }
                    if msg.focus {
                        if let Some(win) = handle.get_webview_window("main") {
                            let _ = win.unminimize();
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                });
                *app.state::<AppState>()._instance_guard.lock() = Some(guard);
            }

            if P1_BENCH.load(Ordering::SeqCst) {
                let media_dir = find_tests_dir().join("media");
                match PreviewEngine::start(&media_dir) {
                    Ok(engine) => {
                        *app.state::<AppState>().preview.lock() = Some(engine);
                    }
                    Err(e) => {
                        eprintln!("PreviewEngine note: {e}");
                    }
                }
            }
            if P4_VERIFY.load(Ordering::SeqCst)
                || P5_VERIFY.load(Ordering::SeqCst)
                || P6_VERIFY.load(Ordering::SeqCst)
                || P7_VERIFY.load(Ordering::SeqCst)
            {
                let is_p5 = P5_VERIFY.load(Ordering::SeqCst);
                let is_p6 = P6_VERIFY.load(Ordering::SeqCst);
                let is_p7 = P7_VERIFY.load(Ordering::SeqCst);
                let state = app.state::<AppState>();
                let media_dir = find_tests_dir().join("media");
                let sample_names = [
                    "sdr_h264_1080p30.mov",
                    "hlg_hevc10_1080p30.mov",
                    "portrait_rot90_1080x1920.mov",
                    "photo_4032x3024.jpg",
                    "tone_220hz_-6db.wav",
                    "pinknoise.m4a",
                ];
                let mut imported = Vec::new();
                for name in sample_names {
                    let p = media_dir.join(name);
                    if p.exists() {
                        if let Ok(a) = state.playback.import_file(&p, None) {
                            imported.push(a);
                        }
                    }
                }
                {
                    let mut ws = state.workspace.lock();
                    let ed = ws.active_mut();
                    for a in &imported {
                        ed.project.assets.push(a.clone());
                    }
                    if let Some(v0) = imported.first() {
                        ed.playhead = 0.0;
                        ed.add_at_playhead(DragPayload::Asset(v0.id));
                    }
                    if let Some(v1) = imported.get(1) {
                        ed.playhead = 3.0;
                        ed.add_at_playhead(DragPayload::Asset(v1.id));
                    }
                    if let Some(audio_asset) = imported
                        .iter()
                        .find(|a| a.name.contains(if is_p5 { "pinknoise" } else { "tone_220hz" }))
                        .or_else(|| imported.iter().find(|a| a.name.contains("tone_220hz")))
                    {
                        ed.playhead = 0.5;
                        ed.add_at_playhead(DragPayload::Asset(audio_asset.id));
                    }
                    ed.playhead = 0.8;
                    ed.add_at_playhead(DragPayload::Text);
                    if is_p5 {
                        // Place GPU-rendered text clip on V2 overlapping playhead (1.2s) and apply Warm film look on V1
                        let v2_id = ed.project.video_tracks.get(1).map(|t| t.id);
                        for c in &mut ed.project.clips {
                            if c.kind == editroom_core::ClipKind::Text {
                                if let Some(tid) = v2_id {
                                    c.track_id = tid;
                                }
                                c.start = 0.4;
                                c.duration = 2.4;
                                c.text.string = "EditMW · P5 Live Effects".into();
                                c.text.bold = true;
                                c.text.size = 64.0;
                                c.text.y = 0.78;
                            }
                        }
                        if let Some(first_vid) = ed
                            .project
                            .clips
                            .iter_mut()
                            .find(|c| c.kind == editroom_core::ClipKind::Video)
                        {
                            let mut g = editroom_core::ColorGrade::default();
                            g.look = Some("Warm film".into());
                            g.look_intensity = 0.85;
                            first_vid.grade = Some(g);
                        }
                    }
                    if is_p6 {
                        let recipe = parse_local_recipe(
                            "Make a fast 6s video with Warm film look and title \"EditMW · P6 Magic\"",
                            &ed.project.assets,
                        );
                        if let Ok((cut, _steps, _note)) =
                            run_local_magic(&ed.project, &state.playback.media, &recipe)
                        {
                            ed.mutate(|p| *p = cut);
                        }
                        state.mcp_backend.push_cursor(AgentCursorEvent {
                            seq: 0,
                            agent: "Codex".into(),
                            color: agent_color_hex("Codex"),
                            tool: "set_grade".into(),
                            label: "Grade: Warm film".into(),
                            clip_id: ed.project.clips.first().map(|c| c.id.to_string().to_uppercase()),
                            time_sec: Some(1.2),
                            track: Some("V1".into()),
                            timestamp_unix: std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs_f64())
                                .unwrap_or(0.0),
                        });
                    }
                    // Select first video clip so Inspector shows Color Grade Look + wheels + Fades
                    if let Some(first_vid) = ed
                        .project
                        .clips
                        .iter()
                        .find(|c| c.kind == editroom_core::ClipKind::Video)
                    {
                        let mut sel = std::collections::HashSet::new();
                        sel.insert(first_vid.id);
                        if let Some(lid) = first_vid.link_id {
                            for c in &ed.project.clips {
                                if c.link_id == Some(lid) {
                                    sel.insert(c.id);
                                }
                            }
                        }
                        ed.selection = sel;
                    }
                    ed.playhead = 1.2;
                    let snap = ed.project.clone();
                    drop(ws);
                    state.playback.sync_project(&snap);
                }

                let handle = app.handle().clone();
                std::thread::Builder::new()
                    .name("ui-verify".into())
                    .spawn(move || {
                        std::thread::sleep(Duration::from_millis(3000));
                        let shot_name = if is_p7 {
                            "p7_window_capture.png"
                        } else if is_p6 {
                            "p6_window_capture.png"
                        } else if is_p5 {
                            "p5_window_capture.png"
                        } else {
                            "p4_window_capture.png"
                        };
                        let shot_path = find_tests_dir().join(shot_name);
                        if let Some(win) = handle.get_webview_window("main") {
                            match win_capture::capture_client_area(&win) {
                                Ok(cap) => {
                                    let _ = cap.save_png(&shot_path);
                                    println!(
                                        "{}_VERIFY_OK size={}x{} screenshot={}",
                                        if is_p7 {
                                            "P7"
                                        } else if is_p6 {
                                            "P6"
                                        } else if is_p5 {
                                            "P5"
                                        } else {
                                            "P4"
                                        },
                                        cap.width,
                                        cap.height,
                                        shot_path.display()
                                    );
                                }
                                Err(e) => eprintln!("UI_VERIFY_CAPTURE_ERR: {e}"),
                            }
                            std::thread::sleep(Duration::from_millis(150));
                            let _ = win.close();
                        } else {
                            handle.exit(0);
                        }
                    })
                    .ok();
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                let _ = window.state::<AppState>().workspace.lock().autosave_all();
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            set_preview_viewport,
            pull_preview_frame,
            set_playback,
            scrub_timeline,
            report_client_scrub_ms,
            set_layer2_transform,
            preview_metrics,
            editor_snapshot,
            workspace_tabs,
            active_project,
            new_tab,
            select_tab,
            move_tab,
            close_tab,
            close_other_tabs,
            open_project_file,
            save_project_file,
            project_undo,
            project_redo,
            project_apply,
            project_commit_live,
            project_set_blend_preview,
            project_flush_decoders,
            project_set_selection,
            project_add_at_playhead,
            project_drop_payload,
            project_split_at_playhead,
            project_split_clip,
            project_delete_selection,
            project_delete_assets,
            project_ripple_trim,
            project_detach_audio,
            project_duplicate_selection,
            project_add_dissolve,
            project_freeze_frame,
            project_reverse_selection,
            project_inspector_clipboard,
            project_copy_properties,
            project_paste_properties,
            project_copy_section,
            project_paste_section,
            project_copy_grade,
            project_reset_all_effects,
            project_remove_all_effects,
            project_close_all_gaps,
            project_add_track,
            project_delete_track,
            project_add_marker,
            project_delete_marker,
            project_set_in_out,
            project_playback_control,
            project_playback_status,
            dialog_pick_media,
            dialog_open_project,
            dialog_save_project,
            dialog_pick_folder,
            dialog_pick_lut,
            built_in_looks,
            default_export_dir,
            start_export,
            export_status,
            cancel_export,
            mcp_status,
            mcp_set_enabled,
            mcp_live_sync,
            agent_connect_status,
            agent_connect,
            agent_disconnect,
            get_codex_models,
            magic_start,
            magic_status,
            magic_stop,
            magic_clear_note,
            ai_enhance_voice,
            check_updates,
            download_update,
            get_licenses,
            open_app_folder,
            open_external_url,
            import_sample_media,
            import_media_files,
            media_thumbnail,
            media_waveform,
            media_scrub_strip_frame,
            audio_meters,
            project_set_video_scopes,
            project_video_scopes,
            project_render_frame,
        ])
        .run(tauri::generate_context!())
        .expect("error while running EditMW");
}
