//! Model Context Protocol (MCP) client supporting both Stdio and HTTP/SSE servers.

use std::{
    collections::HashMap,
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, LazyLock, Mutex,
    },
    time::{Duration, Instant},
};

use anyhow::{anyhow, Result};
use futures::StreamExt;
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
};

use crate::{
    protocol::{ConnectionCheck, McpServerConfig, McpTransport},
    providers::ToolDefinition,
    state::AppState,
};

#[derive(Clone, Debug)]
pub struct McpRemoteTool {
    pub server_id: String,
    pub tool_name: String,
    pub exposed_name: String,
    pub definition: ToolDefinition,
}

/// Tests an MCP server by performing the `initialize` + `tools/list` JSON-RPC handshake.
pub async fn test_mcp_server(http: &reqwest::Client, server: &McpServerConfig) -> ConnectionCheck {
    let started = Instant::now();
    // A connection test always performs a fresh handshake.
    forget_http_session(server);
    forget_stdio_session(server);
    if let Ok(mut neg) = MCP_FAIL_CACHE.lock() {
        neg.remove(&server.id);
    }
    match list_server_tools(http, server).await {
        Ok(tools) => {
            let latency_ms = Some(started.elapsed().as_millis() as u64);
            let names: Vec<String> = tools.iter().map(|t| t.tool_name.clone()).collect();
            ConnectionCheck {
                ok: true,
                message: format!("Connected · {} tools available", names.len()),
                models: names,
                latency_ms,
                named_models: Vec::new(),
                windows: Default::default(),
            }
        }
        Err(err) => ConnectionCheck {
            ok: false,
            message: err.to_string(),
            models: Vec::new(),
            latency_ms: None,
            named_models: Vec::new(),
            windows: Default::default(),
        },
    }
}

/// Short negative cache so unreachable MCP servers don't stall every turn for 15–20s.
static MCP_FAIL_CACHE: LazyLock<Mutex<HashMap<String, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Discovers tools from all enabled MCP servers concurrently, reusing a 5-minute
/// in-memory cache and a 30-second negative cache for unreachable servers.
pub async fn discover_enabled_tools_cached(
    state: &AppState,
    servers: &[McpServerConfig],
) -> Vec<McpRemoteTool> {
    const TTL: Duration = Duration::from_secs(300);
    const FAIL_TTL: Duration = Duration::from_secs(30);
    let mut all = Vec::new();
    let mut to_fetch = Vec::new();
    for server in servers.iter().filter(|s| s.enabled) {
        let cached = state.mcp_cache.lock().ok().and_then(|guard| {
            guard
                .get(&server.id)
                .filter(|(at, _)| at.elapsed() < TTL)
                .map(|(_, tools)| tools.clone())
        });
        if let Some(tools) = cached {
            all.extend(tools);
            continue;
        }
        let recently_failed = MCP_FAIL_CACHE
            .lock()
            .ok()
            .and_then(|guard| guard.get(&server.id).copied())
            .is_some_and(|at| at.elapsed() < FAIL_TTL);
        if recently_failed {
            continue;
        }
        to_fetch.push(server);
    }

    if !to_fetch.is_empty() {
        let http = state.mcp_http();
        let results = futures::future::join_all(
            to_fetch
                .into_iter()
                .map(|server| async move { (server.id.clone(), list_server_tools(http, server).await) }),
        )
        .await;
        for (server_id, res) in results {
            match res {
                Ok(mut tools) => {
                    tools.sort_by(|a, b| a.exposed_name.cmp(&b.exposed_name));
                    if let Ok(mut neg) = MCP_FAIL_CACHE.lock() {
                        neg.remove(&server_id);
                    }
                    if let Ok(mut guard) = state.mcp_cache.lock() {
                        guard.insert(server_id, (Instant::now(), tools.clone()));
                    }
                    all.extend(tools);
                }
                Err(_) => {
                    if let Ok(mut neg) = MCP_FAIL_CACHE.lock() {
                        neg.insert(server_id, Instant::now());
                    }
                }
            }
        }
    }
    all.sort_by(|a, b| a.exposed_name.cmp(&b.exposed_name));
    all
}

