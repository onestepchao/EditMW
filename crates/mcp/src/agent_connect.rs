//! Windows port of `MCP/AgentConnect.swift` with **Codex CLI** as the primary path.
//!
//! Manages one-click MCP registration for:
//! - **Codex CLI (`codex`)**: writes `[mcp_servers.editmw]` into `%USERPROFILE%\.codex\config.toml`
//!   (backing up `config.toml.before-editmw` once and preserving all other sections & comments),
//!   and discovers installed models from `models_cache.json` / `cc-switch-model-catalog.json` / `config.toml`.
//! - **Claude Desktop** (optional): edits `%APPDATA%\Claude\claude_desktop_config.json`.
//! - **Claude Code** (optional): invokes `claude mcp add/remove`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const CODEX_SECTION_HEADER: &str = "[mcp_servers.editmw]";
pub const CODEX_SECTION_PREFIX: &str = "[mcp_servers.editmw.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentApp {
    Codex,
    Antigravity,
    ClaudeDesktop,
    ClaudeCode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentConnectState {
    Missing,
    Ready,
    Connected,
    Failed(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStatusItem {
    pub app: AgentApp,
    pub title: String,
    pub state: AgentConnectState,
    pub detail: String,
    pub cli_path: Option<String>,
    pub config_path: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexModelOption {
    pub id: String,
    pub name: String,
    pub efforts: Vec<String>,
    pub default_effort: String,
}

pub fn default_home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(std::env::temp_dir)
}

pub fn default_appdata_dir() -> PathBuf {
    dirs::config_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(std::env::temp_dir)
}

pub fn codex_home_dir(home: &Path) -> PathBuf {
    if let Ok(env_home) = std::env::var("CODEX_HOME") {
        let p = PathBuf::from(env_home.trim());
        if !p.as_os_str().is_empty() && home == default_home_dir() {
            return p;
        }
    }
    home.join(".codex")
}

pub fn codex_config_path(home: &Path) -> PathBuf {
    codex_home_dir(home).join("config.toml")
}

/// Searches standard Windows locations & `PATH` for `codex.cmd` / `codex.exe`.
pub fn find_codex_cli(home: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(appdata) = dirs::config_dir() {
        candidates.push(appdata.join("npm").join("codex.cmd"));
        candidates.push(appdata.join("npm").join("codex.exe"));
    }
    candidates.push(home.join("AppData").join("Roaming").join("npm").join("codex.cmd"));
    candidates.push(home.join(".local").join("bin").join("codex.exe"));
    candidates.push(home.join(".cargo").join("bin").join("codex.exe"));
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join("codex.cmd"));
            candidates.push(dir.join("codex.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Searches standard Windows locations & `PATH` for Antigravity CLI (`agy.cmd` / `agy.exe`).
pub fn find_antigravity_cli(home: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    candidates.push(home.join(".local").join("bin").join("agy.exe"));
    candidates.push(home.join(".local").join("bin").join("agy.cmd"));
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let base = PathBuf::from(local_app);
        candidates.push(base.join("Programs").join("Antigravity").join("bin").join("agy.cmd"));
        candidates.push(base.join("Programs").join("Antigravity").join("bin").join("agy.exe"));
        candidates.push(base.join("Antigravity").join("bin").join("agy.exe"));
    }
    if let Some(appdata) = dirs::config_dir() {
        candidates.push(appdata.join("npm").join("agy.cmd"));
        candidates.push(appdata.join("npm").join("agy.exe"));
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join("agy.cmd"));
            candidates.push(dir.join("agy.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn antigravity_config_path(home: &Path) -> PathBuf {
    let win_dir = home.join(".gemini").join("antigravity");
    if win_dir.is_dir() {
        win_dir.join("mcp_config.json")
    } else {
        home.join(".gemini").join("config").join("mcp_config.json")
    }
}

pub fn is_antigravity_connected(home: &Path) -> bool {
    for cfg in [
        home.join(".gemini").join("antigravity").join("mcp_config.json"),
        home.join(".gemini").join("config").join("mcp_config.json"),
    ] {
        if let Ok(bytes) = fs::read(&cfg) {
            if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                if val
                    .get("mcpServers")
                    .and_then(|m| m.get("editmw").or_else(|| m.get("editroom")))
                    .is_some()
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Losslessly registers `mcpServers.editmw` inside Antigravity's `mcp_config.json`.
pub fn connect_antigravity(home: &Path, exe_path: &Path) -> Result<PathBuf, String> {
    let cfg = antigravity_config_path(home);
    if let Some(parent) = cfg.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut root: Value = fs::read(&cfg)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| json!({}));
    if !root.is_object() {
        root = json!({});
    }
    let servers = root
        .as_object_mut()
        .unwrap()
        .entry("mcpServers")
        .or_insert_with(|| json!({}));
    if !servers.is_object() {
        *servers = json!({});
    }
    servers.as_object_mut().unwrap().insert(
        "editmw".into(),
        json!({
            "command": exe_path.to_string_lossy(),
            "args": ["--mcp", "--from", "antigravity"],
        }),
    );
    let body = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    fs::write(&cfg, body).map_err(|e| format!("Couldn't update Antigravity's settings: {e}"))?;
    Ok(cfg)
}

/// Losslessly removes `mcpServers.editmw` from Antigravity's `mcp_config.json`.
pub fn disconnect_antigravity(home: &Path) -> Result<(), String> {
    for cfg in [
        home.join(".gemini").join("antigravity").join("mcp_config.json"),
        home.join(".gemini").join("config").join("mcp_config.json"),
    ] {
        let Ok(bytes) = fs::read(&cfg) else {
            continue;
        };
        let Ok(mut root) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        if let Some(servers) = root.get_mut("mcpServers").and_then(|v| v.as_object_mut()) {
            let changed = servers.remove("editmw").is_some() || servers.remove("editroom").is_some();
            if changed {
                let body = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
                fs::write(&cfg, body).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// Searches standard Windows locations & `PATH` for `claude.cmd` / `claude.exe`.
pub fn find_claude_cli(home: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    candidates.push(home.join(".local").join("bin").join("claude.exe"));
    candidates.push(home.join(".claude").join("local").join("claude.exe"));
    if let Some(appdata) = dirs::config_dir() {
        candidates.push(appdata.join("npm").join("claude.cmd"));
        candidates.push(appdata.join("npm").join("claude.exe"));
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join("claude.cmd"));
            candidates.push(dir.join("claude.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn toml_string(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Removes `[mcp_servers.editmw]` (and any nested `[mcp_servers.editmw.*]`) from a TOML string
/// while leaving every other line, section, and comment untouched.
pub fn remove_editmw_toml_section(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut skipping = false;
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            skipping = trimmed == CODEX_SECTION_HEADER || trimmed.starts_with(CODEX_SECTION_PREFIX);
        }
        if !skipping {
            out.push(line);
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join("\n")
}

pub fn is_codex_connected(home: &Path) -> bool {
    let cfg = codex_config_path(home);
    let Ok(text) = fs::read_to_string(&cfg) else {
        return false;
    };
    text.lines().any(|l| l.trim() == CODEX_SECTION_HEADER)
}

/// Checks if `%USERPROFILE%\.codex\config.toml` configures a custom `model_provider` or `base_url`
/// so Magic runs keep user provider routing intact instead of passing `--ignore-user-config`.
pub fn codex_uses_custom_provider(home: &Path) -> bool {
    let Ok(text) = fs::read_to_string(codex_config_path(home)) else {
        return false;
    };
    text.lines().any(|raw| {
        let l = raw.trim();
        !l.starts_with('#')
            && (l.starts_with("model_provider")
                || l.starts_with("[model_providers.")
                || l.starts_with("openai_base_url"))
    })
}

/// Extracts the active `model = "..."` setting from `%USERPROFILE%\.codex\config.toml` if present.
pub fn codex_configured_model(home: &Path) -> Option<String> {
    let text = fs::read_to_string(codex_config_path(home)).ok()?;
    for raw in text.lines() {
        let l = raw.trim();
        if l.starts_with('[') {
            break; // top-level keys only
        }
        if let Some(rest) = l.strip_prefix("model") {
            let rest = rest.trim_start();
            if let Some(val) = rest.strip_prefix('=') {
                let v = val.trim().trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Connects Codex CLI to EditMW by registering `[mcp_servers.editmw]` in `<home>\.codex\config.toml`.
pub fn connect_codex(home: &Path, exe_path: &Path) -> Result<PathBuf, String> {
    let codex_dir = codex_home_dir(home);
    fs::create_dir_all(&codex_dir)
        .map_err(|e| format!("failed to create {}: {e}", codex_dir.display()))?;
    let cfg = codex_dir.join("config.toml");
    let existing = fs::read_to_string(&cfg).unwrap_or_default();

    if !existing.is_empty() {
        let backup = codex_dir.join("config.toml.before-editmw");
        if !backup.exists() {
            let _ = fs::write(&backup, &existing);
        }
    }

    let mut text = remove_editmw_toml_section(&existing);
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    let exe_str = exe_path.to_string_lossy();
    text.push_str(&format!(
        "{CODEX_SECTION_HEADER}\ncommand = {}\nargs = [\"--mcp\", \"--from\", \"codex\"]\nstartup_timeout_sec = 30\ntool_timeout_sec = 300\n",
        toml_string(&exe_str)
    ));

    fs::write(&cfg, text).map_err(|e| format!("failed to write {}: {e}", cfg.display()))?;
    Ok(cfg)
}

/// Disconnects Codex CLI from EditMW by removing `[mcp_servers.editmw]` from `<home>\.codex\config.toml`.
pub fn disconnect_codex(home: &Path) -> Result<(), String> {
    let cfg = codex_config_path(home);
    let Ok(existing) = fs::read_to_string(&cfg) else {
        return Ok(());
    };
    let mut cleaned = remove_editmw_toml_section(&existing);
    if !cleaned.is_empty() {
        cleaned.push('\n');
    }
    fs::write(&cfg, cleaned).map_err(|e| format!("failed to write {}: {e}", cfg.display()))
}

/// Reads Codex models from `models_cache.json`, `cc-switch-model-catalog.json`, and `config.toml`.
pub fn codex_models(home: &Path) -> Vec<CodexModelOption> {
    let codex_dir = codex_home_dir(home);
    let default_efforts = vec![
        "low".to_string(),
        "medium".to_string(),
        "high".to_string(),
        "xhigh".to_string(),
    ];
    let mut out: Vec<CodexModelOption> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 1) Configured model in config.toml goes first if present
    if let Some(cfg_model) = codex_configured_model(home) {
        seen.insert(cfg_model.clone());
        out.push(CodexModelOption {
            id: cfg_model.clone(),
            name: format!("{cfg_model} (Codex default)"),
            efforts: default_efforts.clone(),
            default_effort: "medium".into(),
        });
    }

    // 2) Upstream Codex `models_cache.json`
    let cache_file = codex_dir.join("models_cache.json");
    if let Ok(bytes) = fs::read(&cache_file) {
        if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
            if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
                for m in arr {
                    let Some(slug) = m.get("slug").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    if !seen.insert(slug.to_string()) {
                        continue;
                    }
                    let name = m
                        .get("display_name")
                        .or_else(|| m.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or(slug)
                        .to_string();
                    let efforts: Vec<String> = m
                        .get("supported_reasoning_levels")
                        .and_then(|v| v.as_array())
                        .map(|levels| {
                            levels
                                .iter()
                                .filter_map(|l| l.get("effort").and_then(|e| e.as_str()))
                                .filter(|e| *e != "ultra")
                                .map(str::to_string)
                                .collect()
                        })
                        .filter(|v: &Vec<String>| !v.is_empty())
                        .unwrap_or_else(|| default_efforts.clone());
                    let default_effort = m
                        .get("default_reasoning_level")
                        .and_then(|v| v.as_str())
                        .unwrap_or("medium")
                        .to_string();
                    out.push(CodexModelOption {
                        id: slug.to_string(),
                        name,
                        efforts,
                        default_effort,
                    });
                }
            }
        }
    }

    // 3) `cc-switch-model-catalog.json` if present in `.codex`
    let cc_file = codex_dir.join("cc-switch-model-catalog.json");
    if let Ok(bytes) = fs::read(&cc_file) {
        if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
            let list = val
                .as_array()
                .or_else(|| val.get("models").and_then(|v| v.as_array()));
            if let Some(arr) = list {
                for m in arr {
                    let slug = m
                        .as_str()
                        .or_else(|| m.get("id").and_then(|v| v.as_str()))
                        .or_else(|| m.get("slug").and_then(|v| v.as_str()));
                    if let Some(slug) = slug {
                        if seen.insert(slug.to_string()) {
                            let name = m
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or(slug)
                                .to_string();
                            out.push(CodexModelOption {
                                id: slug.to_string(),
                                name,
                                efforts: default_efforts.clone(),
                                default_effort: "medium".into(),
                            });
                        }
                    }
                }
            }
        }
    }

    // 4) Fallback sensible defaults if no cache file exists
    if out.is_empty() {
        for (id, name) in [
            ("gpt-5.4", "GPT-5.4"),
            ("gpt-5.3-codex", "GPT-5.3 Codex"),
            ("gpt-5-codex", "GPT-5 Codex"),
            ("o3", "o3"),
        ] {
            out.push(CodexModelOption {
                id: id.into(),
                name: name.into(),
                efforts: default_efforts.clone(),
                default_effort: "medium".into(),
            });
        }
    }

    out
}

pub fn claude_desktop_config_path(appdata: &Path) -> PathBuf {
    appdata.join("Claude").join("claude_desktop_config.json")
}

pub fn is_claude_desktop_connected(appdata: &Path) -> bool {
    let Ok(bytes) = fs::read(claude_desktop_config_path(appdata)) else {
        return false;
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    val.get("mcpServers")
        .and_then(|m| m.get("editmw"))
        .is_some()
}

pub fn connect_claude_desktop(appdata: &Path, exe_path: &Path) -> Result<PathBuf, String> {
    let cfg = claude_desktop_config_path(appdata);
    if let Some(parent) = cfg.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut root: Value = fs::read(&cfg)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| json!({}));
    if !root.is_object() {
        root = json!({});
    }
    let servers = root
        .as_object_mut()
        .unwrap()
        .entry("mcpServers")
        .or_insert_with(|| json!({}));
    if !servers.is_object() {
        *servers = json!({});
    }
    servers.as_object_mut().unwrap().insert(
        "editmw".into(),
        json!({
            "command": exe_path.to_string_lossy(),
            "args": ["--mcp", "--from", "claude-app"],
        }),
    );
    let body = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    fs::write(&cfg, body).map_err(|e| e.to_string())?;
    Ok(cfg)
}

pub fn disconnect_claude_desktop(appdata: &Path) -> Result<(), String> {
    let cfg = claude_desktop_config_path(appdata);
    let Ok(bytes) = fs::read(&cfg) else {
        return Ok(());
    };
    let Ok(mut root) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(());
    };
    if let Some(servers) = root.get_mut("mcpServers").and_then(|v| v.as_object_mut()) {
        servers.remove("editmw");
    }
    let body = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    fs::write(&cfg, body).map_err(|e| e.to_string())
}

pub fn is_claude_code_connected(home: &Path) -> bool {
    let Ok(bytes) = fs::read(home.join(".claude.json")) else {
        return false;
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    val.get("mcpServers")
        .and_then(|m| m.get("editmw"))
        .is_some()
}

pub fn connect_claude_code(home: &Path, endpoint: &str) -> Result<(), String> {
    let cli = find_claude_cli(home).ok_or_else(|| "Claude Code CLI is not installed.".to_string())?;
    let out = run_cli_cmd(
        &cli,
        &["mcp", "add", "--scope", "user", "--transport", "http", "editmw", endpoint],
    )?;
    if out.0 == 0 {
        Ok(())
    } else {
        Err(out.1)
    }
}

pub fn disconnect_claude_code(home: &Path) -> Result<(), String> {
    let cli = find_claude_cli(home).ok_or_else(|| "Claude Code CLI is not installed.".to_string())?;
    let out = run_cli_cmd(&cli, &["mcp", "remove", "--scope", "user", "editmw"])?;
    if out.0 == 0 {
        Ok(())
    } else {
        Err(out.1)
    }
}

fn run_cli_cmd(cli: &Path, args: &[&str]) -> Result<(i32, String), String> {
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
    cmd.args(args);
    let output = cmd.output().map_err(|e| format!("failed to run {}: {e}", cli.display()))?;
    let code = output.status.code().unwrap_or(-1);
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&stderr);
    }
    Ok((code, combined))
}

/// Returns status for Codex CLI (primary), Antigravity (Gemini), Claude Desktop, and Claude Code.
pub fn agent_statuses(home: &Path, appdata: &Path) -> Vec<AgentStatusItem> {
    let codex_cli = find_codex_cli(home);
    let codex_cfg = codex_config_path(home);
    let codex_state = if is_codex_connected(home) {
        AgentConnectState::Connected
    } else if codex_cli.is_some() || codex_home_dir(home).is_dir() {
        AgentConnectState::Ready
    } else {
        AgentConnectState::Missing
    };

    let agy_cli = find_antigravity_cli(home);
    let agy_cfg = antigravity_config_path(home);
    let agy_present = agy_cli.is_some()
        || home.join(".gemini").join("antigravity").is_dir()
        || home.join(".gemini").join("config").is_dir();
    let agy_state = if is_antigravity_connected(home) {
        AgentConnectState::Connected
    } else if agy_present {
        AgentConnectState::Ready
    } else {
        AgentConnectState::Missing
    };

    let claude_desk_cfg = claude_desktop_config_path(appdata);
    let claude_desk_state = if is_claude_desktop_connected(appdata) {
        AgentConnectState::Connected
    } else if appdata.join("Claude").is_dir() {
        AgentConnectState::Ready
    } else {
        AgentConnectState::Missing
    };

    let claude_cli = find_claude_cli(home);
    let claude_code_state = if is_claude_code_connected(home) {
        AgentConnectState::Connected
    } else if claude_cli.is_some() {
        AgentConnectState::Ready
    } else {
        AgentConnectState::Missing
    };

    vec![
        AgentStatusItem {
            app: AgentApp::Codex,
            title: "Codex CLI (ChatGPT)".into(),
            state: codex_state,
            detail: "Primary Windows AI agent via ~/.codex/config.toml ([mcp_servers.editmw])".into(),
            cli_path: codex_cli.map(|p| p.to_string_lossy().into_owned()),
            config_path: Some(codex_cfg.to_string_lossy().into_owned()),
        },
        AgentStatusItem {
            app: AgentApp::Antigravity,
            title: "Antigravity (Gemini)".into(),
            state: agy_state,
            detail: "Google Antigravity MCP via ~/.gemini/.../mcp_config.json & `agy` CLI".into(),
            cli_path: agy_cli.map(|p| p.to_string_lossy().into_owned()),
            config_path: Some(agy_cfg.to_string_lossy().into_owned()),
        },
        AgentStatusItem {
            app: AgentApp::ClaudeDesktop,
            title: "Claude Desktop".into(),
            state: claude_desk_state,
            detail: "Optional MCP integration via %APPDATA%\\Claude\\claude_desktop_config.json".into(),
            cli_path: None,
            config_path: Some(claude_desk_cfg.to_string_lossy().into_owned()),
        },
        AgentStatusItem {
            app: AgentApp::ClaudeCode,
            title: "Claude Code CLI".into(),
            state: claude_code_state,
            detail: "Optional HTTP MCP via `claude mcp add`".into(),
            cli_path: claude_cli.map(|p| p.to_string_lossy().into_owned()),
            config_path: Some(home.join(".claude.json").to_string_lossy().into_owned()),
        },
    ]
}
