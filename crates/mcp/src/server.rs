//! Loopback Streamable HTTP MCP Server (port of `MCP/MCPServer.swift`).
//!
//! Listens exclusively on `127.0.0.1:47920/mcp` (falling back to an ephemeral port if another
//! EditMW instance holds 47920), enforces loopback `Host`/`Origin` CSRF checks, supports
//! isolated Magic draft runs via `/mcp?draft=<token>`, and answers JSON-RPC 2.0 MCP calls.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::draft::DraftRegistry;
use crate::tools::{call_tool, tool_definitions, McpBackend, MCP_INSTRUCTIONS};

pub const DEFAULT_MCP_PORT: u16 = 47920;
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpClient {
    pub id: String,
    pub name: String,
    pub last_seen_unix: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerStatus {
    pub running: bool,
    pub enabled: bool,
    pub port: Option<u16>,
    pub endpoint: Option<String>,
    pub clients: Vec<McpClient>,
    pub problem: Option<String>,
}

pub fn display_client_name(raw: &str) -> String {
    let s = raw.to_lowercase();
    if s.contains("antigravity") || s.contains("gemini") {
        return "Antigravity".into();
    }
    if s.contains("claude") {
        return "Claude".into();
    }
    if s.contains("codex") {
        return "Codex".into();
    }
    if s.contains("chatgpt") || s.contains("openai") {
        return "ChatGPT".into();
    }
    let clean = raw.replace(['-', '_'], " ");
    let mut chars = clean.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Agent".into(),
    }
}

/// Identifies which tab/project an external MCP session is currently bound to (`57d7453`),
/// preventing background AI tool calls from editing the wrong project when tabs change.
#[derive(Clone, Debug, PartialEq, Eq)]
struct McpPlace {
    slot: String,
    projects_loaded: u64,
    title: String,
}

fn is_session_rebinding_tool(name: &str) -> bool {
    matches!(
        name,
        "get_project" | "list_media" | "new_project" | "open_project" | "list_looks" | "export_status"
    )
}

pub fn jsonrpc_error(id: Option<&Value>, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id.cloned().unwrap_or(Value::Null),
        "error": { "code": code, "message": message },
    })
}

/// Stateless handshake methods (`initialize`, `ping`, `tools/list`, `resources/list`, `prompts/list`)
/// answered identically by both the HTTP server and the offline `--mcp` stdio bridge.
pub fn handle_handshake(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params");

    let ok = |result: Value| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        })
    };

    match method {
        "initialize" => {
            let asked = params
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str())
                .unwrap_or(PROTOCOL_VERSIONS[0]);
            let chosen = if PROTOCOL_VERSIONS.contains(&asked) {
                asked
            } else {
                PROTOCOL_VERSIONS[0]
            };
            Some(ok(json!({
                "protocolVersion": chosen,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": {
                    "name": "editmw",
                    "title": "EditMW",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": MCP_INSTRUCTIONS,
            })))
        }
        "ping" => Some(ok(json!({}))),
        "tools/list" => Some(ok(json!({ "tools": tool_definitions() }))),
        "resources/list" => Some(ok(json!({ "resources": [] }))),
        "resources/templates/list" => Some(ok(json!({ "resourceTemplates": [] }))),
        "prompts/list" => Some(ok(json!({ "prompts": [] }))),
        _ => None,
    }
}

pub fn method_opens_app(method: &str) -> bool {
    method == "tools/call"
}

pub struct McpServer {
    backend: Arc<dyn McpBackend>,
    enabled: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    port: u16,
    problem: Arc<Mutex<Option<String>>>,
    clients: Arc<Mutex<HashMap<String, McpClient>>>,
    places: Arc<Mutex<HashMap<String, McpPlace>>>,
    pub drafts: Arc<DraftRegistry>,
}