pub async fn list_server_tools(
    http: &reqwest::Client,
    server: &McpServerConfig,
) -> Result<Vec<McpRemoteTool>> {
    let resp = match server.transport {
        McpTransport::Stdio => stdio_rpc(server, "tools/list", json!({})).await?,
        McpTransport::HttpSse => http_rpc(http, server, "tools/list", json!({})).await?,
    };

    let arr = resp
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let safe_server = sanitize_ident(&server.id);
    let mut out = Vec::new();
    for item in arr {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("External MCP tool")
            .to_string();
        let parameters = item
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
        let exposed_name = format!("mcp__{safe_server}__{}", sanitize_ident(name));
        out.push(McpRemoteTool {
            server_id: server.id.clone(),
            tool_name: name.to_string(),
            exposed_name: exposed_name.clone(),
            definition: ToolDefinition {
                name: exposed_name,
                description: format!("[MCP: {}] {description}", server.name),
                parameters: Arc::new(parameters),
            },
        });
    }
    Ok(out)
}

pub async fn call_server_tool(
    http: &reqwest::Client,
    server: &McpServerConfig,
    tool_name: &str,
    arguments: Value,
) -> Result<String> {
    let params = json!({
        "name": tool_name,
        "arguments": arguments,
    });
    let resp = match server.transport {
        McpTransport::Stdio => stdio_rpc(server, "tools/call", params).await?,
        McpTransport::HttpSse => http_rpc(http, server, "tools/call", params).await?,
    };

    if let Some(content) = resp.get("content").and_then(Value::as_array) {
        let joined: Vec<String> = content
            .iter()
            .filter_map(|c| c.get("text").and_then(Value::as_str).map(String::from))
            .collect();
        if !joined.is_empty() {
            return Ok(joined.join("\n"));
        }
    }
    Ok(serde_json::to_string_pretty(&resp).unwrap_or_default())
}

struct StdioConn {
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next_id: u64,
}

static STDIO_POOL: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<Option<StdioConn>>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn stdio_key(server: &McpServerConfig) -> String {
    format!(
        "{}\n{}\n{}\n{}",
        server.id,
        server.command.trim(),
        server.args.trim(),
        server.env.trim()
    )
}

fn forget_stdio_session(server: &McpServerConfig) {
    let prefix = format!("{}\n", server.id);
    if let Ok(mut pool) = STDIO_POOL.lock() {
        pool.retain(|k, _| !k.starts_with(&prefix));
    }
}

async fn spawn_stdio_conn(server: &McpServerConfig) -> Result<StdioConn> {
    let cmd_name = server.command.trim();
    if cmd_name.is_empty() {
        return Err(anyhow!(
            "MCP server '{}' has no command configured.",
            server.name
        ));
    }
    let args = split_args(&server.args);
    let mut cmd = Command::new(cmd_name);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    crate::os::hide_windows_console(&mut cmd);
    for (k, v) in parse_env(&server.env) {
        cmd.env(k, v);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("Failed to launch MCP server '{cmd_name}': {e}"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("MCP stdin unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("MCP stdout unavailable"))?;
    let mut lines = BufReader::new(stdout).lines();

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "nil-agent", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let initialized_notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": {}
    });

    let write_init = async {
        stdin
            .write_all(format!("{init_req}\n{initialized_notif}\n").as_bytes())
            .await?;
        stdin.flush().await?;
        Ok::<(), std::io::Error>(())
    };
    tokio::time::timeout(Duration::from_secs(5), write_init)
        .await
        .map_err(|_| anyhow!("Timed out initializing MCP server"))??;

    // Wait for initialize response (id = 1)
    tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(line) = lines.next_line().await? {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                if v.get("id").and_then(Value::as_u64) == Some(1) {
                    if let Some(err) = v.get("error") {
                        return Err(anyhow!("MCP initialize error: {err}"));
                    }
                    return Ok(());
                }
            }
        }
        Err(anyhow!("MCP server closed during initialization"))
    })
    .await
    .map_err(|_| anyhow!("Timed out waiting for MCP initialize response"))??;

    Ok(StdioConn {
        _child: child,
        stdin,
        lines,
        next_id: 2,
    })
}

