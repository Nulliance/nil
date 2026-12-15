//! Multi-provider streaming LLM client: Anthropic Messages API, OpenAI /
//! OpenAI-compatible / OpenCode Go / Ollama / LM Studio Chat Completions, and Google Gemini.

use std::{borrow::Cow, sync::Arc, time::{Duration, Instant}};

use anyhow::{anyhow, Result};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::protocol::{
    AppSettings, ConnectionCheck, LocalProtocol, LocalServerConfig, NamedModel, ProviderConfig,
    ProviderKind, ReasoningEffort, UsageStats, CLAUDE_CODE_ID, CODEX_ID, OPENCODE_GO_ID,
};
use crate::cli_agents::{self, AgentTurn, CLAUDE_CODE_PREFIX, CODEX_PREFIX};

/// UI model IDs for OpenCode Go carry this prefix (OpenCode's own `opencode-go/<model-id>`
/// form) so they never collide with the same model offered directly by Anthropic or OpenAI.
pub const OPENCODE_GO_PREFIX: &str = "opencode-go/";

/// Smallest `limit.output` among paid Go chat models in https://opencode.ai/inference/go/v1/models
/// (Hy4, Step 5, Qwen3.7 Plus, Gemini 4 Argon), so any max-output setting fits every Go model.
const OPENCODE_GO_MAX_OUTPUT: u32 = 65_536;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// An image or PDF sent to the model as itself, base64 encoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Media {
    pub name: String,
    pub mime: String,
    // Immutable; a cache hit or chat clone must not copy megabytes of base64.
    pub data: Arc<str>,
}

impl Media {
    pub fn is_image(&self) -> bool {
        self.mime.starts_with("image/")
    }

    /// Roughly what it costs in tokens: an image is about the same whatever
    /// its size once scaled, and a PDF goes by its length.
    fn tokens(&self) -> u32 {
        if self.is_image() {
            1_600
        } else {
            (self.data.len() / 50) as u32
        }
    }
}

#[derive(Clone, Debug)]
pub enum ChatMessage {
    System(String),
    /// What the person said, with any images and PDFs they attached.
    User(String, Vec<Media>),
    Assistant {
        text: String,
        /// Preserved within the active tool loop for DeepSeek reasoning KV-cache continuity;
        /// cleared across completed user turns to prevent chain-of-thought bloat.
        reasoning: Option<String>,
        tool_calls: Vec<ToolCall>,
    },
    Tool {
        tool_call_id: String,
        name: String,
        content: String,
    },
}

impl ChatMessage {
    /// A message from the person with nothing attached.
    #[allow(clippy::self_named_constructors)]
    pub fn user(text: String) -> Self {
        Self::User(text, Vec::new())
    }
}

#[derive(Clone, Debug)]
pub enum StreamDelta {
    Thinking(String),
    Text(String),
}

#[derive(Clone, Debug)]
pub struct ModelResponse {
    pub text: String,
    pub thinking: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: UsageStats,
}

#[derive(Clone, Debug)]
pub struct ResolvedRoute {
    pub kind: ProviderKind,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub is_local: bool,
}

/// Maps a UI model ID (including custom/local models) to its provider route.
pub fn resolve_route(settings: &AppSettings, model_id: &str) -> Result<ResolvedRoute> {
    let model = model_id.trim();
    if model.is_empty() {
        return Err(anyhow!("No model selected."));
    }
    let lower = model.to_ascii_lowercase();

    for (prefix, id) in [(CLAUDE_CODE_PREFIX, CLAUDE_CODE_ID), (CODEX_PREFIX, CODEX_ID)] {
        if lower.starts_with(prefix) {
            let provider = settings
                .providers
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| anyhow!("{id} is missing from Settings → Providers."))?;
            if !provider.enabled {
                return Err(anyhow!(
                    "{} is turned off in Settings → Providers.",
                    provider.name
                ));
            }
            return Ok(ResolvedRoute {
                kind: provider.kind,
                base_url: provider.base_url.trim().to_string(),
                api_key: String::new(),
                model: model[prefix.len()..].to_string(),
                is_local: false,
            });
        }
    }

    if lower.starts_with(OPENCODE_GO_PREFIX) {
        let provider = settings
            .providers
            .iter()
            .find(|p| p.id == OPENCODE_GO_ID)
            .ok_or_else(|| anyhow!("OpenCode Go is missing from Settings → Providers."))?;
        return provider_route(provider, &model[OPENCODE_GO_PREFIX.len()..]);
    }

    // Check custom models first to see if they explicitly target a named provider
    if let Some(custom) = settings.custom_models.iter().find(|m| m.id == model) {
        let p = custom.provider_name.to_ascii_lowercase();
        if p.contains("machine") || p.contains("local") || p.contains("ollama") {
            return Ok(local_route(&settings.local_server, model));
        }
        if let Some(provider) = settings.providers.iter().find(|cfg| {
            cfg.id.eq_ignore_ascii_case(&custom.provider_name)
                || cfg.name.eq_ignore_ascii_case(&custom.provider_name)
        }) {
            return provider_route(provider, model);
        }
    }

    // Heuristic routing by canonical model prefix (`gpt-oss-*` are local open-weights models)
    let target_id = if lower.starts_with("claude") {
        Some("anthropic")
    } else if (lower.starts_with("gpt-") && !lower.starts_with("gpt-oss"))
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.starts_with("chatgpt")
    {
        Some("openai")
    } else if lower.starts_with("gemini") {
        Some("google")
    } else {
        None
    };

    if let Some(pid) = target_id {
        if let Some(provider) = settings.providers.iter().find(|p| p.id == pid) {
            return provider_route(provider, model);
        }
    }

    // If a custom OpenAI-compatible provider is enabled & configured and local server isn't used
    if let Some(custom) = settings
        .providers
        .iter()
        .find(|p| p.id == "custom" && p.enabled && !p.base_url.trim().is_empty())
    {
        if lower.starts_with("grok") || lower.contains('/') {
            return provider_route(custom, model);
        }
    }

    // Default to local model server (Ollama / LM Studio / vLLM / llama.cpp)
    Ok(local_route(&settings.local_server, model))
}

fn provider_route(provider: &ProviderConfig, model: &str) -> Result<ResolvedRoute> {
    if !provider.enabled {
        return Err(anyhow!(
            "{} is turned off in Settings → Providers.",
            provider.name
        ));
    }
    if provider.api_key.trim().is_empty() {
        return Err(anyhow!(
            "Add your {} API key in Settings → Providers to use {model}.",
            provider.name
        ));
    }
    if provider.base_url.trim().is_empty() {
        return Err(anyhow!(
            "{} is missing a base URL in Settings → Providers.",
            provider.name
        ));
    }
    let base = provider.base_url.trim().trim_end_matches('/');
    let base_url = if provider.kind == ProviderKind::OpenCodeGo {
        opencode_go_chat_base(base)
    } else {
        base.to_string()
    };
    Ok(ResolvedRoute {
        kind: provider.kind,
        base_url,
        api_key: provider.api_key.trim().to_string(),
        model: model.to_string(),
        is_local: false,
    })
}

/// Go's OpenAI Chat Completions base: the plan base URL plus `/openai/v1`
/// (https://opencode.ai/docs/console/harnesses, "Base URLs").
fn opencode_go_chat_base(base: &str) -> String {
    if base.ends_with("/openai/v1") {
        base.to_string()
    } else {
        format!("{base}/openai/v1")
    }
}

/// Go's plan base URL (`https://opencode.ai/inference/go`), for `/v1/models` and `/v1/usage`.
fn opencode_go_plan_base(base: &str) -> &str {
    base.strip_suffix("/openai/v1").unwrap_or(base)
}

fn local_route(local: &LocalServerConfig, model: &str) -> ResolvedRoute {
    let base = local.base_url.trim().trim_end_matches('/');
    let base_url = if base.ends_with("/v1") {
        base.to_string()
    } else {
        format!("{base}/v1")
    };
    ResolvedRoute {
        kind: ProviderKind::OpenAiCompatible,
        base_url,
        api_key: local.api_key.trim().to_string(),
        model: model.to_string(),
        is_local: true,
    }
}

/// Executes a streaming chat completion across Anthropic, OpenAI/Local, or Gemini
/// with deterministic tool ordering and provider-native prompt caching.
#[allow(clippy::too_many_arguments)]
pub async fn complete_streaming<F>(
    http: &reqwest::Client,
    settings: &AppSettings,
    model_id: &str,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    cache_key: Option<&str>,
    turn: Option<&AgentTurn>,
    cancel: &mut watch::Receiver<bool>,
    on_delta: F,
) -> Result<ModelResponse>
where
    F: FnMut(StreamDelta) + Send,
{
    let route = resolve_route(settings, model_id)?;
    let started = Instant::now();
    if route.kind.is_program() {
        let provider = settings
            .providers
            .iter()
            .find(|p| p.kind == route.kind)
            .ok_or_else(|| anyhow!("Missing from Settings → Providers."))?;
        let mut resp = cli_agents::complete(
            settings,
            provider,
            &route.model,
            messages,
            cache_key,
            turn,
            cancel,
            on_delta,
        )
        .await?;
        resp.usage.model = model_id.to_string();
        resp.usage.elapsed_ms = started.elapsed().as_millis() as u64;
        if resp.usage.output_tokens == 0 {
            resp.usage.output_tokens = estimate_tokens(&resp.text);
        }
        return Ok(resp);
    }
    let temperature = settings.response_style.temperature();
    let max_tokens = match route.kind {
        ProviderKind::Google => settings.max_output_tokens.clamp(512, 1_048_576),
        ProviderKind::Anthropic | ProviderKind::OpenAi | ProviderKind::OpenAiCompatible => {
            settings.max_output_tokens.clamp(512, 128_000)
        }
        ProviderKind::OpenCodeGo => settings
            .max_output_tokens
            .clamp(512, OPENCODE_GO_MAX_OUTPUT),
        ProviderKind::ClaudeCode | ProviderKind::Codex => settings.max_output_tokens,
    };

    // Deterministic tool order keeps prefix hashes byte-identical across turns;
    // avoid cloning & re-sorting on every step when caller already sorted `tools`.
    let sorted_tools: std::borrow::Cow<'_, [ToolDefinition]> =
        if tools.windows(2).all(|w| w[0].name <= w[1].name) {
            std::borrow::Cow::Borrowed(tools)
        } else {
            let mut owned = tools.to_vec();
            owned.sort_by(|a, b| a.name.cmp(&b.name));
            std::borrow::Cow::Owned(owned)
        };

    let ollama = route.is_local && settings.local_server.protocol == LocalProtocol::Ollama;
    let mut resp = match route.kind {
        _ if ollama => {
            stream_ollama(
                http,
                &route,
                messages,
                &sorted_tools,
                temperature,
                max_tokens,
                ollama_num_ctx(settings, model_id),
                settings.reasoning,
                cancel,
                on_delta,
            )
            .await?
        }
        ProviderKind::Anthropic => {
            stream_anthropic(
                http,
                &route,
                messages,
                &sorted_tools,
                temperature,
                max_tokens,
                settings.reasoning,
                cancel,
                on_delta,
            )
            .await?
        }
        ProviderKind::Google => {
            stream_gemini(
                http,
                &route,
                messages,
                &sorted_tools,
                temperature,
                max_tokens,
                settings.reasoning,
                cancel,
                on_delta,
            )
            .await?
        }
        ProviderKind::OpenAi
        | ProviderKind::OpenAiCompatible
        | ProviderKind::OpenCodeGo
        | ProviderKind::ClaudeCode
        | ProviderKind::Codex => {
            stream_openai_compat(
                http,
                &route,
                messages,
                &sorted_tools,
                cache_key,
                temperature,
                max_tokens,
                settings.reasoning,
                cancel,
                on_delta,
            )
            .await?
        }
    };

    resp.usage.model = route.model;
    resp.usage.elapsed_ms = started.elapsed().as_millis() as u64;
    if resp.usage.input_tokens == 0 {
        resp.usage.input_tokens = estimate_messages_tokens(messages);
    }
    if resp.usage.output_tokens == 0 {
        resp.usage.output_tokens = estimate_tokens(&resp.text) + estimate_tokens(&resp.thinking);
    }
    Ok(resp)
}

