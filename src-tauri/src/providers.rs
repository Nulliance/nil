//! Multi-provider streaming LLM client: Anthropic Messages API, OpenAI /
//! OpenAI-compatible / Ollama / LM Studio Chat Completions, and Google Gemini.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::protocol::{
    AppSettings, ConnectionCheck, LocalProtocol, LocalServerConfig, ProviderConfig, ProviderKind,
    ReasoningEffort, UsageStats,
};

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

#[derive(Clone, Debug)]
pub enum ChatMessage {
    System(String),
    User(String),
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
    Ok(ResolvedRoute {
        kind: provider.kind,
        base_url: provider.base_url.trim_end_matches('/').to_string(),
        api_key: provider.api_key.trim().to_string(),
        model: model.to_string(),
        is_local: false,
    })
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
    cancel: &mut watch::Receiver<bool>,
    on_delta: F,
) -> Result<ModelResponse>
where
    F: FnMut(StreamDelta) + Send,
{
    let route = resolve_route(settings, model_id)?;
    let started = Instant::now();
    let temperature = settings.response_style.temperature();
    let max_tokens = match route.kind {
        ProviderKind::Google => settings.max_output_tokens.clamp(512, 1_048_576),
        ProviderKind::Anthropic | ProviderKind::OpenAi | ProviderKind::OpenAiCompatible => {
            settings.max_output_tokens.clamp(512, 128_000)
        }
    };

    // Deterministic tool order keeps prefix hashes byte-identical across turns
    let mut sorted_tools: Vec<ToolDefinition> = tools.to_vec();
    sorted_tools.sort_by(|a, b| a.name.cmp(&b.name));

    let mut resp = match route.kind {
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
                cancel,
                on_delta,
            )
            .await?
        }
        ProviderKind::OpenAi | ProviderKind::OpenAiCompatible => {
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
            ChatMessage::System(s) | ChatMessage::User(s) => estimate_tokens(s),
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

    let mut text = String::new();
    let mut thinking = String::new();
    let mut tool_calls: Vec<ToolCall> = Vec::new();
    let mut usage = UsageStats::default();
    let mut buf = String::new();
    let mut in_think_tag = false;

    let mut stream = response.bytes_stream();
    loop {
        let next_chunk = tokio::select! {
            chunk = stream.next() => chunk,
            _ = cancel.changed() => return Err(anyhow!("Cancelled")),
        };
        let Some(item) = next_chunk else {
            break;
        };
        let bytes = item.map_err(|e| anyhow!("Stream read error: {e}"))?;
        buf.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(pos) = buf.find('\n') {
            let line = buf[..pos].trim().to_string();
            buf.drain(..=pos);
            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                break;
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
    let mut buf = String::new();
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
        buf.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(pos) = buf.find('\n') {
            let line = buf[..pos].trim().to_string();
            buf.drain(..=pos);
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
            ChatMessage::User(s) => contents.push(json!({
                "role": "user",
                "parts": [{ "text": s }],
            })),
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
                contents.push(json!({ "role": "model", "parts": parts }));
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
        "contents": contents,
        "generationConfig": {
            "temperature": temperature,
            "maxOutputTokens": max_tokens,
        }
    });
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
        body["tools"] = json!([{ "functionDeclarations": decls }]);
    }

    let req = http
        .post(&url)
        .header("x-goog-api-key", &route.api_key)
        .json(&body);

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
    let mut buf = String::new();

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
        buf.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(pos) = buf.find('\n') {
            let line = buf[..pos].trim().to_string();
            buf.drain(..=pos);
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
    if provider.api_key.trim().is_empty() {
        return ConnectionCheck {
            ok: false,
            message: format!("Enter a {} API key first.", provider.name),
            models: Vec::new(),
            latency_ms: None,
        };
    }
    let base = provider.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return ConnectionCheck {
            ok: false,
            message: "Enter a base URL first.".into(),
            models: Vec::new(),
            latency_ms: None,
        };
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
        ProviderKind::OpenAi | ProviderKind::OpenAiCompatible => http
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
                }
            } else {
                ConnectionCheck {
                    ok: false,
                    message: format!("HTTP {status}: {}", extract_api_error(&text)),
                    models: Vec::new(),
                    latency_ms,
                }
            }
        }
        Err(err) => ConnectionCheck {
            ok: false,
            message: format!("Could not reach {base}: {err}"),
            models: Vec::new(),
            latency_ms: None,
        },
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
    }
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
        format!("{}…", &trimmed[..240])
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