async fn stdio_send(conn: &mut StdioConn, method: &str, params: &Value) -> Result<Value> {
    let id = conn.next_id;
    conn.next_id += 1;
    let call_req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let write_req = async {
        conn.stdin
            .write_all(format!("{call_req}\n").as_bytes())
            .await?;
        conn.stdin.flush().await?;
        Ok::<(), std::io::Error>(())
    };
    tokio::time::timeout(Duration::from_secs(5), write_req)
        .await
        .map_err(|_| anyhow!("Timed out writing to MCP server"))??;

    tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(line) = conn.lines.next_line().await? {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                if v.get("id").and_then(Value::as_u64) == Some(id) {
                    if let Some(err) = v.get("error") {
                        return Err(anyhow!("MCP error: {err}"));
                    }
                    return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        }
        Err(anyhow!("MCP server closed without responding"))
    })
    .await
    .map_err(|_| anyhow!("Timed out waiting for MCP server response"))?
}

async fn stdio_rpc(server: &McpServerConfig, method: &str, params: Value) -> Result<Value> {
    let key = stdio_key(server);
    let slot = {
        let mut pool = STDIO_POOL.lock().unwrap_or_else(|p| p.into_inner());
        pool.entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(None)))
            .clone()
    };
    let mut guard = slot.lock().await;
    if let Some(conn) = guard.as_mut() {
        match stdio_send(conn, method, &params).await {
            Ok(val) => return Ok(val),
            Err(_) => {
                // Process died or timed out; drop (kills child) and respawn once
                *guard = None;
            }
        }
    }
    let mut conn = spawn_stdio_conn(server).await?;
    let res = stdio_send(&mut conn, method, &params).await;
    if res.is_ok() {
        *guard = Some(conn);
    }
    res
}

const MCP_MAX_BYTES: usize = 8 * 1024 * 1024;
const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const MCP_INITIALIZE_ID: u64 = 1;

/// Initialized HTTP MCP sessions, keyed by server id and URL. `None` means the
/// server finished the handshake without issuing a session id (a stateless
/// server). Reusing the session keeps server-side state (an open browser page,
/// a transaction) alive between tool calls and saves two round trips per call.
static HTTP_SESSIONS: LazyLock<Mutex<HashMap<String, Option<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(MCP_INITIALIZE_ID + 1);

fn session_key(server: &McpServerConfig) -> String {
    format!("{}\n{}", server.id, server.url.trim())
}

/// Forgets the HTTP session held for `server`, so the next call performs a
/// fresh handshake.
fn forget_http_session(server: &McpServerConfig) {
    if let Ok(mut sessions) = HTTP_SESSIONS.lock() {
        sessions.remove(&session_key(server));
    }
}

/// A non-success HTTP status from an MCP endpoint, kept typed so the caller can
/// tell an expired session (404, or 400 for servers that reject an unknown
/// session id that way) from other failures.
#[derive(Debug)]
struct McpHttpStatus {
    status: reqwest::StatusCode,
    message: String,
}

impl std::fmt::Display for McpHttpStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for McpHttpStatus {}

/// Speaks Streamable HTTP to an MCP server. The first call performs the
/// initialize handshake and remembers the server-issued session id; later
/// calls reuse it. If the server reports the session as gone, the handshake is
/// redone once and the request retried. Replies may be JSON or an SSE stream.
async fn http_rpc(
    http: &reqwest::Client,
    server: &McpServerConfig,
    method: &str,
    params: Value,
) -> Result<Value> {
    let url = server.url.trim();
    if url.is_empty() {
        return Err(anyhow!(
            "MCP server '{}' has no URL configured.",
            server.name
        ));
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(anyhow!("MCP server URL must be http:// or https://."));
    }

    let key = session_key(server);
    let cached = HTTP_SESSIONS
        .lock()
        .ok()
        .and_then(|sessions| sessions.get(&key).cloned());
    if let Some(session) = cached {
        match http_call(http, url, method, &params, session.as_deref()).await {
            Err(err) if is_expired_session(&err) => forget_http_session(server),
            other => return other,
        }
    }

    let session = http_initialize(http, url).await?;
    if let Ok(mut sessions) = HTTP_SESSIONS.lock() {
        sessions.insert(key, session.clone());
    }
    http_call(http, url, method, &params, session.as_deref()).await
}

fn is_expired_session(err: &anyhow::Error) -> bool {
    err.downcast_ref::<McpHttpStatus>().is_some_and(|e| {
        matches!(
            e.status,
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::BAD_REQUEST
        )
    })
}