pub fn estimate_tokens(text: &str) -> u32 {
    ((text.len() / 4) as u32).max(1)
}

pub fn estimate_messages_tokens(messages: &[ChatMessage]) -> u32 {
    messages
        .iter()
        .map(|m| match m {
            ChatMessage::System(s) => estimate_tokens(s),
            ChatMessage::User(s, media) => {
                estimate_tokens(s) + media.iter().map(Media::tokens).sum::<u32>()
            }
            ChatMessage::Assistant {
                text,
                reasoning,
                tool_calls,
            } => {
                estimate_tokens(text)
                    + reasoning.as_deref().map_or(0, estimate_tokens)
                    + tool_calls
                        .iter()
                        .map(|t| estimate_tokens(&t.arguments))
                        .sum::<u32>()
            }
            ChatMessage::Tool { content, .. } => estimate_tokens(content),
        })
        .sum()
}

/// Byte-oriented framing for SSE and NDJSON. A record can span many chunks,
/// including chunks split mid-codepoint. Inspect each byte for a newline once.
#[derive(Default)]
struct StreamLines {
    bytes: Vec<u8>,
    start: usize,
    scanned: usize,
}

impl StreamLines {
    fn push(&mut self, chunk: &[u8]) {
        if self.start > 0 {
            self.bytes.drain(..self.start);
            self.start = 0;
        }
        self.bytes.extend_from_slice(chunk);
    }

    fn next_line(&mut self) -> Option<&[u8]> {
        let remaining = &self.bytes[self.start..];
        let Some(offset) = remaining[self.scanned..].iter().position(|&b| b == b'\n') else {
            self.scanned = remaining.len();
            return None;
        };
        let end = self.scanned + offset;
        self.start += end + 1;
        self.scanned = 0;
        Some(&remaining[..end])
    }

    fn tail(&self) -> &[u8] {
        &self.bytes[self.start..]
    }
}

// ---------- OpenAI & OpenAI-Compatible (Ollama, LM Studio, vLLM, Custom) ----------

#[allow(clippy::too_many_arguments)]
async fn stream_openai_compat<F>(
    http: &reqwest::Client,
    route: &ResolvedRoute,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    cache_key: Option<&str>,
    temperature: f32,
    max_tokens: u32,
    reasoning: ReasoningEffort,
    cancel: &mut watch::Receiver<bool>,
    mut on_delta: F,
) -> Result<ModelResponse>
where
    F: FnMut(StreamDelta) + Send,
{
    let url = format!("{}/chat/completions", route.base_url);
    let body = build_openai_payload(
        route,
        messages,
        tools,
        cache_key,
        temperature,
        max_tokens,
        reasoning,
    );

    let mut req = http.post(&url).json(&body);
    drop(body);
    if !route.api_key.is_empty() {
        req = req.bearer_auth(&route.api_key);
    }
    if route.kind == ProviderKind::OpenCodeGo {
        req = req.header("x-opencode-session", opencode_session_id(cache_key));
    }

    let response = tokio::select! {
        res = req.send() => res.map_err(|e| friendly_http_error(route, e))?,
        _ = cancel.changed() => return Err(anyhow!("Cancelled")),
    };

    if !response.status().is_success() {
        let status = response.status();
        let err_body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Model API returned {status}: {}",
            extract_api_error(&err_body)
        ));
    }

    let mut text = String::new();
    let mut thinking = String::new();
    let mut tool_calls: Vec<ToolCall> = Vec::new();
    let mut usage = UsageStats::default();
    let mut lines = StreamLines::default();
    let mut in_think_tag = false;

    let mut stream = response.bytes_stream();
    'read: loop {
        let next_chunk = tokio::select! {
            chunk = stream.next() => chunk,
            _ = cancel.changed() => return Err(anyhow!("Cancelled")),
        };
        let Some(item) = next_chunk else {
            break;
        };
        let bytes = item.map_err(|e| anyhow!("Stream read error: {e}"))?;
        lines.push(&bytes);
        while let Some(raw) = lines.next_line() {
            let line_cow = String::from_utf8_lossy(raw);
            let line = line_cow.trim();
            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                break 'read;
            }
            let Ok(v) = serde_json::from_str::<Value>(data) else {
                continue;
            };

            if let Some(u) = v.get("usage") {
                if let Some(inp) = u.get("prompt_tokens").and_then(Value::as_u64) {
                    usage.input_tokens = inp as u32;
                }
                if let Some(out) = u.get("completion_tokens").and_then(Value::as_u64) {
                    usage.output_tokens = out as u32;
                }
                // OpenAI (`prompt_tokens_details.cached_tokens`) & DeepSeek (`prompt_cache_hit_tokens`)
                if let Some(cached) = u
                    .pointer("/prompt_tokens_details/cached_tokens")
                    .or_else(|| u.get("prompt_cache_hit_tokens"))
                    .and_then(Value::as_u64)
                {
                    usage.cached_tokens = cached as u32;
                }
            }

            let Some(delta) = v
                .get("choices")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("delta"))
            else {
                continue;
            };

            if let Some(reason) = delta
                .get("reasoning_content")
                .or_else(|| delta.get("reasoning"))
                .and_then(Value::as_str)
            {
                if !reason.is_empty() {
                    thinking.push_str(reason);
                    on_delta(StreamDelta::Thinking(reason.to_string()));
                }
            }

            if let Some(content) = delta.get("content").and_then(Value::as_str) {
                if !content.is_empty() {
                    route_think_tags(
                        content,
                        &mut in_think_tag,
                        &mut thinking,
                        &mut text,
                        &mut on_delta,
                    );
                }
            }

            if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let idx = call.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    while tool_calls.len() <= idx {
                        tool_calls.push(ToolCall {
                            id: format!("call_{}", tool_calls.len() + 1),
                            name: String::new(),
                            arguments: String::new(),
                        });
                    }
                    let slot = &mut tool_calls[idx];
                    if let Some(id) = call.get("id").and_then(Value::as_str) {
                        if !id.is_empty() {
                            slot.id = id.to_string();
                        }
                    }
                    if let Some(func) = call.get("function") {
                        if let Some(name) = func.get("name").and_then(Value::as_str) {
                            slot.name.push_str(name);
                        }
                        if let Some(args) = func.get("arguments").and_then(Value::as_str) {
                            slot.arguments.push_str(args);
                        }
                    }
                }
            }
        }
    }

    tool_calls.retain(|c| !c.name.is_empty());
    Ok(ModelResponse {
        text,
        thinking,
        tool_calls,
        usage,
    })
}

/// Go requires a stable `x-opencode-session` per conversation (https://opencode.ai/docs/go/,
/// "Where can I use it?"). Chat turns reuse the session's cache key; one-off utility calls
/// (titles, memory) are single requests and get a fresh ID.
fn opencode_session_id(cache_key: Option<&str>) -> String {
    match cache_key.filter(|k| !k.is_empty()) {
        Some(key) => key.to_string(),
        None => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            format!("nil-agent-oneshot-{nanos}")
        }
    }
}

/// Splits `<think>...</think>` blocks emitted by local reasoning models (DeepSeek/Qwen)
/// into dedicated Thinking vs Text streams.
fn route_think_tags<F>(
    piece: &str,
    in_think: &mut bool,
    thinking: &mut String,
    text: &mut String,
    on_delta: &mut F,
) where
    F: FnMut(StreamDelta),
{
    let mut rest = piece;
    while !rest.is_empty() {
        if *in_think {
            if let Some(end) = rest.find("</think>") {
                let before = &rest[..end];
                if !before.is_empty() {
                    thinking.push_str(before);
                    on_delta(StreamDelta::Thinking(before.to_string()));
                }
                *in_think = false;
                rest = &rest[end + "</think>".len()..];
            } else {
                thinking.push_str(rest);
                on_delta(StreamDelta::Thinking(rest.to_string()));
                break;
            }
        } else if let Some(start) = rest.find("<think>") {
            let before = &rest[..start];
            if !before.is_empty() {
                text.push_str(before);
                on_delta(StreamDelta::Text(before.to_string()));
            }
            *in_think = true;
            rest = &rest[start + "<think>".len()..];
        } else {
            text.push_str(rest);
            on_delta(StreamDelta::Text(rest.to_string()));
            break;
        }
    }
}

// ---------- Ollama's own chat API ----------
//
// Ollama is reached through its own `/api/chat` rather than its OpenAI-compatible
// one, because only its own API takes `num_ctx`: through the other, every model
// runs at Ollama's small default and quietly loses the start of a long chat.