/// Builds an OpenAI / OpenAI-compatible / DeepSeek chat completions request with:
/// - `prompt_cache_key` for session-level KV cache routing on OpenAI
/// - `reasoning_content` preserved on active tool-loop assistant turns (DeepSeek Harness pattern)
/// - Deterministic sorted tool schemas
fn build_openai_payload(
    route: &ResolvedRoute,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    cache_key: Option<&str>,
    temperature: f32,
    max_tokens: u32,
    reasoning: ReasoningEffort,
) -> Value {
    let api_messages: Vec<Value> = messages
        .iter()
        .map(|m| match m {
            ChatMessage::System(s) => json!({ "role": "system", "content": s }),
            ChatMessage::User(s) => json!({ "role": "user", "content": s }),
            ChatMessage::Assistant {
                text,
                reasoning,
                tool_calls,
            } => {
                let mut obj = json!({
                    "role": "assistant",
                    "content": if text.is_empty() && !tool_calls.is_empty() {
                        Value::Null
                    } else {
                        Value::String(text.clone())
                    },
                });
                if let Some(reason) = reasoning.as_deref().filter(|r| !r.is_empty()) {
                    obj["reasoning_content"] = Value::String(reason.to_string());
                }
                if !tool_calls.is_empty() {
                    let calls: Vec<Value> = tool_calls
                        .iter()
                        .map(|tc| {
                            json!({
                                "id": tc.id,
                                "type": "function",
                                "function": {
                                    "name": tc.name,
                                    "arguments": tc.arguments,
                                }
                            })
                        })
                        .collect();
                    obj["tool_calls"] = Value::Array(calls);
                }
                obj
            }
            ChatMessage::Tool {
                tool_call_id,
                name,
                content,
            } => json!({
                "role": "tool",
                "tool_call_id": tool_call_id,
                "name": name,
                "content": content,
            }),
        })
        .collect();

    let mut body = json!({
        "model": route.model,
        "messages": api_messages,
        "stream": true,
        "max_tokens": max_tokens,
        "temperature": temperature,
    });
    if !route.is_local {
        body["stream_options"] = json!({ "include_usage": true });
    }
    if route.kind == ProviderKind::OpenAi {
        if let Some(key) = cache_key.filter(|k| !k.is_empty()) {
            body["prompt_cache_key"] = json!(key);
        }
        if (route.model.starts_with("o1")
            || route.model.starts_with("o3")
            || route.model.starts_with("o4")
            || route.model.starts_with("gpt-5"))
            && reasoning != ReasoningEffort::Off
        {
            let effort = match reasoning {
                ReasoningEffort::Low => "low",
                ReasoningEffort::Medium => "medium",
                ReasoningEffort::High => "high",
                ReasoningEffort::Off => "low",
            };
            body["reasoning_effort"] = json!(effort);
        }
    }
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
            ChatMessage::User(s) => api_messages.push(json!({
                "role": "user",
                "content": [{ "type": "text", "text": s }],
            })),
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
                api_messages.push(json!({ "role": "assistant", "content": blocks }));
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
                api_messages.push(json!({ "role": "user", "content": [block] }));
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
        "messages": api_messages,
    });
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
            ChatMessage::User("turn 1".into()),
            ChatMessage::Assistant {
                text: "reply 1".into(),
                reasoning: None,
                tool_calls: vec![],
            },
            ChatMessage::User("turn 2".into()),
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
            ChatMessage::User("check".into()),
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
        let body = build_openai_payload(
            &route,
            &msgs,
            &[],
            Some("null-agent-s42"),
            0.6,
            4096,
            ReasoningEffort::Medium,
        );
        assert_eq!(body["prompt_cache_key"], "null-agent-s42");
        assert_eq!(body["messages"][1]["reasoning_content"], "need to inspect main.rs");
    }

    #[test]
    fn gpt_oss_routes_to_local_server_not_openai() {
        let settings = AppSettings::default();
        let route = resolve_route(&settings, "gpt-oss-120b").expect("local route");
        assert!(route.is_local);
        assert!(route.base_url.contains("localhost:11434"));
    }
}