/// Runs initialize + notifications/initialized and returns the session id the
/// server issued, if any.
async fn http_initialize(http: &reqwest::Client, url: &str) -> Result<Option<String>> {
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": MCP_INITIALIZE_ID,
        "method": "initialize",
        "params": {
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "nil-agent", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let (init_reply, session_id) =
        post_http_json(http, url, &initialize, Some(MCP_INITIALIZE_ID), None).await?;
    if let Some(err) = init_reply.get("error") {
        return Err(anyhow!("MCP initialize error: {err}"));
    }

    let initialized = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": {}
    });
    // Notification responses are optional; a server may answer with 202 and no body.
    let _ = post_http_json(http, url, &initialized, None, session_id.as_deref()).await;
    Ok(session_id)
}

async fn http_call(
    http: &reqwest::Client,
    url: &str,
    method: &str,
    params: &Value,
    session: Option<&str>,
) -> Result<Value> {
    let id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let call = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let (reply, _) = post_http_json(http, url, &call, Some(id), session).await?;
    if let Some(err) = reply.get("error") {
        return Err(anyhow!("MCP error: {err}"));
    }
    Ok(reply.get("result").cloned().unwrap_or(Value::Null))
}

async fn post_http_json(
    http: &reqwest::Client,
    url: &str,
    body: &Value,
    expected_id: Option<u64>,
    session: Option<&str>,
) -> Result<(Value, Option<String>)> {
    let mut req = http
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .timeout(Duration::from_secs(20))
        .json(body);
    // The protocol version belongs on every request after initialize.
    if expected_id != Some(MCP_INITIALIZE_ID) {
        req = req.header("MCP-Protocol-Version", MCP_PROTOCOL_VERSION);
    }
    if let Some(session) = session {
        req = req.header("Mcp-Session-Id", session);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| anyhow!("Could not reach MCP endpoint {url}: {e}"))?;
    let status = resp.status();
    let session_id = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    if status.is_redirection() {
        // Same-origin redirects are followed by the client; this one was not.
        let location = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("another address")
            .to_string();
        return Err(McpHttpStatus {
            status,
            message: format!(
                "MCP endpoint {url} redirected to {location}, which is a different site. \
                 If that is the right server, use that URL in the server settings."
            ),
        }
        .into());
    }
    if !status.is_success() {
        let detail = read_http_body(resp).await.unwrap_or_default();
        let detail: String = detail.chars().take(500).collect();
        return Err(McpHttpStatus {
            status,
            message: format!(
                "MCP endpoint returned HTTP {status}{}",
                if detail.trim().is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            ),
        }
        .into());
    }

    if expected_id.is_none() {
        let _ = read_http_body(resp).await;
        return Ok((Value::Null, session_id));
    }

    let is_sse = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"));

    let value = if is_sse {
        read_sse_response(resp, expected_id.unwrap_or_default()).await?
    } else {
        let text = read_http_body(resp).await?;
        if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text)
                .map_err(|e| anyhow!("Invalid JSON from MCP endpoint: {e}"))?
        }
    };
    Ok((value, session_id))
}

async fn read_http_body(resp: reqwest::Response) -> Result<String> {
    if resp
        .content_length()
        .is_some_and(|len| len > MCP_MAX_BYTES as u64)
    {
        return Err(anyhow!(
            "MCP response is larger than the {MCP_MAX_BYTES} byte limit."
        ));
    }
    let bytes = resp.bytes().await?;
    if bytes.len() > MCP_MAX_BYTES {
        return Err(anyhow!(
            "MCP response is larger than the {MCP_MAX_BYTES} byte limit."
        ));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Reads a Streamable HTTP SSE response until the JSON-RPC result with the
/// expected id arrives. Notifications and unrelated ids in the same stream are
/// ignored, and the total payload is bounded.
async fn read_sse_response(resp: reqwest::Response, expected_id: u64) -> Result<Value> {
    let mut stream = resp.bytes_stream();
    let mut parser = SseParser::new(expected_id);
    let mut total = 0usize;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| anyhow!("MCP SSE stream error: {e}"))?;
        total = total.saturating_add(bytes.len());
        if total > MCP_MAX_BYTES {
            return Err(anyhow!(
                "MCP SSE response is larger than the {MCP_MAX_BYTES} byte limit."
            ));
        }
        if let Some(value) = parser.push(&bytes) {
            return Ok(value);
        }
    }
    parser
        .finish()
        .ok_or_else(|| anyhow!("MCP SSE stream closed without returning the expected response."))
}