/// Ollama's own API sits at the server's root, not under `/v1`.
fn ollama_root(base_url: &str) -> &str {
    let base = base_url.trim().trim_end_matches('/');
    base.strip_suffix("/v1").unwrap_or(base)
}

/// How much an Ollama model is asked to hold: its own window as discovered
/// (already within the cap), or the cap from Settings when it is not known.
fn ollama_num_ctx(settings: &AppSettings, model_id: &str) -> u32 {
    let cap = settings.local_server.context_tokens.max(OLLAMA_MIN_CONTEXT);
    settings
        .model_windows
        .get(model_id)
        .copied()
        .filter(|tokens| *tokens > 0)
        .unwrap_or(cap)
        .clamp(OLLAMA_MIN_CONTEXT, cap)
}

/// Below this a model cannot hold even the system prompt and its tools.
const OLLAMA_MIN_CONTEXT: u32 = 2_048;

fn build_ollama_payload(
    route: &ResolvedRoute,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    temperature: f32,
    max_tokens: u32,
    num_ctx: u32,
) -> Value {
    let api_messages: Vec<Value> = messages
        .iter()
        .map(|m| match m {
            ChatMessage::System(s) => json!({ "role": "system", "content": s }),
            ChatMessage::User(s, media) => {
                let mut obj = json!({ "role": "user", "content": with_unread(s, media, false) });
                let images: Vec<&str> = media
                    .iter()
                    .filter(|m| m.is_image())
                    .map(|m| m.data.as_ref())
                    .collect();
                if !images.is_empty() {
                    obj["images"] = json!(images);
                }
                obj
            }
            ChatMessage::Assistant {
                text,
                reasoning,
                tool_calls,
            } => {
                let mut obj = json!({ "role": "assistant", "content": text });
                if let Some(thought) = reasoning.as_deref().filter(|r| !r.is_empty()) {
                    obj["thinking"] = json!(thought);
                }
                if !tool_calls.is_empty() {
                    // Ollama takes the arguments as an object, not as text
                    let calls: Vec<Value> = tool_calls
                        .iter()
                        .map(|tc| {
                            let arguments = serde_json::from_str::<Value>(&tc.arguments)
                                .ok()
                                .filter(Value::is_object)
                                .unwrap_or_else(|| json!({}));
                            json!({ "function": { "name": tc.name, "arguments": arguments } })
                        })
                        .collect();
                    obj["tool_calls"] = Value::Array(calls);
                }
                obj
            }
            ChatMessage::Tool { name, content, .. } => json!({
                "role": "tool",
                "tool_name": name,
                "content": content,
            }),
        })
        .collect();

    let mut body = json!({
        "model": route.model,
        "messages": [],
        "stream": true,
        "options": {
            "num_ctx": num_ctx,
            "num_predict": max_tokens,
            "temperature": temperature,
        },
    });
    body["messages"] = Value::Array(api_messages);
    if !tools.is_empty() {
        let defs: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters,
                    }
                })
            })
            .collect();
        body["tools"] = Value::Array(defs);
    }
    body
}

/// A reply from Ollama as it arrives, one JSON object per line.
#[derive(Default)]
struct OllamaReply {
    text: String,
    thinking: String,
    tool_calls: Vec<ToolCall>,
    usage: UsageStats,
    in_think_tag: bool,
}

impl OllamaReply {
    /// Takes in one line of the stream. Returns whether the reply is over.
    fn feed<F>(&mut self, line: &str, on_delta: &mut F) -> Result<bool>
    where
        F: FnMut(StreamDelta),
    {
        let line = line.trim();
        if line.is_empty() {
            return Ok(false);
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(false);
        };
        if let Some(err) = v.get("error").and_then(Value::as_str) {
            return Err(anyhow!("Ollama: {err}"));
        }
        if let Some(message) = v.get("message") {
            if let Some(thought) = message.get("thinking").and_then(Value::as_str) {
                if !thought.is_empty() {
                    self.thinking.push_str(thought);
                    on_delta(StreamDelta::Thinking(thought.to_string()));
                }
            }
            if let Some(content) = message.get("content").and_then(Value::as_str) {
                if !content.is_empty() {
                    route_think_tags(
                        content,
                        &mut self.in_think_tag,
                        &mut self.thinking,
                        &mut self.text,
                        on_delta,
                    );
                }
            }
            for call in message
                .get("tool_calls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(function) = call.get("function") else {
                    continue;
                };
                let name = function
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                let arguments = match function.get("arguments") {
                    Some(Value::String(text)) => text.clone(),
                    Some(value) => value.to_string(),
                    None => "{}".to_string(),
                };
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .map_or_else(
                        || format!("call_{}", self.tool_calls.len() + 1),
                        str::to_string,
                    );
                self.tool_calls.push(ToolCall {
                    id,
                    name: name.to_string(),
                    arguments,
                });
            }
        }
        if v.get("done").and_then(Value::as_bool) == Some(true) {
            if let Some(input) = v.get("prompt_eval_count").and_then(Value::as_u64) {
                self.usage.input_tokens = input as u32;
            }
            if let Some(output) = v.get("eval_count").and_then(Value::as_u64) {
                self.usage.output_tokens = output as u32;
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn finish(self) -> ModelResponse {
        ModelResponse {
            text: self.text,
            thinking: self.thinking,
            tool_calls: self.tool_calls,
            usage: self.usage,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn stream_ollama<F>(
    http: &reqwest::Client,
    route: &ResolvedRoute,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    temperature: f32,
    max_tokens: u32,
    num_ctx: u32,
    reasoning: ReasoningEffort,
    cancel: &mut watch::Receiver<bool>,
    mut on_delta: F,
) -> Result<ModelResponse>
where
    F: FnMut(StreamDelta) + Send,
{
    let url = format!("{}/api/chat", ollama_root(&route.base_url));
    let mut body = build_ollama_payload(route, messages, tools, temperature, max_tokens, num_ctx);
    if let Some(level) = ollama_think(&route.model, reasoning) {
        body["think"] = json!(level);
    }

    let mut req = http.post(&url).json(&body);
    drop(body);
    if !route.api_key.is_empty() {
        req = req.bearer_auth(&route.api_key);
    }
    let response = tokio::select! {
        res = req.send() => res.map_err(|e| friendly_http_error(route, e))?,
        _ = cancel.changed() => return Err(anyhow!("Cancelled")),
    };
    if !response.status().is_success() {
        let status = response.status();
        let err_body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Model API returned {status}: {}",
            extract_api_error(&err_body)
        ));
    }

    let mut reply = OllamaReply::default();
    let mut lines = StreamLines::default();
    let mut stream = response.bytes_stream();
    'read: loop {
        let next_chunk = tokio::select! {
            chunk = stream.next() => chunk,
            _ = cancel.changed() => return Err(anyhow!("Cancelled")),
        };
        let Some(item) = next_chunk else {
            break;
        };
        let bytes = item.map_err(|e| anyhow!("Stream read error: {e}"))?;
        lines.push(&bytes);
        while let Some(raw) = lines.next_line() {
            let line = String::from_utf8_lossy(raw);
            if reply.feed(&line, &mut on_delta)? {
                break 'read;
            }
        }
    }
    // A last line the server did not end with a newline
    if !lines.tail().is_empty() {
        let tail = String::from_utf8_lossy(lines.tail());
        reply.feed(&tail, &mut on_delta)?;
    }
    Ok(reply.finish())
}

/// Each Ollama model's window: its own context length from `/api/show`, within
/// the cap from Settings, or the cap itself when the model does not say. This
/// is the very number each request asks for, so the context meter is true.
async fn ollama_windows(
    http: &reqwest::Client,
    config: &LocalServerConfig,
    models: &[String],
) -> std::collections::BTreeMap<String, u32> {
    let root = ollama_root(&config.base_url).to_string();
    let cap = config.context_tokens.max(OLLAMA_MIN_CONTEXT);
    let looks = models.iter().map(|model| {
        let mut req = http
            .post(format!("{root}/api/show"))
            .timeout(Duration::from_secs(6))
            .json(&json!({ "model": model }));
        if !config.api_key.trim().is_empty() {
            req = req.bearer_auth(config.api_key.trim());
        }
        async move {
            let own = match req.send().await {
                Ok(resp) if resp.status().is_success() => resp
                    .text()
                    .await
                    .ok()
                    .and_then(|text| parse_ollama_window(&text)),
                _ => None,
            };
            let window = own.map_or(cap, |own| own.min(cap)).max(OLLAMA_MIN_CONTEXT);
            (model.clone(), window)
        }
    });
    futures::future::join_all(looks).await.into_iter().collect()
}

/// The `<architecture>.context_length` in an `/api/show` answer's `model_info`.
fn parse_ollama_window(raw: &str) -> Option<u32> {
    let v = serde_json::from_str::<Value>(raw).ok()?;
    let info = v.get("model_info")?.as_object()?;
    info.iter()
        .filter(|(key, _)| key.ends_with(".context_length"))
        .find_map(|(_, value)| value.as_u64())
        .map(|tokens| tokens.min(u64::from(u32::MAX)) as u32)
}

// ---------- Anthropic Messages API ----------

#[allow(clippy::too_many_arguments)]
async fn stream_anthropic<F>(
    http: &reqwest::Client,
    route: &ResolvedRoute,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    temperature: f32,
    max_tokens: u32,
    reasoning: ReasoningEffort,
    cancel: &mut watch::Receiver<bool>,
    mut on_delta: F,
) -> Result<ModelResponse>
where
    F: FnMut(StreamDelta) + Send,
{
    let url = format!("{}/v1/messages", route.base_url);
    let body = build_anthropic_payload(route, messages, tools, temperature, max_tokens, reasoning);

    let req = http
        .post(&url)
        .header("x-api-key", &route.api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body);
    drop(body);

    let response = tokio::select! {
        res = req.send() => res.map_err(|e| friendly_http_error(route, e))?,
        _ = cancel.changed() => return Err(anyhow!("Cancelled")),
    };

    if !response.status().is_success() {
        let status = response.status();
        let err_body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Anthropic API returned {status}: {}",
            extract_api_error(&err_body)
        ));
    }

    let mut text = String::new();
    let mut thinking = String::new();
    let mut tool_calls: Vec<ToolCall> = Vec::new();
    let mut usage = UsageStats::default();
    let mut lines = StreamLines::default();
    let mut active_tool_idx: Option<usize> = None;

