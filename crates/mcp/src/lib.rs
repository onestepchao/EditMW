//! Model Context Protocol server (`127.0.0.1:47920/mcp`), `--mcp` stdio bridge,
//! 44 video-editing tools, contact-sheet generator, isolated Magic drafts,
//! and Windows Codex CLI / Claude `AgentConnect`.

pub mod agent_connect;
pub mod bridge;
pub mod contact_sheet;
pub mod draft;
pub mod server;
pub mod tools;

pub use agent_connect::{
    agent_statuses, antigravity_config_path, codex_config_path, codex_configured_model,
    codex_home_dir, codex_models, codex_uses_custom_provider, connect_antigravity,
    connect_claude_code, connect_claude_desktop, connect_codex, default_appdata_dir,
    default_home_dir, disconnect_antigravity, disconnect_claude_code, disconnect_claude_desktop,
    disconnect_codex, find_antigravity_cli, find_claude_cli, find_codex_cli,
    is_antigravity_connected, is_codex_connected, AgentApp, AgentConnectState, AgentStatusItem,
    CodexModelOption,
};
pub use bridge::{http_post_mcp, run_stdio_bridge};
pub use contact_sheet::make_contact_sheet_png;
pub use draft::{DraftRegistry, DraftStep, McpDraft};
pub use server::{
    display_client_name, handle_handshake, McpClient, McpServer, McpServerStatus, DEFAULT_MCP_PORT,
};
pub use tools::{
    agent_color_hex, call_tool, project_json, tool_definitions, AgentCursorEvent,
    ExportStatusSummary, McpBackend, MCP_INSTRUCTIONS,
};

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_core::{EditorState, MediaAsset, Project};
    use editroom_export::ExportSettings;
    use editroom_media::MediaStore;
    use parking_lot::Mutex;
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::sync::Arc;
    use uuid::Uuid;

    struct TestBackend {
        editor: Mutex<EditorState>,
        media: MediaStore,
        cursors: Mutex<Vec<AgentCursorEvent>>,
        slot: Mutex<String>,
        projects_loaded: Mutex<u64>,
    }

    impl TestBackend {
        fn new() -> Self {
            Self {
                editor: Mutex::new(EditorState::new("test")),
                media: MediaStore::new(48_000),
                cursors: Mutex::new(Vec::new()),
                slot: Mutex::new("tab-0".into()),
                projects_loaded: Mutex::new(0),
            }
        }
    }

    impl McpBackend for TestBackend {
        fn title(&self) -> String {
            "TestProject".into()
        }
        fn tab_identity(&self) -> (String, u64) {
            (self.slot.lock().clone(), *self.projects_loaded.lock())
        }
        fn file_path(&self) -> Option<PathBuf> {
            None
        }
        fn project_snapshot(&self) -> (Project, f64) {
            let ed = self.editor.lock();
            (ed.project.clone(), ed.playhead)
        }
        fn mutate_project(&self, f: Box<dyn FnOnce(&mut Project) + Send>) -> Result<Project, String> {
            let mut ed = self.editor.lock();
            ed.mutate(|p| f(p));
            Ok(ed.project.clone())
        }
        fn undo(&self) -> Result<usize, String> {
            let mut ed = self.editor.lock();
            if ed.undo() {
                Ok(ed.project.clips.len())
            } else {
                Err("Nothing to undo.".into())
            }
        }
        fn redo(&self) -> Result<usize, String> {
            let mut ed = self.editor.lock();
            if ed.redo() {
                Ok(ed.project.clips.len())
            } else {
                Err("Nothing to redo.".into())
            }
        }
        fn import_files(&self, paths: &[PathBuf]) -> Result<Vec<MediaAsset>, String> {
            let mut out = Vec::new();
            for p in paths {
                let a = self.media.import_file(p, None)?;
                out.push(a);
            }
            let mut ed = self.editor.lock();
            ed.mutate(|proj| {
                for a in &out {
                    proj.assets.push(a.clone());
                }
            });
            Ok(out)
        }
        fn save_project(&self) -> Result<(), String> {
            Ok(())
        }
        fn playback_control(&self, action: &str, time_sec: Option<f64>) -> Result<(f64, bool), String> {
            let mut ed = self.editor.lock();
            if let Some(t) = time_sec {
                ed.playhead = t;
            }
            Ok((ed.playhead, action == "play"))
        }
        fn render_frame_png(
            &self,
            _project: &Project,
            _time_sec: f64,
            _max_side: u32,
        ) -> Result<Vec<u8>, String> {
            // Minimal valid 2x2 RGBA PNG
            editroom_media::encode_png_rgba(2, 2, &[255; 16])
        }
        fn start_export(&self, _settings: ExportSettings, output_path: PathBuf) -> Result<String, String> {
            Ok(output_path.to_string_lossy().into_owned())
        }
        fn export_status(&self) -> Vec<ExportStatusSummary> {
            Vec::new()
        }
        fn auto_edit(&self) -> Result<Project, String> {
            Ok(self.editor.lock().project.clone())
        }
        fn record_cursor(&self, event: AgentCursorEvent) {
            self.cursors.lock().push(event);
        }
    }

    #[test]
    fn mcp_http_server_handshake_44_tools_live_edits_and_draft_isolation() {
        let backend = Arc::new(TestBackend::new());
        let server = McpServer::new_in_memory(backend.clone());

        let post = |path: &str, host: &str, origin: Option<&str>, sid: Option<&str>, body: Value| -> (u16, Value, Option<String>) {
            let raw_body = serde_json::to_vec(&body).unwrap();
            let mut req = format!(
                "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nX-Editroom-From: codex\r\n",
                raw_body.len()
            );
            if let Some(o) = origin {
                req.push_str(&format!("Origin: {o}\r\n"));
            }
            if let Some(s) = sid {
                req.push_str(&format!("Mcp-Session-Id: {s}\r\n"));
            }
            req.push_str("\r\n");
            let mut bytes = req.into_bytes();
            bytes.extend_from_slice(&raw_body);
            let (code, hdrs, resp) = server.dispatch_raw_http(&bytes).expect("http dispatch");
            let val: Value = serde_json::from_slice(&resp).unwrap_or(Value::Null);
            (code, val, hdrs.get("mcp-session-id").cloned())
        };

        // 0) Loopback CSRF guard rejects foreign Host & foreign Origin
        let (st, _, _) = post("/mcp", "evil.example.com", None, None, json!({}));
        assert_eq!(st, 403);
        let (st, _, _) = post("/mcp", "127.0.0.1:47920", Some("https://evil.example.com"), None, json!({}));
        assert_eq!(st, 403);

        // 1) Initialize handshake
        let (st, init, sid) = post(
            "/mcp",
            "127.0.0.1:47920",
            None,
            None,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "clientInfo": { "name": "codex-cli", "version": "0.174.0" }
                }
            }),
        );
        assert_eq!(st, 200);
        assert!(sid.is_some());
        assert_eq!(init["result"]["serverInfo"]["name"], "editmw");

        // Connected client tracked as "Codex"
        let status = server.status();
        assert!(status.clients.iter().any(|c| c.name == "Codex"));

        // 2) tools/list returns all 47 tools (v1.3.12 / main parity)
        let (st, list, _) = post(
            "/mcp",
            "127.0.0.1:47920",
            None,
            sid.as_deref(),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        );
        assert_eq!(st, 200);
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 47, "expected 47 MCP tools, got {}", tools.len());

        // 3) Live edit: add_title records Codex cursor event
        let (st, add_res, _) = post(
            "/mcp",
            "127.0.0.1:47920",
            None,
            sid.as_deref(),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "add_title",
                    "arguments": { "text": "Hello Codex", "start": 0.5, "duration": 2.5 }
                }
            }),
        );
        assert_eq!(st, 200);
        assert_eq!(add_res["result"]["isError"], false);
        assert_eq!(backend.project_snapshot().0.clips.len(), 1);
        assert_eq!(backend.cursors.lock()[0].agent, "Codex");

        // 4) Isolated MCPDraft does NOT mutate live timeline until committed!
        let (live_proj, live_ph) = backend.project_snapshot();
        let draft = server.drafts.open(live_proj, live_ph);
        let token = draft.lock().token.clone();
        let (st, draft_res, _) = post(
            &format!("/mcp?draft={token}"),
            "127.0.0.1:47920",
            None,
            None,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "add_solid",
                    "arguments": { "color": "#FF4A1C", "start": 4.0, "duration": 2.0 }
                }
            }),
        );
        assert_eq!(st, 200);
        assert_eq!(draft_res["result"]["isError"], false);
        assert_eq!(backend.project_snapshot().0.clips.len(), 1);
        assert_eq!(draft.lock().project.clips.len(), 2);

        // 5) Real video import + contact sheet (`look_at_media`) + `analyze_media` + `set_grade`
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/media/sdr_h264_1080p30.mov");
        if clip.exists() {
            let (st, imp, _) = post(
                "/mcp",
                "127.0.0.1:47920",
                None,
                sid.as_deref(),
                json!({
                    "jsonrpc": "2.0",
                    "id": 5,
                    "method": "tools/call",
                    "params": {
                        "name": "import_media",
                        "arguments": { "paths": [clip.to_string_lossy()] }
                    }
                }),
            );
            assert_eq!(st, 200);
            assert_eq!(imp["result"]["isError"], false);
            let asset_id = backend.project_snapshot().0.assets[0]
                .id
                .to_string()
                .to_uppercase();

            let (st, look, _) = post(
                "/mcp",
                "127.0.0.1:47920",
                None,
                sid.as_deref(),
                json!({
                    "jsonrpc": "2.0",
                    "id": 6,
                    "method": "tools/call",
                    "params": {
                        "name": "look_at_media",
                        "arguments": { "asset_id": asset_id, "frames": 4 }
                    }
                }),
            );
            assert_eq!(st, 200);
            assert_eq!(look["result"]["isError"], false);
            assert_eq!(look["result"]["content"][0]["type"], "image");
            assert_eq!(look["result"]["content"][0]["mimeType"], "image/png");

            let (st, added, _) = post(
                "/mcp",
                "127.0.0.1:47920",
                None,
                sid.as_deref(),
                json!({
                    "jsonrpc": "2.0",
                    "id": 7,
                    "method": "tools/call",
                    "params": {
                        "name": "add_clip",
                        "arguments": { "asset_id": asset_id, "start": 0.0, "duration": 2.0 }
                    }
                }),
            );
            assert_eq!(st, 200);
            assert_eq!(added["result"]["isError"], false);
            let vid_id = backend
                .project_snapshot()
                .0
                .clips
                .iter()
                .find(|c| c.kind == editroom_core::ClipKind::Video)
                .unwrap()
                .id
                .to_string()
                .to_uppercase();

            let (st, graded, _) = post(
                "/mcp",
                "127.0.0.1:47920",
                None,
                sid.as_deref(),
                json!({
                    "jsonrpc": "2.0",
                    "id": 8,
                    "method": "tools/call",
                    "params": {
                        "name": "set_grade",
                        "arguments": { "clip_ids": [vid_id], "look": "Warm film", "exposure": 0.25 }
                    }
                }),
            );
            assert_eq!(st, 200);
            assert_eq!(graded["result"]["isError"], false);
        }

        // 6) Undo reverts live edit cleanly
        let (st, undo_res, _) = post(
            "/mcp",
            "127.0.0.1:47920",
            None,
            sid.as_deref(),
            json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": { "name": "history", "arguments": { "action": "undo" } }
            }),
        );
        assert_eq!(st, 200);
        assert_eq!(undo_res["result"]["isError"], false);
    }

    #[test]
    fn codex_agent_connect_preserves_existing_toml_comments_and_other_servers() {
        let tmp_home = std::env::temp_dir().join(format!("editmw-codex-test-{}", Uuid::new_v4()));
        let codex_dir = tmp_home.join(".codex");
        std::fs::create_dir_all(&codex_dir).unwrap();
        let initial = "\
# User's Codex config
model = \"gpt-5.4\"
model_provider = \"custom\"

[mcp_servers.other_tool]
command = \"other.exe\"
args = [\"--serve\"]
";
        std::fs::write(codex_dir.join("config.toml"), initial).unwrap();

        let fake_exe = PathBuf::from(r"C:\Program Files\EditMW\editmw.exe");
        connect_codex(&tmp_home, &fake_exe).expect("connect_codex");
        assert!(is_codex_connected(&tmp_home));
        assert!(codex_uses_custom_provider(&tmp_home));
        assert_eq!(codex_configured_model(&tmp_home).as_deref(), Some("gpt-5.4"));
        assert!(codex_dir.join("config.toml.before-editmw").is_file());

        let after_connect = std::fs::read_to_string(codex_dir.join("config.toml")).unwrap();
        assert!(after_connect.contains("# User's Codex config"));
        assert!(after_connect.contains("[mcp_servers.other_tool]"));
        assert!(after_connect.contains("[mcp_servers.editmw]"));
        assert!(after_connect.contains(r#"args = ["--mcp", "--from", "codex"]"#));

        disconnect_codex(&tmp_home).expect("disconnect_codex");
        assert!(!is_codex_connected(&tmp_home));
        let after_disconnect = std::fs::read_to_string(codex_dir.join("config.toml")).unwrap();
        assert!(after_disconnect.contains("# User's Codex config"));
        assert!(after_disconnect.contains("[mcp_servers.other_tool]"));
        assert!(!after_disconnect.contains("[mcp_servers.editmw]"));

        let _ = std::fs::remove_dir_all(&tmp_home);
    }

    #[test]
    fn antigravity_connect_and_v1312_mcp_guards_effects_and_remove_range() {
        // 1) Antigravity lossless mcp_config.json connect/disconnect
        let tmp_home = std::env::temp_dir().join(format!("editmw-agy-test-{}", Uuid::new_v4()));
        let agy_dir = tmp_home.join(".gemini").join("antigravity");
        std::fs::create_dir_all(&agy_dir).unwrap();
        std::fs::write(
            agy_dir.join("mcp_config.json"),
            r#"{"mcpServers":{"keep_me":{"command":"foo.exe","args":["--bar"]}}}"#,
        )
        .unwrap();
        let fake_exe = PathBuf::from(r"C:\Program Files\EditMW\editmw.exe");
        connect_antigravity(&tmp_home, &fake_exe).expect("connect_antigravity");
        assert!(is_antigravity_connected(&tmp_home));
        let cfg: Value =
            serde_json::from_str(&std::fs::read_to_string(agy_dir.join("mcp_config.json")).unwrap())
                .unwrap();
        assert!(cfg["mcpServers"]["keep_me"].is_object());
        assert_eq!(
            cfg["mcpServers"]["editmw"]["args"],
            json!(["--mcp", "--from", "antigravity"])
        );
        disconnect_antigravity(&tmp_home).expect("disconnect_antigravity");
        assert!(!is_antigravity_connected(&tmp_home));
        let cfg2: Value =
            serde_json::from_str(&std::fs::read_to_string(agy_dir.join("mcp_config.json")).unwrap())
                .unwrap();
        assert!(cfg2["mcpServers"]["keep_me"].is_object());
        assert!(cfg2["mcpServers"].get("editmw").is_none());
        let _ = std::fs::remove_dir_all(&tmp_home);

        // 2) Cross-tab McpPlace guard, remove_range, overwrote report, and eq/grain/blend set_effects
        let backend = Arc::new(TestBackend::new());
        let server = McpServer::new_in_memory(backend.clone());
        let post = |sid: Option<&str>, body: Value| -> (u16, Value, Option<String>) {
            let raw_body = serde_json::to_vec(&body).unwrap();
            let mut req = format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:47920\r\nContent-Type: application/json\r\nContent-Length: {}\r\nX-Editroom-From: antigravity\r\n",
                raw_body.len()
            );
            if let Some(s) = sid {
                req.push_str(&format!("Mcp-Session-Id: {s}\r\n"));
            }
            req.push_str("\r\n");
            let mut bytes = req.into_bytes();
            bytes.extend_from_slice(&raw_body);
            let (code, hdrs, resp) = server.dispatch_raw_http(&bytes).expect("http dispatch");
            let val: Value = serde_json::from_slice(&resp).unwrap_or(Value::Null);
            (code, val, hdrs.get("mcp-session-id").cloned())
        };

        let (_, _, sid) = post(
            None,
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "antigravity", "version": "1.0" } }
            }),
        );
        let sid = sid.as_deref();
        assert!(server.status().clients.iter().any(|c| c.name == "Antigravity"));

        // Anchor session on initial tab with get_project
        let (_, gp, _) = post(
            sid,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "get_project", "arguments": {} } }),
        );
        assert_eq!(gp["result"]["isError"], false);

        // Add a solid at 0..6s on V1 and overwrite 2..4s on V1 -> should report `overwrote`
        let (_, s1, _) = post(
            sid,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "add_solid", "arguments": { "color": "#112233", "start": 0.0, "duration": 6.0, "track": "V1" } } }),
        );
        assert_eq!(s1["result"]["isError"], false);
        let (_, s2, _) = post(
            sid,
            json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "add_solid", "arguments": { "color": "#FF0000", "start": 2.0, "duration": 2.0, "track": "V1" } } }),
        );
        let s2_text = s2["result"]["content"][0]["text"].as_str().unwrap();
        assert!(s2_text.contains("\"overwrote\""), "expected overwrote report: {s2_text}");

        // set_effects applies grain + blend
        let solid_id = backend.project_snapshot().0.clips[0]
            .id
            .to_string()
            .to_uppercase();
        let (_, eff, _) = post(
            sid,
            json!({
                "jsonrpc": "2.0", "id": 5, "method": "tools/call",
                "params": {
                    "name": "set_effects",
                    "arguments": {
                        "clip_id": solid_id,
                        "grain": { "on": true, "amount": 30, "size": 25, "roughness": 50, "chroma": 20 },
                        "blend": { "on": true, "mode": "screen", "opacity": 70 }
                    }
                }
            }),
        );
        assert_eq!(eff["result"]["isError"], false);
        let c0 = &backend.project_snapshot().0.clips[0];
        assert_eq!(c0.grain.unwrap().amount, 30.0);
        assert_eq!(c0.blend.unwrap().mode, editroom_core::BlendMode::Screen);

        // remove_range closes 1..3s gap cleanly
        let dur_before = backend.project_snapshot().0.duration();
        let (_, rr, _) = post(
            sid,
            json!({
                "jsonrpc": "2.0", "id": 6, "method": "tools/call",
                "params": { "name": "remove_range", "arguments": { "start": 1.0, "end": 3.0 } }
            }),
        );
        assert_eq!(rr["result"]["isError"], false);
        assert!((backend.project_snapshot().0.duration() - (dur_before - 2.0)).abs() < 1e-4);

        // Simulate user switching tabs -> mutating edit is refused until get_project is called
        *backend.slot.lock() = "tab-1".into();
        let (_, refused, _) = post(
            sid,
            json!({
                "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                "params": { "name": "add_title", "arguments": { "text": "Wrong tab", "start": 0.0, "duration": 1.0 } }
            }),
        );
        assert_eq!(refused["result"]["isError"], true);
        let msg = refused["result"]["content"][0]["text"].as_str().unwrap();
        assert!(msg.contains("get_project"), "expected cross-tab refusal mentioning get_project: {msg}");

        // After get_project re-anchors, mutating edit succeeds again
        let (_, gp2, _) = post(
            sid,
            json!({ "jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": { "name": "get_project", "arguments": {} } }),
        );
        assert_eq!(gp2["result"]["isError"], false);
        let (_, ok_again, _) = post(
            sid,
            json!({
                "jsonrpc": "2.0", "id": 9, "method": "tools/call",
                "params": { "name": "add_title", "arguments": { "text": "Right tab", "start": 0.0, "duration": 1.0 } }
            }),
        );
        assert_eq!(ok_again["result"]["isError"], false);
    }
}