/// Incremental SSE reader that returns the JSON-RPC message with the expected
/// id. It buffers raw bytes, so a UTF-8 character split across two network
/// chunks is decoded only once both halves have arrived. Notifications and
/// unrelated ids in the same stream are ignored.
struct SseParser {
    expected_id: u64,
    buf: Vec<u8>,
    data: String,
}

impl SseParser {
    fn new(expected_id: u64) -> Self {
        Self {
            expected_id,
            buf: Vec::new(),
            data: String::new(),
        }
    }

    fn push(&mut self, bytes: &[u8]) -> Option<Value> {
        self.buf.extend_from_slice(bytes);
        let mut cursor = 0;
        let mut found = None;
        while let Some(rel) = self.buf[cursor..].iter().position(|&b| b == b'\n') {
            let end = cursor + rel;
            let raw = &self.buf[cursor..end];
            cursor = end + 1;
            let line = String::from_utf8_lossy(raw).into_owned();
            if let Some(value) = self.line(line.trim_end_matches('\r')) {
                found = Some(value);
                break;
            }
        }
        if cursor > 0 {
            self.buf.drain(..cursor);
        }
        found
    }

    /// Handles a last line without a trailing newline, and an event that was
    /// not followed by a blank line.
    fn finish(mut self) -> Option<Value> {
        if !self.buf.is_empty() {
            let raw = std::mem::take(&mut self.buf);
            let line = String::from_utf8_lossy(&raw).into_owned();
            if let Some(value) = self.line(line.trim_end_matches('\r')) {
                return Some(value);
            }
        }
        self.line("")
    }

    fn line(&mut self, line: &str) -> Option<Value> {
        if line.is_empty() {
            if self.data.is_empty() {
                return None;
            }
            let payload = std::mem::take(&mut self.data);
            return parse_sse_data(&payload).filter(|v| sse_matches_id(v, self.expected_id));
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(rest);
        }
        None
    }
}

fn parse_sse_data(payload: &str) -> Option<Value> {
    let payload = payload.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return None;
    }
    serde_json::from_str(payload).ok()
}

fn sse_matches_id(value: &Value, expected_id: u64) -> bool {
    match value.get("id") {
        Some(Value::Number(id)) => id.as_u64() == Some(expected_id),
        Some(Value::String(id)) => id.parse::<u64>().ok() == Some(expected_id),
        _ => false,
    }
}

fn sanitize_ident(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

fn split_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in raw.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn parse_env(raw: &str) -> Vec<(String, String)> {
    raw.lines()
        .filter_map(|line| {
            let (k, v) = line.split_once('=')?;
            let k = k.trim();
            if k.is_empty() {
                None
            } else {
                Some((k.to_string(), v.trim().to_string()))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_payload_parses_and_matches_numeric_or_string_ids() {
        let payload = "{\n  \"jsonrpc\": \"2.0\",\n  \"id\": 2,\n  \"result\": {\"ok\": true}\n}";
        let value = parse_sse_data(payload).expect("json");
        assert!(sse_matches_id(&value, 2));
        assert!(!sse_matches_id(&value, 1));

        let string_id = json!({ "jsonrpc": "2.0", "id": "2", "result": {} });
        assert!(sse_matches_id(&string_id, 2));
        assert!(parse_sse_data("[DONE]").is_none());
        assert!(parse_sse_data("not json").is_none());
    }

    #[test]
    fn sse_parser_keeps_utf8_split_across_chunks() {
        let event = "data: {\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"text\":\"caf\u{e9} \u{1f600}\"}}\n\n";
        let bytes = event.as_bytes();
        // Split inside the 4-byte emoji.
        let cut = event.find('\u{1f600}').unwrap() + 2;
        let mut parser = SseParser::new(7);
        assert!(parser.push(&bytes[..cut]).is_none());
        let value = parser.push(&bytes[cut..]).expect("event");
        assert_eq!(value["result"]["text"], "caf\u{e9} \u{1f600}");
    }

    #[test]
    fn sse_parser_skips_other_ids_and_reads_an_unterminated_last_event() {
        let mut parser = SseParser::new(3);
        assert!(parser
            .push(b"data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n")
            .is_none());
        assert!(parser
            .push(b"data: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{}}")
            .is_none());
        assert!(parser.finish().is_some());
    }
}