    let mut stream = response.bytes_stream();
    loop {
        let next_chunk = tokio::select! {
            chunk = stream.next() => chunk,
            _ = cancel.changed() => return Err(anyhow!("Cancelled")),
        };
        let Some(item) = next_chunk else {
            break;
        };
        let bytes = item.map_err(|e| anyhow!("Anthropic stream error: {e}"))?;
        lines.push(&bytes);
        while let Some(raw) = lines.next_line() {
            let line_cow = String::from_utf8_lossy(raw);
            let line = line_cow.trim();
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(data.trim()) else {
                continue;
            };
            match v.get("type").and_then(Value::as_str).unwrap_or("") {
                "message_start" => {
                    if let Some(u) = v.get("message").and_then(|m| m.get("usage")) {
                        let base = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                        let cache_read = u
                            .get("cache_read_input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let cache_write = u
                            .get("cache_creation_input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        usage.input_tokens = (base + cache_read + cache_write) as u32;
                        usage.cached_tokens = cache_read as u32;
                    }
                }
                "content_block_start" => {
                    if let Some(cb) = v.get("content_block") {
                        if cb.get("type").and_then(Value::as_str) == Some("tool_use") {
                            let id = cb
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("tool_call")
                                .to_string();
                            let name = cb
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            tool_calls.push(ToolCall {
                                id,
                                name,
                                arguments: String::new(),
                            });
                            active_tool_idx = Some(tool_calls.len() - 1);
                        } else {
                            active_tool_idx = None;
                        }
                    }
                }
                "content_block_delta" => {
                    if let Some(delta) = v.get("delta") {
                        match delta.get("type").and_then(Value::as_str).unwrap_or("") {
                            "text_delta" => {
                                if let Some(s) = delta.get("text").and_then(Value::as_str) {
                                    text.push_str(s);
                                    on_delta(StreamDelta::Text(s.to_string()));
                                }
                            }
                            "thinking_delta" => {
                                if let Some(s) = delta.get("thinking").and_then(Value::as_str) {
                                    thinking.push_str(s);
                                    on_delta(StreamDelta::Thinking(s.to_string()));
                                }
                            }
                            "input_json_delta" => {
                                if let (Some(idx), Some(partial)) = (
                                    active_tool_idx,
                                    delta.get("partial_json").and_then(Value::as_str),
                                ) {
                                    tool_calls[idx].arguments.push_str(partial);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "content_block_stop" => {
                    active_tool_idx = None;
                }
                "message_delta" => {
                    if let Some(u) = v.get("usage") {
                        if let Some(out) = u.get("output_tokens").and_then(Value::as_u64) {
                            usage.output_tokens = out as u32;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    Ok(ModelResponse {
        text,
        thinking,
        tool_calls,
        usage,
    })
}

// ---------- Google Gemini Streaming API ----------

#[allow(clippy::too_many_arguments)]
async fn stream_gemini<F>(
    http: &reqwest::Client,
    route: &ResolvedRoute,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    temperature: f32,
    max_tokens: u32,
    reasoning: ReasoningEffort,
    cancel: &mut watch::Receiver<bool>,
    mut on_delta: F,
) -> Result<ModelResponse>
where
    F: FnMut(StreamDelta) + Send,
{
    let url = format!(
        "{}/v1beta/models/{}:streamGenerateContent?alt=sse",
        route.base_url, route.model
    );

    let mut system_parts = Vec::new();
    let mut contents = Vec::new();

    for msg in messages {
        match msg {
            ChatMessage::System(s) => system_parts.push(s.as_str()),
            ChatMessage::User(s, media) => {
                let mut parts: Vec<Value> = media
                    .iter()
                    .map(|m| json!({ "inline_data": { "mime_type": m.mime, "data": m.data.as_ref() } }))
                    .collect();
                parts.push(json!({ "text": s }));
                contents.push(multipart_message("user", "parts", parts));
            }
            ChatMessage::Assistant { text, tool_calls, .. } => {
                let mut parts = Vec::new();
                if !text.is_empty() {
                    parts.push(json!({ "text": text }));
                }
                for tc in tool_calls {
                    let args: Value =
                        serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
                    parts.push(json!({
                        "functionCall": { "name": tc.name, "args": args }
                    }));
                }
                contents.push(multipart_message("model", "parts", parts));
            }
            ChatMessage::Tool { name, content, .. } => {
                contents.push(json!({
                    "role": "user",
                    "parts": [{
                        "functionResponse": {
                            "name": name,
                            "response": { "result": content }
                        }
                    }]
                }));
            }
        }
    }

    let mut body = json!({
        "contents": [],
        "generationConfig": {
            "temperature": temperature,
            "maxOutputTokens": max_tokens,
        }
    });
    body["contents"] = Value::Array(contents);
    if let Some(thinking) = gemini_thinking(&route.model, reasoning) {
        body["generationConfig"]["thinkingConfig"] = thinking;
    }
    if !system_parts.is_empty() {
        body["systemInstruction"] = json!({
            "parts": [{ "text": system_parts.join("\n\n") }]
        });
    }
    if !tools.is_empty() {
        let decls: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                })
            })
            .collect();
        body["tools"] = json!([{}]);
        body["tools"][0]["functionDeclarations"] = Value::Array(decls);
    }

    let req = http
        .post(&url)
        .header("x-goog-api-key", &route.api_key)
        .json(&body);
    drop(body);

    let response = tokio::select! {
        res = req.send() => res.map_err(|e| friendly_http_error(route, e))?,
        _ = cancel.changed() => return Err(anyhow!("Cancelled")),
    };

    if !response.status().is_success() {
        let status = response.status();
        let err_body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Gemini API returned {status}: {}",
            extract_api_error(&err_body)
        ));
    }

    let mut text = String::new();
    let mut thinking = String::new();
    let mut tool_calls = Vec::new();
    let mut usage = UsageStats::default();
    let mut lines = StreamLines::default();

    let mut stream = response.bytes_stream();
    loop {
        let next_chunk = tokio::select! {
            chunk = stream.next() => chunk,
            _ = cancel.changed() => return Err(anyhow!("Cancelled")),
        };
        let Some(item) = next_chunk else {
            break;
        };
        let bytes = item.map_err(|e| anyhow!("Gemini stream error: {e}"))?;
        lines.push(&bytes);
        while let Some(raw) = lines.next_line() {
            let line_cow = String::from_utf8_lossy(raw);
            let line = line_cow.trim();
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(data.trim()) else {
                continue;
            };
            if let Some(meta) = v.get("usageMetadata") {
                if let Some(inp) = meta.get("promptTokenCount").and_then(Value::as_u64) {
                    usage.input_tokens = inp as u32;
                }
                if let Some(out) = meta.get("candidatesTokenCount").and_then(Value::as_u64) {
                    usage.output_tokens = out as u32;
                }
                if let Some(cached) = meta.get("cachedContentTokenCount").and_then(Value::as_u64) {
                    usage.cached_tokens = cached as u32;
                }
            }
            if let Some(parts) = v
                .get("candidates")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("content"))
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
            {
                for part in parts {
                    let is_thought = part
                        .get("thought")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if let Some(s) = part.get("text").and_then(Value::as_str) {
                        if is_thought {
                            thinking.push_str(s);
                            on_delta(StreamDelta::Thinking(s.to_string()));
                        } else {
                            text.push_str(s);
                            on_delta(StreamDelta::Text(s.to_string()));
                        }
                    }
                    if let Some(fc) = part.get("functionCall") {
                        let name = fc
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let args = fc
                            .get("args")
                            .map(|a| a.to_string())
                            .unwrap_or_else(|| "{}".into());
                        if !name.is_empty() {
                            tool_calls.push(ToolCall {
                                id: format!("gemini_call_{}", tool_calls.len() + 1),
                                name,
                                arguments: args,
                            });
                        }
                    }
                }
            }
        }
    }

    Ok(ModelResponse {
        text,
        thinking,
        tool_calls,
        usage,
    })
}

// ---------- Connection Testing & Local Model Discovery ----------

pub async fn test_provider(
    http: &reqwest::Client,
    provider: &ProviderConfig,
) -> ConnectionCheck {
    if provider.kind.is_program() {
        return cli_agents::test(provider).await;
    }
    if provider.api_key.trim().is_empty() {
        return ConnectionCheck {
            ok: false,
            message: format!("Enter a {} API key first.", provider.name),
            models: Vec::new(),
            latency_ms: None,
            named_models: Vec::new(),
            windows: Default::default(),
        };
    }
    let base = provider.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return ConnectionCheck {
            ok: false,
            message: "Enter a base URL first.".into(),
            models: Vec::new(),
            latency_ms: None,
            named_models: Vec::new(),
            windows: Default::default(),
        };
    }

    if provider.kind == ProviderKind::OpenCodeGo {
        return test_opencode_go(http, provider.api_key.trim(), opencode_go_plan_base(base)).await;
    }

    let started = Instant::now();
    let req = match provider.kind {
        ProviderKind::Anthropic => http
            .get(format!("{base}/v1/models"))
            .header("x-api-key", provider.api_key.trim())
            .header("anthropic-version", "2023-06-01"),
        ProviderKind::Google => http
            .get(format!("{base}/v1beta/models"))
            .header("x-goog-api-key", provider.api_key.trim()),
        ProviderKind::OpenAi
        | ProviderKind::OpenAiCompatible
        | ProviderKind::OpenCodeGo
        | ProviderKind::ClaudeCode
        | ProviderKind::Codex => http
            .get(format!("{base}/models"))
            .bearer_auth(provider.api_key.trim()),
    };

    match req.timeout(Duration::from_secs(12)).send().await {
        Ok(resp) => {
            let latency_ms = Some(started.elapsed().as_millis() as u64);
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if status.is_success() {
                let models = parse_models_list(&text);
                let msg = if models.is_empty() {
                    "Connected".into()
                } else {
                    format!("Connected · {} models", models.len())
                };
                ConnectionCheck {
                    ok: true,
                    message: msg,
                    models,
                    latency_ms,
                    named_models: Vec::new(),
                    windows: parse_model_windows(&text, ""),
                }
            } else {
                ConnectionCheck {
                    ok: false,
                    message: format!("HTTP {status}: {}", extract_api_error(&text)),
                    models: Vec::new(),
                    latency_ms,
                    named_models: Vec::new(),
                    windows: Default::default(),
                }
            }
        }
        Err(err) => ConnectionCheck {
            ok: false,
            message: format!("Could not reach {base}: {err}"),
            models: Vec::new(),
            latency_ms: None,
            named_models: Vec::new(),
            windows: Default::default(),
        },
    }
}

/// Go's model list is public, so the key is checked against the usage endpoint first
/// (401 without a valid key, 403 for a key Go does not cover; https://opencode.ai/docs/go/).
async fn test_opencode_go(http: &reqwest::Client, api_key: &str, base: &str) -> ConnectionCheck {
    let failed = |message: String, latency_ms: Option<u64>| ConnectionCheck {
        ok: false,
        message,
        models: Vec::new(),
        latency_ms,
        named_models: Vec::new(),
        windows: Default::default(),
    };
    let started = Instant::now();
    // Run usage verification and model list fetch concurrently (halves startup probe latency)
    let usage_fut = http
        .get(format!("{base}/v1/usage"))
        .bearer_auth(api_key)
        .timeout(Duration::from_secs(12))
        .send();
    let models_fut = http
        .get(format!("{base}/v1/models"))
        .bearer_auth(api_key)
        .timeout(Duration::from_secs(12))
        .send();
    let (usage, listed) = tokio::join!(usage_fut, models_fut);
    let latency_ms = Some(started.elapsed().as_millis() as u64);
    match usage {
        Ok(resp) if resp.status().is_success() => {}
        Ok(resp) => {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return failed(
                format!("HTTP {status}: {}", extract_api_error(&text)),
                latency_ms,
            );
        }
        Err(err) => return failed(format!("Could not reach {base}: {err}"), None),
    }

    let (named_models, windows) = match listed {
        Ok(resp) if resp.status().is_success() => {
            let text = resp.text().await.unwrap_or_default();
            (
                parse_opencode_go_models(&text),
                parse_model_windows(&text, GO_MODEL_PREFIX),
            )
        }
        Ok(resp) => {
            return failed(
                format!(
                    "Key accepted, but the model list returned HTTP {}",
                    resp.status()
                ),
                latency_ms,
            )
        }
        Err(err) => return failed(format!("Could not list models: {err}"), latency_ms),
    };
    ConnectionCheck {
        ok: true,
        message: format!("Connected · {} models", named_models.len()),
        models: named_models.iter().map(|m| m.id.clone()).collect(),
        latency_ms,
        named_models,
        windows,
    }
}

pub async fn discover_local_models(
    http: &reqwest::Client,
    config: &LocalServerConfig,
) -> ConnectionCheck {
    let base = config.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return ConnectionCheck {
            ok: false,
            message: "Enter a local server address first.".into(),
            models: Vec::new(),
            latency_ms: None,
            named_models: Vec::new(),
            windows: Default::default(),
        };
    }

    let started = Instant::now();
    let urls = match config.protocol {
        LocalProtocol::Ollama => vec![
            format!("{}/api/tags", base.trim_end_matches("/v1")),
            format!("{}/v1/models", base.trim_end_matches("/v1")),
        ],
        LocalProtocol::OpenAiCompatible => vec![
            format!("{}/models", if base.ends_with("/v1") { base.to_string() } else { format!("{base}/v1") }),
            format!("{}/api/tags", base.trim_end_matches("/v1")),
        ],
    };

    let mut last_err = String::new();
    for url in urls {
        let mut req = http.get(&url).timeout(Duration::from_secs(6));
        if !config.api_key.trim().is_empty() {
            req = req.bearer_auth(config.api_key.trim());
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                let latency_ms = Some(started.elapsed().as_millis() as u64);
                let text = resp.text().await.unwrap_or_default();
                let models = parse_models_list(&text);
                let windows = if config.protocol == LocalProtocol::Ollama
                    && url.ends_with("/api/tags")
                {
                    ollama_windows(http, config, &models).await
                } else {
                    parse_model_windows(&text, "")
                };
                let msg = if models.is_empty() {
                    "Connected · no models loaded".into()
                } else {
                    format!("Connected · {} models", models.len())
                };
                return ConnectionCheck {
                    ok: true,
                    message: msg,
                    models,
                    latency_ms,
                    named_models: Vec::new(),
                    windows,
                };
            }
            Ok(resp) => {
                last_err = format!("HTTP {} at {url}", resp.status());
            }
            Err(err) => {
                last_err = format!("No answer at {base} ({err})");
            }
        }
    }

    ConnectionCheck {
        ok: false,
        message: if last_err.is_empty() {
            format!("No answer at {base}")
        } else {
            last_err
        },
        models: Vec::new(),
        latency_ms: None,
        named_models: Vec::new(),
        windows: Default::default(),
    }
}

/// Go's models are known in the picker by this prefix (the interface's
/// `OPENCODE_GO_PREFIX`), so the same model sold directly keeps its own window.
const GO_MODEL_PREFIX: &str = "opencode-go/";

/// Each listed model's context window, from whichever field its provider uses:
/// `limit.context` (OpenCode), `context_length` (OpenRouter and others),
/// `context_window`, `loaded_context_length` or `max_context_length` (LM
/// Studio), `inputTokenLimit` (Google) or `max_input_tokens`. Models that give
/// none are left out, and take the fallback from Settings.
fn parse_model_windows(raw: &str, prefix: &str) -> std::collections::BTreeMap<String, u32> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return out;
    };
    let items = v
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .chain(v.get("models").and_then(Value::as_array))
        .flatten();
    for item in items {
        let Some(id) = item
            .get("id")
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            .map(|id| id.strip_prefix("models/").unwrap_or(id).trim())
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let window = [
            "/limit/context",
            "/loaded_context_length",
            "/context_length",
            "/context_window",
            "/max_context_length",
            "/inputTokenLimit",
            "/max_input_tokens",
            "/top_provider/context_length",
        ]
        .iter()
        .find_map(|at| item.pointer(at).and_then(Value::as_u64))
        .filter(|tokens| *tokens > 0)
        .map(|tokens| tokens.min(u64::from(u32::MAX)) as u32);
        if let Some(tokens) = window {
            out.insert(format!("{prefix}{id}"), tokens);
        }
    }
    out
}

fn parse_models_list(raw: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // OpenAI / Anthropic: { data: [{ id: "..." }] }
    if let Some(arr) = v.get("data").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                out.push(id.to_string());
            }
        }
    }
    // Ollama / Google: { models: [{ name: "..." }] }
    if let Some(arr) = v.get("models").and_then(Value::as_array) {
        for item in arr {
            if let Some(name) = item
                .get("name")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
            {
                let clean = name.strip_prefix("models/").unwrap_or(name);
                out.push(clean.to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Parses `GET /inference/go/v1/models` (OpenAI list shape plus OpenCode metadata), keeping
/// chat models only: decision and embedding models can't hold a conversation, and free
/// (zero-cost) chat models answer 403 outside OpenCode's own apps
/// (https://opencode.ai/docs/console/api/inference).
fn parse_opencode_go_models(raw: &str) -> Vec<NamedModel> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(items) = v.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let price = |item: &Value, side: &str| {
        item.pointer(&format!("/cost/text/{side}/price"))
            .and_then(Value::as_f64)
    };
    items
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str).unwrap_or("chat") == "chat")
        .filter(|item| !(price(item, "input") == Some(0.0) && price(item, "output") == Some(0.0)))
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.trim();
            if id.is_empty() {
                return None;
            }
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .unwrap_or(id);
            Some(NamedModel {
                id: id.to_string(),
                name: name.to_string(),
            })
        })
        .collect()
}