impl McpServer {
    /// Creates an in-process MCP server handle without binding a TCP port (for unit tests).
    pub fn new_in_memory(backend: Arc<dyn McpBackend>) -> Self {
        Self {
            backend,
            enabled: Arc::new(AtomicBool::new(true)),
            running: Arc::new(AtomicBool::new(false)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            port: 0,
            problem: Arc::new(Mutex::new(None)),
            clients: Arc::new(Mutex::new(HashMap::new())),
            places: Arc::new(Mutex::new(HashMap::new())),
            drafts: Arc::new(DraftRegistry::new()),
        }
    }

    /// Starts the local loopback MCP HTTP server on `preferred_port` (default 47920),
    /// falling back to any free loopback port (`0`) if `preferred_port` is occupied.
    pub fn start(backend: Arc<dyn McpBackend>, preferred_port: u16) -> Result<Self, String> {
        let (listener, problem_msg) = match TcpListener::bind(("127.0.0.1", preferred_port)) {
            Ok(l) => (l, None),
            Err(_) if preferred_port != 0 => {
                let l = TcpListener::bind(("127.0.0.1", 0))
                    .map_err(|e| format!("failed to bind MCP loopback socket: {e}"))?;
                (
                    l,
                    Some("Another copy of EditMW is answering AI apps; this one only runs its own Magic.".into()),
                )
            }
            Err(e) => return Err(format!("failed to bind MCP loopback socket: {e}")),
        };
        let actual_port = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;

        let enabled = Arc::new(AtomicBool::new(true));
        let running = Arc::new(AtomicBool::new(true));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let problem = Arc::new(Mutex::new(problem_msg));
        let clients = Arc::new(Mutex::new(HashMap::<String, McpClient>::new()));
        let places = Arc::new(Mutex::new(HashMap::<String, McpPlace>::new()));
        let drafts = Arc::new(DraftRegistry::new());

        let backend_c = Arc::clone(&backend);
        let enabled_c = Arc::clone(&enabled);
        let running_c = Arc::clone(&running);
        let stop_c = Arc::clone(&stop_flag);
        let clients_c = Arc::clone(&clients);
        let places_c = Arc::clone(&places);
        let drafts_c = Arc::new(DraftRegistry::new());
        let drafts_ret = Arc::clone(&drafts_c);

        std::thread::Builder::new()
            .name(format!("editmw-mcp-{actual_port}"))
            .spawn(move || {
                while !stop_c.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _addr)) => {
                            let backend_t = Arc::clone(&backend_c);
                            let enabled_t = Arc::clone(&enabled_c);
                            let clients_t = Arc::clone(&clients_c);
                            let places_t = Arc::clone(&places_c);
                            let drafts_t = Arc::clone(&drafts_c);
                            std::thread::spawn(move || {
                                handle_connection(
                                    stream,
                                    &*backend_t,
                                    &enabled_t,
                                    &clients_t,
                                    &places_t,
                                    &drafts_t,
                                );
                            });
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(12));
                        }
                        Err(_) => {
                            std::thread::sleep(Duration::from_millis(25));
                        }
                    }
                }
                running_c.store(false, Ordering::SeqCst);
            })
            .map_err(|e| format!("failed to spawn MCP server thread: {e}"))?;

        let _ = drafts;
        Ok(Self {
            backend,
            enabled,
            running,
            stop_flag,
            port: actual_port,
            problem,
            clients,
            places,
            drafts: drafts_ret,
        })
    }

    /// Processes a raw HTTP/1.1 request in-memory (identical pipeline to live TCP connections).
    pub fn dispatch_raw_http(&self, raw_http: &[u8]) -> Option<(u16, HashMap<String, String>, Vec<u8>)> {
        let req = parse_http_bytes(raw_http)?;
        let (status_line, headers, body) = process_request(
            req,
            &*self.backend,
            &self.enabled,
            &self.clients,
            &self.places,
            &self.drafts,
        );
        let code = status_line
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(500);
        let mut hmap = HashMap::new();
        for (k, v) in headers {
            hmap.insert(k.to_lowercase(), v);
        }
        Some((code, hmap, body))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::SeqCst);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    pub fn status(&self) -> McpServerStatus {
        let now = now_unix();
        let clients: Vec<McpClient> = self
            .clients
            .lock()
            .values()
            .filter(|c| now - c.last_seen_unix < 3600.0)
            .cloned()
            .collect();
        McpServerStatus {
            running: self.running.load(Ordering::SeqCst),
            enabled: self.enabled.load(Ordering::SeqCst),
            port: Some(self.port),
            endpoint: Some(self.endpoint()),
            clients,
            problem: self.problem.lock().clone(),
        }
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

struct HttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream) -> Option<HttpRequest> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end: usize;

    loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    }

    let head = std::str::from_utf8(&buf[..header_end - 4]).ok()?;
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }

    if headers
        .get("expect")
        .is_some_and(|e| e.eq_ignore_ascii_case("100-continue"))
    {
        let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = stream.flush();
    }

    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if content_len > 32 * 1024 * 1024 {
        return None;
    }

    while buf.len() - header_end < content_len {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }

    let body_end = (header_end + content_len).min(buf.len());
    Some(HttpRequest {
        method,
        path,
        headers,
        body: buf[header_end..body_end].to_vec(),
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    if !body.is_empty() {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

fn is_loopback_host(host: &str) -> bool {
    let clean = host.trim();
    if clean.starts_with('[') {
        clean.starts_with("[::1]")
    } else {
        let name = clean.split(':').next().unwrap_or("");
        matches!(name, "127.0.0.1" | "localhost")
    }
}

fn is_loopback_origin(origin: &str) -> bool {
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .unwrap_or("");
    let host = rest.split('/').next().unwrap_or("");
    is_loopback_host(host)
}

fn extract_draft_token(path: &str) -> Option<String> {
    let (_, query) = path.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "draft" && !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn parse_http_bytes(buf: &[u8]) -> Option<HttpRequest> {
    let header_end = find_subslice(buf, b"\r\n\r\n")? + 4;
    let head = std::str::from_utf8(&buf[..header_end - 4]).ok()?;
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(buf.len().saturating_sub(header_end));
    let body_end = (header_end + content_len).min(buf.len());
    Some(HttpRequest {
        method,
        path,
        headers,
        body: buf[header_end..body_end].to_vec(),
    })
}

fn handle_connection(
    mut stream: TcpStream,
    backend: &dyn McpBackend,
    enabled: &AtomicBool,
    clients: &Mutex<HashMap<String, McpClient>>,
    places: &Mutex<HashMap<String, McpPlace>>,
    drafts: &DraftRegistry,
) {
    let Some(req) = read_http_request(&mut stream) else {
        return;
    };
    let (status, headers, body) = process_request(req, backend, enabled, clients, places, drafts);
    let hdr_refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    write_http_response(&mut stream, status, &body, &hdr_refs);
}

fn process_request(
    req: HttpRequest,
    backend: &dyn McpBackend,
    enabled: &AtomicBool,
    clients: &Mutex<HashMap<String, McpClient>>,
    places: &Mutex<HashMap<String, McpPlace>>,
    drafts: &DraftRegistry,
) -> (&'static str, Vec<(String, String)>, Vec<u8>) {
    // Security: reject non-loopback Host or browser cross-origin requests (matches MCPServer.swift)
    let host = req.headers.get("host").map(String::as_str).unwrap_or("");
    if !is_loopback_host(host) {
        return ("403 Forbidden", Vec::new(), Vec::new());
    }
    if let Some(origin) = req.headers.get("origin") {
        if !origin.is_empty() && !is_loopback_origin(origin) {
            return ("403 Forbidden", Vec::new(), Vec::new());
        }
    }
    if !req.path.starts_with("/mcp") {
        return ("404 Not Found", Vec::new(), Vec::new());
    }

    let draft_token = extract_draft_token(&req.path);
    let active_draft = draft_token.as_deref().and_then(|t| drafts.find(t));

    // When AI Agents are turned off, only active local Magic drafts are admitted.
    if !enabled.load(Ordering::SeqCst) && active_draft.is_none() {
        return ("403 Forbidden", Vec::new(), Vec::new());
    }

    match req.method.as_str() {
        "POST" => {}
        "DELETE" => {
            if let Some(sid) = req.headers.get("mcp-session-id") {
                clients.lock().remove(sid);
                places.lock().remove(sid);
            }
            return ("200 OK", Vec::new(), Vec::new());
        }
        _ => {
            return (
                "405 Method Not Allowed",
                vec![("Allow".into(), "POST, DELETE".into())],
                Vec::new(),
            );
        }
    }

    let Ok(json_req) = serde_json::from_slice::<Value>(&req.body) else {
        let err = jsonrpc_error(None, -32700, "Parse error");
        let body = serde_json::to_vec(&err).unwrap_or_default();
        return (
            "400 Bad Request",
            vec![("Content-Type".into(), "application/json".into())],
            body,
        );
    };

    let method = json_req
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut session_id = req.headers.get("mcp-session-id").cloned();

    if method == "initialize" {
        let sid = Uuid::new_v4().to_string().to_uppercase();
        if draft_token.is_none() {
            let raw_name = json_req
                .get("params")
                .and_then(|p| p.get("clientInfo"))
                .and_then(|ci| ci.get("name"))
                .and_then(|n| n.as_str())
                .or_else(|| req.headers.get("x-editroom-from").map(String::as_str))
                .unwrap_or("Agent");
            clients.lock().insert(
                sid.clone(),
                McpClient {
                    id: sid.clone(),
                    name: display_client_name(raw_name),
                    last_seen_unix: now_unix(),
                },
            );
        }
        session_id = Some(sid);
    } else if draft_token.is_none() {
        if let Some(sid) = &session_id {
            let mut g = clients.lock();
            g.entry(sid.clone())
                .and_modify(|c| c.last_seen_unix = now_unix())
                .or_insert_with(|| McpClient {
                    id: sid.clone(),
                    name: display_client_name(
                        req.headers
                            .get("x-editroom-from")
                            .map(String::as_str)
                            .unwrap_or("Agent"),
                    ),
                    last_seen_unix: now_unix(),
                });
        }
    }

    // Notifications (no `id`) get 202 Accepted with no body
    if json_req.get("id").is_none() {
        return ("202 Accepted", Vec::new(), Vec::new());
    }

    let client_name = session_id
        .as_ref()
        .and_then(|sid| clients.lock().get(sid).map(|c| c.name.clone()))
        .unwrap_or_else(|| {
            if draft_token.is_some() {
                "Codex".into()
            } else {
                display_client_name(
                    req.headers
                        .get("x-editroom-from")
                        .map(String::as_str)
                        .unwrap_or("Agent"),
                )
            }
        });

    let reply = if let Some(hs) = handle_handshake(&json_req) {
        hs
    } else if method == "tools/call" {
        let id = json_req.get("id").cloned().unwrap_or(Value::Null);
        let params = json_req.get("params").cloned().unwrap_or_else(|| json!({}));
        let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let tool_args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

        if draft_token.is_some() && active_draft.is_none() {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": "This Magic edit was stopped or has finished. Stop now." }],
                    "isError": true,
                }
            })
        } else {
            // Keep AI edits out of the wrong project when the user switches tabs (`57d7453`).
            let wrong_project_msg = if active_draft.is_none() {
                if let Some(sid) = &session_id {
                    let (cur_slot, cur_loaded) = backend.tab_identity();
                    let cur_title = backend.title();
                    let cur_place = McpPlace {
                        slot: cur_slot,
                        projects_loaded: cur_loaded,
                        title: cur_title.clone(),
                    };
                    let mut pguard = places.lock();
                    if is_session_rebinding_tool(tool_name) {
                        None
                    } else if let Some(bound) = pguard.get(sid) {
                        if bound.slot != cur_place.slot
                            || bound.projects_loaded != cur_place.projects_loaded
                        {
                            Some(format!(
                                "The active tab changed from \"{}\" to \"{}\". Call get_project first before calling {tool_name} so edits go to the intended project.",
                                bound.title, cur_title
                            ))
                        } else {
                            None
                        }
                    } else {
                        pguard.insert(sid.clone(), cur_place);
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(refusal) = wrong_project_msg {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": refusal }],
                        "isError": true,
                    }
                })
            } else {
                let res = call_tool(
                    tool_name,
                    &tool_args,
                    backend,
                    &client_name,
                    active_draft.as_ref(),
                );
                if res.is_ok() && active_draft.is_none() {
                    if let Some(sid) = &session_id {
                        if is_session_rebinding_tool(tool_name) {
                            let (cur_slot, cur_loaded) = backend.tab_identity();
                            places.lock().insert(
                                sid.clone(),
                                McpPlace {
                                    slot: cur_slot,
                                    projects_loaded: cur_loaded,
                                    title: backend.title(),
                                },
                            );
                        }
                    }
                }
                match res {
                    Ok(content) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "content": content, "isError": false }
                    }),
                    Err(msg) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": msg }],
                            "isError": true,
                        }
                    }),
                }
            }
        }
    } else {
        jsonrpc_error(json_req.get("id"), -32601, &format!("Method not found: {method}"))
    };

    let body = serde_json::to_vec(&reply).unwrap_or_default();
    let mut out_headers = vec![("Content-Type".into(), "application/json".into())];
    if let Some(sid) = session_id {
        out_headers.push(("Mcp-Session-Id".into(), sid));
    }
    ("200 OK", out_headers, body)
}
