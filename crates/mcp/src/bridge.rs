//! Port of `MCP/MCPBridge.swift` (`editmw.exe --mcp [--from codex|claude-app]`).
//!
//! Line-delimited JSON-RPC 2.0 stdio bridge for Codex CLI and Claude Desktop.
//! - Answers `initialize`, `ping`, `tools/list`, `resources/list`, and `prompts/list` locally
//!   without launching EditMW if the GUI isn't running yet.
//! - On the first `tools/call`, auto-launches `editmw.exe`, replays the cached `initialize`
//!   handshake, and proxies all requests over loopback HTTP to `http://127.0.0.1:<port>/mcp`.
//! - Writes NOTHING except valid JSON-RPC lines to stdout.

use std::io::{self, BufRead, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

use crate::server::{handle_handshake, method_opens_app, DEFAULT_MCP_PORT};

/// Posts a single JSON-RPC line to `http://127.0.0.1:<port>/mcp`.
/// Returns `(status_code, response_body, optional_session_id)`.
pub fn http_post_mcp(
    port: u16,
    body: &[u8],
    session_id: Option<&str>,
    from_app: Option<&str>,
) -> (u16, Vec<u8>, Option<String>) {
    let addr = format!("127.0.0.1:{port}");
    let Ok(mut stream) = TcpStream::connect_timeout(
        &addr.parse().unwrap(),
        Duration::from_millis(800),
    ) else {
        return (0, Vec::new(), None);
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));

    let mut req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(sid) = session_id {
        req.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
    }
    if let Some(from) = from_app {
        req.push_str(&format!("X-Editroom-From: {from}\r\n"));
    }
    req.push_str("\r\n");

    if stream.write_all(req.as_bytes()).is_err() || stream.write_all(body).is_err() {
        return (0, Vec::new(), None);
    }
    let _ = stream.flush();

    let mut resp = Vec::new();
    let _ = stream.read_to_end(&mut resp);
    let Some(hdr_end) = resp.windows(4).position(|w| w == b"\r\n\r\n") else {
        return (0, Vec::new(), None);
    };
    let head = std::str::from_utf8(&resp[..hdr_end]).unwrap_or("");
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut out_sid = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("mcp-session-id") {
                out_sid = Some(v.trim().to_string());
            }
        }
    }
    (status, resp[hdr_end + 4..].to_vec(), out_sid)
}

/// Runs the stdio MCP bridge loop until stdin closes.
pub fn run_stdio_bridge(exe_path: &Path, from_app: Option<&str>, port: Option<u16>) {
    let target_port = port.unwrap_or(DEFAULT_MCP_PORT);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    let mut session: Option<String> = None;
    let mut held_hello: Option<Vec<u8>> = None;
    let mut launched = false;

    let mut emit = |bytes: &[u8]| {
        if let Ok(s) = std::str::from_utf8(bytes) {
            let one_line = s.replace(['\r', '\n'], " ");
            let _ = writeln!(out, "{one_line}");
            let _ = out.flush();
        }
    };

    let launch_gui = |launched_flag: &mut bool| {
        if *launched_flag {
            return;
        }
        *launched_flag = true;
        let _ = Command::new(exe_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    };

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let data = trimmed.as_bytes();
        let parsed = serde_json::from_slice::<Value>(data).ok();
        let id = parsed.as_ref().and_then(|j| j.get("id")).cloned();
        let method = parsed
            .as_ref()
            .and_then(|j| j.get("method"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        // Non-tool requests never pop open the EditMW window if it's closed.
        if let Some(json_req) = &parsed {
            if !method_opens_app(method) {
                let (status, body, new_sid) =
                    http_post_mcp(target_port, data, session.as_deref(), from_app);
                if let Some(s) = new_sid {
                    session = Some(s);
                }
                let reply: Option<Vec<u8>> = if status == 200 {
                    Some(body)
                } else if status == 202 {
                    None
                } else if status == 0 {
                    if method == "initialize" {
                        held_hello = Some(data.to_vec());
                    }
                    if !method.is_empty() && id.is_some() {
                        let ans = handle_handshake(json_req).unwrap_or_else(|| {
                            json!({
                                "jsonrpc": "2.0",
                                "id": id.clone().unwrap_or(Value::Null),
                                "error": { "code": -32601, "message": format!("Method not found: {method}") }
                            })
                        });
                        serde_json::to_vec(&ans).ok()
                    } else {
                        None
                    }
                } else {
                    Some(body)
                };
                if let (Some(rep), Some(_)) = (reply, &id) {
                    emit(&rep);
                }
                continue;
            }
        }

        // Tool call: wait up to 20s for EditMW to start & listen if it isn't open yet.
        let mut reply: Option<Vec<u8>> = None;
        for _ in 0..80 {
            if let Some(hello) = held_hello.clone() {
                let (st, _, new_sid) = http_post_mcp(target_port, &hello, None, from_app);
                if let Some(s) = new_sid {
                    session = Some(s);
                }
                if st == 0 {
                    launch_gui(&mut launched);
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                held_hello = None;
            }

            let (status, body, new_sid) =
                http_post_mcp(target_port, data, session.as_deref(), from_app);
            if let Some(s) = new_sid {
                session = Some(s);
            }
            if status == 200 {
                reply = Some(body);
                launched = false;
                break;
            } else if status == 202 {
                launched = false;
                break;
            } else if status == 0 {
                launch_gui(&mut launched);
                std::thread::sleep(Duration::from_millis(250));
                continue;
            } else {
                reply = Some(body);
                break;
            }
        }

        if reply.is_none() && id.is_some() {
            let err = json!({
                "jsonrpc": "2.0",
                "id": id.clone().unwrap_or(Value::Null),
                "error": {
                    "code": -32000,
                    "message": "EditMW isn't answering. Open EditMW and make sure AI Agents are enabled in Settings > Magic."
                }
            });
            reply = serde_json::to_vec(&err).ok();
        }
        if let (Some(rep), Some(_)) = (reply, &id) {
            emit(&rep);
        }
    }
}