fn extract_api_error(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if let Some(msg) = v
            .get("error")
            .and_then(|e| e.get("message").or(Some(e)))
            .and_then(Value::as_str)
        {
            return msg.to_string();
        }
        if let Some(msg) = v.get("message").and_then(Value::as_str) {
            return msg.to_string();
        }
    }
    let trimmed = body.trim();
    if trimmed.len() > 240 {
        // Cut on a character, or a long error in another script would panic here
        crate::tools::truncate_str(trimmed, 240)
    } else if trimmed.is_empty() {
        "Empty error response".into()
    } else {
        trimmed.to_string()
    }
}

fn friendly_http_error(route: &ResolvedRoute, err: reqwest::Error) -> anyhow::Error {
    if route.is_local {
        anyhow!(
            "Nothing answered at {} ({err}). Check that your local model server is running.",
            route.base_url
        )
    } else {
        anyhow!("Request to {} failed: {err}", route.base_url)
    }
}

/// The major version of a Gemini model, and the minor, from its id.
fn gemini_version(model: &str) -> Option<(u32, u32)> {
    let rest = model.to_ascii_lowercase();
    let rest = rest.rsplit('/').next()?.strip_prefix("gemini-")?.to_string();
    let mut numbers = rest.split(|c: char| !c.is_ascii_digit());
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    Some((major, minor))
}

/// How hard a Gemini model thinks. Gemini 3 and later take a level, and
/// Gemini 2.5 a budget of tokens; both show a summary of their thinking.
/// Gemini 3 Pro takes only low or high, so medium becomes high there.
fn gemini_thinking(model: &str, reasoning: ReasoningEffort) -> Option<Value> {
    let (major, minor) = gemini_version(model)?;
    if major >= 3 {
        let pro = model.to_ascii_lowercase().contains("-pro");
        let level = match reasoning {
            ReasoningEffort::Low => "low",
            ReasoningEffort::Medium if pro && major == 3 && minor == 0 => "high",
            ReasoningEffort::Medium => "medium",
            ReasoningEffort::High => "high",
            // Not every Gemini 3 model can stop thinking: leave it to the model
            ReasoningEffort::Off => return Some(json!({ "includeThoughts": true })),
        };
        return Some(json!({ "thinkingLevel": level, "includeThoughts": true }));
    }
    if (major, minor) == (2, 5) {
        let budget = match reasoning {
            ReasoningEffort::Low => 2_048,
            ReasoningEffort::Medium => 8_192,
            ReasoningEffort::High => 24_576,
            ReasoningEffort::Off => -1,
        };
        return Some(json!({ "thinkingBudget": budget, "includeThoughts": true }));
    }
    None
}

/// What Ollama's `think` is set to. Only gpt-oss takes levels; other models
/// are left to think as they do, since asking one that cannot is an error.
fn ollama_think(model: &str, reasoning: ReasoningEffort) -> Option<&'static str> {
    if !model.to_ascii_lowercase().contains("gpt-oss") {
        return None;
    }
    Some(match reasoning {
        ReasoningEffort::Off | ReasoningEffort::Low => "low",
        ReasoningEffort::Medium => "medium",
        ReasoningEffort::High => "high",
    })
}

