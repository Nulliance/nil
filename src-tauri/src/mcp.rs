//! Model Context Protocol (MCP) client supporting both Stdio and HTTP/SSE servers.

use std::{
    process::Stdio,
    time::{Duration, Instant},
};

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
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
pub async fn test_mcp_server(
    http: &reqwest::Client,
    server: &McpServerConfig,
) -> ConnectionCheck {
    let started = Instant::now();
    match list_server_tools(http, server).await {
        Ok(tools) => {
            let latency_ms = Some(started.elapsed().as_millis() as u64);
            let names: Vec<String> = tools.iter().map(|t| t.tool_name.clone()).collect();
            ConnectionCheck {
                ok: true,
                message: format!("Connected · {} tools available", names.len()),
                models: names,
                latency_ms,
            }
        }
        Err(err) => ConnectionCheck {
            ok: false,
            message: err.to_string(),
            models: Vec::new(),
            latency_ms: None,
        },
    }
}

/// Discovers tools from all enabled MCP servers, reusing a 5-minute in-memory cache
/// so Stdio servers aren't respawned on every turn and tool order stays deterministic.
pub async fn discover_enabled_tools_cached(
    state: &AppState,
    servers: &[McpServerConfig],
) -> Vec<McpRemoteTool> {
    const TTL: Duration = Duration::from_secs(300);
    let mut all = Vec::new();
    for server in servers.iter().filter(|s| s.enabled) {
        let cached = state
            .mcp_cache
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .get(&server.id)
                    .filter(|(at, _)| at.elapsed() < TTL)
                    .map(|(_, tools)| tools.clone())
            });
        if let Some(tools) = cached {
            all.extend(tools);
            continue;
        }
        if let Ok(mut tools) = list_server_tools(&state.http, server).await {
            tools.sort_by(|a, b| a.exposed_name.cmp(&b.exposed_name));
            if let Ok(mut guard) = state.mcp_cache.lock() {
                guard.insert(server.id.clone(), (Instant::now(), tools.clone()));
            }
            all.extend(tools);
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
                parameters,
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

async fn stdio_rpc(server: &McpServerConfig, method: &str, params: Value) -> Result<Value> {
    let cmd_name = server.command.trim();
    if cmd_name.is_empty() {
        return Err(anyhow!("MCP server '{}' has no command configured.", server.name));
    }
    let args = split_args(&server.args);
    let mut cmd = Command::new(cmd_name);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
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
            "clientInfo": { "name": "null-agent", "version": "0.1.0" }
        }
    });
    let initialized_notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": {}
    });
    let call_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": method,
        "params": params,
    });

    let write_all = async {
        stdin
            .write_all(format!("{init_req}\n{initialized_notif}\n{call_req}\n").as_bytes())
            .await?;
        stdin.flush().await?;
        Ok::<(), std::io::Error>(())
    };
    tokio::time::timeout(Duration::from_secs(5), write_all)
        .await
        .map_err(|_| anyhow!("Timed out writing to MCP server"))??;

    let result = tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(line) = lines.next_line().await? {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                if v.get("id").and_then(Value::as_i64) == Some(2) {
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
    .map_err(|_| anyhow!("Timed out waiting for MCP server response"))?;

    let _ = child.kill().await;
    result
}

async fn http_rpc(
    http: &reqwest::Client,
    server: &McpServerConfig,
    method: &str,
    params: Value,
) -> Result<Value> {
    let url = server.url.trim();
    if url.is_empty() {
        return Err(anyhow!("MCP server '{}' has no URL configured.", server.name));
    }
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    });
    let resp = http
        .post(url)
        .timeout(Duration::from_secs(15))
        .json(&body)
        .send()
        .await
        .map_err(|e| anyhow!("Could not reach MCP endpoint {url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(anyhow!("MCP endpoint returned HTTP {}", resp.status()));
    }
    let v: Value = resp
        .json()
        .await
        .map_err(|e| anyhow!("Invalid JSON from MCP endpoint: {e}"))?;
    if let Some(err) = v.get("error") {
        return Err(anyhow!("MCP error: {err}"));
    }
    Ok(v.get("result").cloned().unwrap_or(Value::Null))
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