/// OpenAI's reasoning models: the o-series, and GPT-5 onwards.
fn openai_reasons(model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    if ["o1", "o3", "o4"].iter().any(|series| model.starts_with(series)) {
        return true;
    }
    model
        .strip_prefix("gpt-")
        .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|major| major.parse::<u32>().ok())
        .is_some_and(|major| major >= 5)
}

/// The words of a message, with a note for each PDF the model cannot be sent.
fn with_unread<'a>(text: &'a str, media: &[Media], reads_pdf: bool) -> Cow<'a, str> {
    let mut out = Cow::Borrowed(text);
    if !reads_pdf {
        for m in media.iter().filter(|m| !m.is_image()) {
            out.to_mut().push_str(&format!(
                "\n\n[{} is a PDF this model cannot be sent; read it with your tools if you can.]",
                m.name
            ));
        }
    }
    out
}

/// Move the already-built array into the message. Passing a Vec<Value> to
/// json! would serialize the whole subtree again, including any attachments.
fn multipart_message(role: &str, field: &str, parts: Vec<Value>) -> Value {
    let mut message = json!({ "role": role });
    message[field] = Value::Array(parts);
    message
}

// Borrow prompt text, tool schemas and media while reqwest serializes the request.
// Fields intentionally follow serde_json::Value's original sorted key order:
// identical messages and schemas must keep their cache prefixes byte for byte.
mod chat_completions {
    use super::*;

    #[derive(Serialize)]
    struct Request<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        max_completion_tokens: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        max_tokens: Option<u32>,
        messages: Vec<Message<'a>>,
        model: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        prompt_cache_key: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reasoning_effort: Option<&'static str>,
        stream: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        stream_options: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        temperature: Option<Value>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tools: Vec<Tool<'a>>,
    }

    #[derive(Serialize)]
    #[serde(untagged)]
    enum Message<'a> {
        Text {
            content: &'a str,
            role: &'static str,
        },
        Multipart {
            content: Vec<Part<'a>>,
            role: &'static str,
        },
        Assistant {
            content: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            reasoning_content: Option<&'a str>,
            role: &'static str,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            tool_calls: Vec<Call<'a>>,
        },
        Result {
            content: &'a str,
            name: &'a str,
            role: &'static str,
            tool_call_id: &'a str,
        },
    }

    #[derive(Serialize)]
    struct Call<'a> {
        function: Arguments<'a>,
        id: &'a str,
        r#type: &'static str,
    }

    #[derive(Serialize)]
    struct Arguments<'a> {
        arguments: &'a str,
        name: &'a str,
    }

    #[derive(Serialize)]
    struct Tool<'a> {
        function: Schema<'a>,
        r#type: &'static str,
    }

    #[derive(Serialize)]
    struct Schema<'a> {
        description: &'a str,
        name: &'a str,
        parameters: &'a Value,
    }

    #[derive(Serialize)]
    #[serde(untagged)]
    enum Part<'a> {
        Text { text: Cow<'a, str>, r#type: &'static str },
        Image { image_url: ImageUrl<'a>, r#type: &'static str },
        File { file: File<'a>, r#type: &'static str },
    }

    #[derive(Serialize)]
    struct ImageUrl<'a> {
        url: Address<'a>,
    }

    #[derive(Serialize)]
    struct File<'a> {
        file_data: Address<'a>,
        filename: &'a str,
    }

    struct Address<'a>(&'a Media);

    impl Serialize for Address<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
            // serde_json writes the three fragments directly into the escaped JSON string.
            serializer.collect_str(&format_args!("data:{};base64,{}", self.0.mime, self.0.data))
        }
    }

    fn message(input: &ChatMessage, reads_pdf: bool) -> Message<'_> {
        match input {
            ChatMessage::System(s) => Message::Text { content: s, role: "system" },
            ChatMessage::User(s, media) if media.is_empty() => {
                Message::Text { content: s, role: "user" }
            }
            ChatMessage::User(s, media) => {
                let mut content = Vec::with_capacity(media.len() + 1);
                content.push(Part::Text { text: with_unread(s, media, reads_pdf), r#type: "text" });
                for m in media {
                    if m.is_image() {
                        content.push(Part::Image {
                            image_url: ImageUrl { url: Address(m) },
                            r#type: "image_url",
                        });
                    } else if reads_pdf {
                        content.push(Part::File {
                            file: File { file_data: Address(m), filename: &m.name },
                            r#type: "file",
                        });
                    }
                }
                Message::Multipart { content, role: "user" }
            }
            ChatMessage::Assistant { text, reasoning, tool_calls } => Message::Assistant {
                content: (!text.is_empty() || tool_calls.is_empty()).then_some(text),
                reasoning_content: reasoning.as_deref().filter(|r| !r.is_empty()),
                role: "assistant",
                tool_calls: tool_calls.iter().map(|tc| Call {
                    function: Arguments { arguments: &tc.arguments, name: &tc.name },
                    id: &tc.id,
                    r#type: "function",
                }).collect(),
            },
            ChatMessage::Tool { tool_call_id, name, content } => Message::Result {
                content,
                name,
                role: "tool",
                tool_call_id,
            },
        }
    }

    pub(super) fn build_openai_payload<'a>(
        route: &'a ResolvedRoute,
        messages: &'a [ChatMessage],
        tools: &'a [ToolDefinition],
        cache_key: Option<&'a str>,
        temperature: f32,
        max_tokens: u32,
        reasoning: ReasoningEffort,
    ) -> impl Serialize + 'a {
        let openai = route.kind == ProviderKind::OpenAi;
        let reasons = openai && openai_reasons(&route.model);
        Request {
            max_completion_tokens: reasons.then_some(max_tokens),
            max_tokens: (!reasons).then_some(max_tokens),
            messages: messages.iter().map(|m| message(m, openai)).collect(),
            model: &route.model,
            prompt_cache_key: cache_key.filter(|k| openai && !k.is_empty()),
            reasoning_effort: reasons.then_some(match reasoning {
                ReasoningEffort::Off | ReasoningEffort::Low => "low",
                ReasoningEffort::Medium => "medium",
                ReasoningEffort::High => "high",
            }),
            stream: true,
            stream_options: (!route.is_local).then(|| json!({ "include_usage": true })),
            // Go and reasoning models use their own defaults. Retain the same
            // serde_json number representation as the original f32 -> Value.
            temperature: (route.kind != ProviderKind::OpenCodeGo && !reasons)
                .then(|| json!(temperature)),
            tools: tools.iter().map(|t| Tool {
                function: Schema {
                    description: &t.description,
                    name: &t.name,
                    parameters: &t.parameters,
                },
                r#type: "function",
            }).collect(),
        }
    }
}

use chat_completions::build_openai_payload;

/// Builds an Anthropic Messages API request with up to 4 ephemeral `cache_control`
/// breakpoints following OpenCode & Anthropic prefix caching hierarchy:
/// 1. Last tool definition (Tools layer)
/// 2. Last system prompt block (System layer)
/// 3 & 4. Last two user / tool_result turns (Sliding conversation history layer)
fn build_anthropic_payload(
    route: &ResolvedRoute,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    temperature: f32,
    max_tokens: u32,
    reasoning: ReasoningEffort,
) -> Value {
    let mut system_blocks: Vec<Value> = Vec::new();
    let mut api_messages: Vec<Value> = Vec::new();

    for msg in messages {
        match msg {
            ChatMessage::System(s) if !s.trim().is_empty() => {
                system_blocks.push(json!({ "type": "text", "text": s }));
            }
            ChatMessage::System(_) => {}
            ChatMessage::User(s, media) => {
                // Images and documents first, as Anthropic advises, then the words
                let mut blocks: Vec<Value> = media
                    .iter()
                    .map(|m| {
                        json!({
                            "type": if m.is_image() { "image" } else { "document" },
                            "source": { "type": "base64", "media_type": m.mime, "data": m.data.as_ref() },
                        })
                    })
                    .collect();
                blocks.push(json!({ "type": "text", "text": s }));
                api_messages.push(multipart_message("user", "content", blocks));
            }
            ChatMessage::Assistant {
                text, tool_calls, ..
            } => {
                let mut blocks = Vec::new();
                if !text.is_empty() {
                    blocks.push(json!({ "type": "text", "text": text }));
                }
                for tc in tool_calls {
                    let input: Value =
                        serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": tc.id,
                        "name": tc.name,
                        "input": input,
                    }));
                }
                if blocks.is_empty() {
                    blocks.push(json!({ "type": "text", "text": "" }));
                }
                api_messages.push(multipart_message("assistant", "content", blocks));
            }
            ChatMessage::Tool {
                tool_call_id,
                content,
                ..
            } => {
                let block = json!({
                    "type": "tool_result",
                    "tool_use_id": tool_call_id,
                    "content": content,
                });
                if let Some(last) = api_messages.last_mut() {
                    if last.get("role").and_then(Value::as_str) == Some("user") {
                        if let Some(arr) = last.get_mut("content").and_then(Value::as_array_mut) {
                            arr.push(block);
                            continue;
                        }
                    }
                }
                api_messages.push(multipart_message("user", "content", vec![block]));
            }
        }
    }

    // Breakpoint 2: cache the static/semi-static system prompt prefix
    if let Some(last_sys) = system_blocks.last_mut() {
        last_sys["cache_control"] = json!({ "type": "ephemeral" });
    }

    // Breakpoints 3 & 4: sliding cache breakpoints on the last 2 user/tool-result messages
    let user_indices: Vec<usize> = api_messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.get("role").and_then(Value::as_str) == Some("user"))
        .map(|(i, _)| i)
        .collect();
    for &idx in user_indices.iter().rev().take(2) {
        if let Some(last_block) = api_messages[idx]
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .and_then(|arr| arr.last_mut())
        {
            last_block["cache_control"] = json!({ "type": "ephemeral" });
        }
    }

    let mut body = json!({
        "model": route.model,
        "max_tokens": max_tokens,
        "stream": true,
        "messages": [],
    });
    body["messages"] = Value::Array(api_messages);
    if !system_blocks.is_empty() {
        body["system"] = Value::Array(system_blocks);
    }
    if reasoning == ReasoningEffort::Off {
        body["temperature"] = json!(temperature);
    } else {
        let desired = match reasoning {
            ReasoningEffort::Low => 2_048,
            ReasoningEffort::Medium => 8_192,
            ReasoningEffort::High => 16_384,
            ReasoningEffort::Off => 0,
        };
        let budget = desired.min(max_tokens.saturating_sub(1_024));
        if budget >= 1_024 {
            body["thinking"] = json!({
                "type": "enabled",
                "budget_tokens": budget,
            });
        } else {
            body["temperature"] = json!(temperature);
        }
    }
    if !tools.is_empty() {
        let mut defs: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters,
                })
            })
            .collect();
        // Breakpoint 1: cache the entire sorted tool catalog
        if let Some(last_tool) = defs.last_mut() {
            last_tool["cache_control"] = json!({ "type": "ephemeral" });
        }
        body["tools"] = Value::Array(defs);
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_lines_preserve_records_and_tail_across_every_chunk_size() {
        let wire = "data: 你好\r\n\n: comment\ndata: [DONE]\nlast".as_bytes();
        for size in 1..=wire.len() {
            let mut lines = StreamLines::default();
            let mut records = Vec::new();
            for chunk in wire.chunks(size) {
                lines.push(chunk);
                while let Some(line) = lines.next_line() {
                    records.push(std::str::from_utf8(line).unwrap().to_owned());
                }
                assert!(lines.next_line().is_none());
            }
            assert_eq!(records, ["data: 你好\r", "", ": comment", "data: [DONE]"]);
            assert_eq!(lines.tail(), b"last");
        }
    }

    fn ollama_route() -> ResolvedRoute {
        local_route(&LocalServerConfig::default(), "qwen4:35b")
    }

    #[test]
    fn ollama_is_asked_for_its_window_on_its_own_api() {
        let route = ollama_route();
        assert_eq!(ollama_root(&route.base_url), "http://localhost:11434");
        let messages = vec![
            ChatMessage::System("Be brief.".into()),
            ChatMessage::user("Read it".into()),
            ChatMessage::Assistant {
                text: String::new(),
                reasoning: None,
                tool_calls: vec![ToolCall {
                    id: "call_1".into(),
                    name: "read_file".into(),
                    arguments: r#"{"path":"a.txt"}"#.into(),
                }],
            },
            ChatMessage::Tool {
                tool_call_id: "call_1".into(),
                name: "read_file".into(),
                content: "hello".into(),
            },
        ];
        let tools = vec![ToolDefinition {
            name: "read_file".into(),
            description: "Reads a file".into(),
            parameters: json!({ "type": "object" }),
        }];
        let body = build_ollama_payload(&route, &messages, &tools, 0.6, 4096, 32_768);
        assert_eq!(body["options"]["num_ctx"], 32_768);
        assert_eq!(body["options"]["num_predict"], 4096);
        assert_eq!(body["stream"], true);
        // Arguments go as an object, and a tool's answer names its tool
        assert_eq!(
            body["messages"][2]["tool_calls"][0]["function"]["arguments"]["path"],
            "a.txt"
        );
        assert_eq!(body["messages"][3]["tool_name"], "read_file");
        assert_eq!(body["tools"][0]["function"]["name"], "read_file");
    }

    #[test]
    fn ollama_windows_stay_within_the_cap() {
        let mut settings = AppSettings::default();
        settings.local_server.context_tokens = 32_768;
        // Not discovered yet: the cap
        assert_eq!(ollama_num_ctx(&settings, "qwen4:35b"), 32_768);
        // A smaller window of its own: that
        settings.model_windows.insert("small:1b".into(), 8_192);
        assert_eq!(ollama_num_ctx(&settings, "small:1b"), 8_192);
        // Never past the cap, even if a larger one was stored before it was lowered
        settings.model_windows.insert("big:70b".into(), 131_072);
        assert_eq!(ollama_num_ctx(&settings, "big:70b"), 32_768);

        let show = r#"{"model_info":{"general.architecture":"qwen3","qwen3.context_length":262144}}"#;
        assert_eq!(parse_ollama_window(show), Some(262_144));
        assert_eq!(parse_ollama_window(r#"{"model_info":{}}"#), None);
    }

    #[test]
    fn ollama_replies_stream_text_thinking_and_tools() {
        let mut reply = OllamaReply::default();
        let mut seen = Vec::new();
        let mut on_delta = |d: StreamDelta| seen.push(d);
        let lines = [
            r#"{"message":{"role":"assistant","content":"","thinking":"Hmm"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"Hi "},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"<think>aside</think>there"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"read_file","arguments":{"path":"a.txt"}}}]},"done":false}"#,
            r#"{"message":{"role":"assistant","content":""},"done":true,"prompt_eval_count":120,"eval_count":8}"#,
        ];
        let mut over = false;
        for line in lines {
            over = reply.feed(line, &mut on_delta).unwrap();
        }
        assert!(over);
        let resp = reply.finish();
        assert_eq!(resp.text, "Hi there");
        assert_eq!(resp.thinking, "Hmmaside");
        assert_eq!(resp.tool_calls.len(), 1);
        assert_eq!(resp.tool_calls[0].name, "read_file");
        assert_eq!(resp.tool_calls[0].arguments, r#"{"path":"a.txt"}"#);
        assert_eq!(resp.usage.input_tokens, 120);
        assert_eq!(resp.usage.output_tokens, 8);
        assert!(!seen.is_empty());

        let mut failed = OllamaReply::default();
        let err = failed
            .feed(r#"{"error":"model not found"}"#, &mut |_| {})
            .unwrap_err();
        assert!(err.to_string().contains("model not found"));
    }

    #[test]
    fn model_windows_come_from_each_providers_own_field() {
        // OpenCode Go: models.dev-style limits, known in the picker by a prefix
        let go = r#"{"data":[{"id":"deepseek-v4.1-flash","limit":{"context":1000000,"output":384000}},{"id":"no-limit"}]}"#;
        let windows = parse_model_windows(go, GO_MODEL_PREFIX);
        assert_eq!(windows.get("opencode-go/deepseek-v4.1-flash"), Some(&1_000_000));
        assert_eq!(windows.len(), 1, "a model with no window is left to the fallback");

        // OpenRouter-style lists and LM Studio, where what is loaded wins
        let open = r#"{"data":[{"id":"a","context_length":131072},{"id":"b","loaded_context_length":8192,"max_context_length":32768}]}"#;
        let windows = parse_model_windows(open, "");
        assert_eq!(windows.get("a"), Some(&131_072));
        assert_eq!(windows.get("b"), Some(&8_192));

        // Google names its models "models/…" and calls the window inputTokenLimit
        let google = r#"{"models":[{"name":"models/gemini-4-neon","inputTokenLimit":2000000}]}"#;
        assert_eq!(parse_model_windows(google, "").get("gemini-4-neon"), Some(&2_000_000));

        // OpenAI says nothing about windows
        assert!(parse_model_windows(r#"{"data":[{"id":"gpt-6-luna"}]}"#, "").is_empty());
    }

    #[test]
    fn a_models_window_falls_back_to_the_setting() {
        let mut settings = AppSettings {
            max_context_tokens: 128_000,
            ..AppSettings::default()
        };
        settings
            .model_windows
            .insert("opencode-go/deepseek-v4.1-flash".into(), 1_000_000);
        assert_eq!(settings.context_window("opencode-go/deepseek-v4.1-flash"), 1_000_000);
        assert_eq!(settings.context_window("gpt-6-luna"), 128_000);
    }

    #[test]
    fn splits_inline_think_tags_cleanly() {
        let mut in_think = false;
        let mut thinking = String::new();
        let mut text = String::new();
        let mut events = Vec::new();
        route_think_tags(
            "<think>check files</think>Done!",
            &mut in_think,
            &mut thinking,
            &mut text,
            &mut |d| events.push(d),
        );
        assert_eq!(thinking, "check files");
        assert_eq!(text, "Done!");
        assert!(!in_think);
    }

    #[test]
    fn parses_openai_and_ollama_model_lists() {
        let oai = r#"{"data":[{"id":"gpt-5"},{"id":"o3-mini"}]}"#;
        assert_eq!(parse_models_list(oai), vec!["gpt-5", "o3-mini"]);

        let ollama = r#"{"models":[{"name":"qwen4:35b"},{"name":"llama4:8b"}]}"#;
        assert_eq!(parse_models_list(ollama), vec!["llama4:8b", "qwen4:35b"]);
    }

    #[test]
    fn anthropic_payload_sets_four_cache_breakpoints() {
        let route = ResolvedRoute {
            kind: ProviderKind::Anthropic,
            base_url: "https://api.anthropic.com".into(),
            api_key: "test".into(),
            model: "claude-sonnet-5-5".into(),
            is_local: false,
        };
        let msgs = vec![
            ChatMessage::System("Static system".into()),
            ChatMessage::user("turn 1".into()),
            ChatMessage::Assistant {
                text: "reply 1".into(),
                reasoning: None,
                tool_calls: vec![],
            },
            ChatMessage::user("turn 2".into()),
        ];
        let tools = vec![ToolDefinition {
            name: "read_file".into(),
            description: "Read".into(),
            parameters: json!({"type": "object"}),
        }];
        let body = build_anthropic_payload(&route, &msgs, &tools, 0.6, 4096, ReasoningEffort::Off);
        assert!(body["tools"][0]["cache_control"].is_object());
        assert!(body["system"][0]["cache_control"].is_object());
        assert!(body["messages"][0]["content"][0]["cache_control"].is_object());
        assert!(body["messages"][2]["content"][0]["cache_control"].is_object());
    }

    // Tests inspect the actual serialized body, including field order and
    // the distinction between omitted fields, explicit null and empty text.
    fn openai_json(
        route: &ResolvedRoute,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        cache_key: Option<&str>,
        temperature: f32,
        max_tokens: u32,
        reasoning: ReasoningEffort,
    ) -> Value {
        let request = build_openai_payload(
            route, messages, tools, cache_key, temperature, max_tokens, reasoning,
        );
        let bytes = serde_json::to_vec(&request).unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(bytes, serde_json::to_vec(&body).unwrap());
        body
    }

    #[test]
    fn openai_payload_sets_cache_key_and_preserves_reasoning_content() {
        let route = ResolvedRoute {
            kind: ProviderKind::OpenAi,
            base_url: "https://api.openai.com/v1".into(),
            api_key: "test".into(),
            model: "gpt-5".into(),
            is_local: false,
        };
        let msgs = vec![
            ChatMessage::user("check".into()),
            ChatMessage::Assistant {
                text: String::new(),
                reasoning: Some("need to inspect main.rs".into()),
                tool_calls: vec![ToolCall {
                    id: "c1".into(),
                    name: "read_file".into(),
                    arguments: r#"{"path":"src/main.rs"}"#.into(),
                }],
            },
        ];
        let body = openai_json(
            &route,
            &msgs,
            &[],
            Some("nil-agent-s42"),
            0.6,
            4096,
            ReasoningEffort::Medium,
        );
        assert_eq!(body["prompt_cache_key"], "nil-agent-s42");
        assert_eq!(body["messages"][1].get("content"), Some(&Value::Null));
        assert_eq!(
            body["messages"][1]["tool_calls"][0],
            json!({"function":{"arguments":r#"{"path":"src/main.rs"}"#,"name":"read_file"},
                   "id":"c1","type":"function"})
        );
        assert_eq!(body["messages"][1]["reasoning_content"], "need to inspect main.rs");
    }

    #[test]
    fn parses_opencode_go_chat_models_only() {
        // Trimmed from GET https://opencode.ai/inference/go/v1/models (2026-12-07).
        let raw = r#"{"object":"list","data":[
            {"id":"kimi-k3","name":"Kimi K3","type":"chat",
             "cost":{"text":{"input":{"price":3},"output":{"price":15}}}},
            {"id":"claude-haiku-5-5","name":"Claude Haiku 5.5","type":"chat",
             "cost":{"text":{"input":{"price":0.1},"output":{"price":0.5}}}},
            {"id":"beam-contributor","name":"Beam Contributor","type":"chat",
             "cost":{"text":{"input":{"price":0},"output":{"price":0}}}},
            {"id":"jev-1.14","name":"Jev 1.14","type":"decision"},
            {"id":"text-embedding-3-small","name":"text-embedding-3-small","type":"embedding"}
        ]}"#;
        let models = parse_opencode_go_models(raw);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["kimi-k3", "claude-haiku-5-5"]);
        assert_eq!(models[0].name, "Kimi K3");
        assert!(parse_opencode_go_models("not json").is_empty());
    }

    #[test]
    fn opencode_go_routes_by_prefix_to_chat_completions_base() {
        let mut settings = AppSettings::default();
        let go = settings
            .providers
            .iter_mut()
            .find(|p| p.id == OPENCODE_GO_ID)
            .expect("Go is a default provider");
        go.api_key = "test".into();
        let route = resolve_route(&settings, "opencode-go/claude-haiku-5-5").expect("Go route");
        assert_eq!(route.kind, ProviderKind::OpenCodeGo);
        assert_eq!(route.model, "claude-haiku-5-5");
        assert_eq!(route.base_url, "https://opencode.ai/inference/go/openai/v1");
        assert!(!route.is_local);
        // The bare ID still means Anthropic's own API.
        let direct = resolve_route(&settings, "claude-haiku-5-5");
        assert!(direct.is_err(), "Anthropic has no key in this test");
    }

    #[test]
    fn opencode_go_payload_omits_temperature_and_openai_only_fields() {
        let route = ResolvedRoute {
            kind: ProviderKind::OpenCodeGo,
            base_url: "https://opencode.ai/inference/go/openai/v1".into(),
            api_key: "test".into(),
            model: "kimi-k3".into(),
            is_local: false,
        };
        let msgs = vec![ChatMessage::user("hi".into())];
        let body = openai_json(
            &route,
            &msgs,
            &[],
            Some("nil-agent-s7"),
            0.6,
            32_768,
            ReasoningEffort::High,
        );
        assert_eq!(body["model"], "kimi-k3");
        assert_eq!(body["max_tokens"], 32_768);
        assert_eq!(body["stream"], true);
        assert!(body.get("temperature").is_none());
        assert!(body.get("prompt_cache_key").is_none());
        assert!(body.get("reasoning_effort").is_none());
        assert_eq!(body["stream_options"]["include_usage"], true);
        assert_eq!(opencode_session_id(Some("nil-agent-s7")), "nil-agent-s7");
        assert!(opencode_session_id(None).starts_with("nil-agent-oneshot-"));
    }

    #[test]
    fn gemini_and_local_models_get_their_own_effort() {
        let three = gemini_thinking("gemini-3.8-flash", ReasoningEffort::Medium).unwrap();
        assert_eq!(three["thinkingLevel"], "medium");
        assert_eq!(three["includeThoughts"], true);
        let pro = gemini_thinking("gemini-3-pro-preview", ReasoningEffort::Medium).unwrap();
        assert_eq!(pro["thinkingLevel"], "high");
        let newer_pro = gemini_thinking("gemini-3.1-pro-preview", ReasoningEffort::Medium).unwrap();
        assert_eq!(newer_pro["thinkingLevel"], "medium");
        let four = gemini_thinking("models/gemini-4-neon", ReasoningEffort::Low).unwrap();
        assert_eq!(four["thinkingLevel"], "low");
        assert!(four.get("thinkingBudget").is_none());
        let old = gemini_thinking("gemini-2.5-flash", ReasoningEffort::High).unwrap();
        assert_eq!(old["thinkingBudget"], 24_576);
        assert!(gemini_thinking("gemini-2.0-flash", ReasoningEffort::High).is_none());
        assert!(gemini_thinking("gemma-3-27b", ReasoningEffort::High).is_none());

        assert_eq!(ollama_think("gpt-oss:20b", ReasoningEffort::High), Some("high"));
        assert_eq!(ollama_think("qwen3:8b", ReasoningEffort::High), None);
    }

    #[test]
    fn openai_reasoning_models_get_effort_and_their_own_limits() {
        assert!(openai_reasons("gpt-6.2-astra"));
        assert!(openai_reasons("gpt-5-mini"));
        assert!(openai_reasons("o4-mini"));
        assert!(!openai_reasons("gpt-4.1"));
        assert!(!openai_reasons("gpt-oss-120b"));

        let route = ResolvedRoute {
            kind: ProviderKind::OpenAi,
            base_url: "https://api.openai.com/v1".into(),
            api_key: "test".into(),
            model: "gpt-6.2-astra".into(),
            is_local: false,
        };
        let msgs = vec![ChatMessage::user("hi".into())];
        let body = openai_json(&route, &msgs, &[], None, 0.6, 32_768, ReasoningEffort::High);
        assert_eq!(body["reasoning_effort"], "high");
        assert_eq!(body["max_completion_tokens"], 32_768);
        assert!(body.get("max_tokens").is_none());
        assert!(body.get("temperature").is_none());
        let off = openai_json(&route, &msgs, &[], None, 0.6, 32_768, ReasoningEffort::Off);
        assert_eq!(off["reasoning_effort"], "low");

        let older = ResolvedRoute { model: "gpt-4.1".into(), ..route };
        let body = openai_json(&older, &msgs, &[], None, 0.6, 32_768, ReasoningEffort::High);
        assert!(body.get("reasoning_effort").is_none());
        assert_eq!(body["max_tokens"], 32_768);
        assert!(body.get("temperature").is_some());
    }

    #[test]
    fn images_and_pdfs_go_to_each_provider_in_its_own_shape() {
        let image = Media {
            name: "shot.png".into(),
            mime: "image/png".into(),
            data: "iVBOR".into(),
        };
        let pdf = Media {
            name: "spec.pdf".into(),
            mime: "application/pdf".into(),
            data: "JVBER".into(),
        };
        let msgs = vec![ChatMessage::User("What is this?".into(), vec![image, pdf])];
        let route = |kind, model: &str, is_local| ResolvedRoute {
            kind,
            base_url: "http://x".into(),
            api_key: "k".into(),
            model: model.into(),
            is_local,
        };

        let openai = openai_json(
            &route(ProviderKind::OpenAi, "gpt-6.2-astra", false),
            &msgs, &[], None, 0.6, 4_096, ReasoningEffort::Medium,
        );
        let parts = &openai["messages"][0]["content"];
        assert_eq!(parts[0]["text"], "What is this?");
        assert_eq!(parts[1]["image_url"]["url"], "data:image/png;base64,iVBOR");
        assert_eq!(parts[2]["file"]["file_data"], "data:application/pdf;base64,JVBER");

        // Other OpenAI-style servers get the image, and are told of the PDF
        let other = openai_json(
            &route(ProviderKind::OpenAiCompatible, "vision-7b", true),
            &msgs, &[], None, 0.6, 4_096, ReasoningEffort::Medium,
        );
        let parts = other["messages"][0]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts[0]["text"].as_str().unwrap().contains("spec.pdf is a PDF"));

        let claude = build_anthropic_payload(
            &route(ProviderKind::Anthropic, "claude-opus-5-5", false),
            &msgs, &[], 0.6, 4_096, ReasoningEffort::Off,
        );
        let blocks = &claude["messages"][0]["content"];
        assert_eq!(blocks[0]["type"], "image");
        assert_eq!(blocks[0]["source"]["media_type"], "image/png");
        assert_eq!(blocks[1]["type"], "document");
        assert_eq!(blocks[2]["text"], "What is this?");

        let ollama = build_ollama_payload(
            &route(ProviderKind::OpenAiCompatible, "qwen4-35b", true),
            &msgs, &[], 0.6, 4_096, 8_192,
        );
        assert_eq!(ollama["messages"][0]["images"][0], "iVBOR");

        assert!(estimate_messages_tokens(&msgs) > 1_600);
    }

    #[test]
    fn saved_settings_gain_new_default_providers_before_custom() {
        let mut settings = AppSettings::default();
        settings.providers.retain(|p| p.id != OPENCODE_GO_ID);
        settings.add_missing_providers();
        let ids: Vec<&str> = settings.providers.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["anthropic", "openai", "google", CLAUDE_CODE_ID, CODEX_ID, OPENCODE_GO_ID, "custom"]
        );
        settings.add_missing_providers();
        assert_eq!(settings.providers.len(), 7);
    }

    #[test]
    fn gpt_oss_routes_to_local_server_not_openai() {
        let settings = AppSettings::default();
        let route = resolve_route(&settings, "gpt-oss-120b").expect("local route");
        assert!(route.is_local);
        assert!(route.base_url.contains("localhost:11434"));
    }
}
