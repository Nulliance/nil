//! Borrow prompt text, tool schemas and media while reqwest serializes requests.
//! Field order follows the old sorted JSON maps so prefixes stay byte-identical.
//! Keep provider-specific shapes separate: models don't agree on media, tools,
//! empty messages, cached content, or how reasoning effort changes a request.

use super::{gemini_thinking, openai_reasons, ChatMessage, Media, ResolvedRoute, ToolDefinition};
use crate::protocol::{ProviderKind, ReasoningEffort};
use serde::Serialize;
use serde_json::{json, Value};
use std::borrow::Cow;

impl<'a> From<&'a ToolDefinition> for Schema<'a> {
    fn from(t: &'a ToolDefinition) -> Self {
        Self {
            description: &t.description,
            name: &t.name,
            parameters: &t.parameters,
        }
    }
}

fn functions(tools: &[ToolDefinition]) -> Vec<Tool<'_>> {
    tools
        .iter()
        .map(|tool| Tool {
            function: Schema::from(tool),
            r#type: "function",
        })
        .collect()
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

// OpenAI, OpenCode Go and compatible endpoints

#[derive(Serialize)]
struct OpenAiRequest<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    max_completion_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    messages: Vec<OpenAiMessage<'a>>,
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
enum OpenAiMessage<'a> {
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
    Text {
        text: Cow<'a, str>,
        r#type: &'static str,
    },
    Image {
        image_url: ImageUrl<'a>,
        r#type: &'static str,
    },
    File {
        file: File<'a>,
        r#type: &'static str,
    },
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
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        // serde_json writes the three fragments directly into the escaped JSON string.
        serializer.collect_str(&format_args!("data:{};base64,{}", self.0.mime, self.0.data))
    }
}

fn message(input: &ChatMessage, reads_pdf: bool) -> OpenAiMessage<'_> {
    match input {
        ChatMessage::System(s) => OpenAiMessage::Text {
            content: s,
            role: "system",
        },
        ChatMessage::User(s, media) if media.is_empty() => OpenAiMessage::Text {
            content: s,
            role: "user",
        },
        ChatMessage::User(s, media) => {
            let mut content = Vec::with_capacity(media.len() + 1);
            content.push(Part::Text {
                text: with_unread(s, media, reads_pdf),
                r#type: "text",
            });
            for m in media {
                if m.is_image() {
                    content.push(Part::Image {
                        image_url: ImageUrl { url: Address(m) },
                        r#type: "image_url",
                    });
                } else if reads_pdf {
                    content.push(Part::File {
                        file: File {
                            file_data: Address(m),
                            filename: &m.name,
                        },
                        r#type: "file",
                    });
                }
            }
            OpenAiMessage::Multipart {
                content,
                role: "user",
            }
        }
        ChatMessage::Assistant {
            text,
            reasoning,
            tool_calls,
        } => OpenAiMessage::Assistant {
            content: (!text.is_empty() || tool_calls.is_empty()).then_some(text),
            reasoning_content: reasoning.as_deref().filter(|r| !r.is_empty()),
            role: "assistant",
            tool_calls: tool_calls
                .iter()
                .map(|tc| Call {
                    function: Arguments {
                        arguments: &tc.arguments,
                        name: &tc.name,
                    },
                    id: &tc.id,
                    r#type: "function",
                })
                .collect(),
        },
        ChatMessage::Tool {
            tool_call_id,
            name,
            content,
        } => OpenAiMessage::Result {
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
    OpenAiRequest {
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
        tools: functions(tools),
    }
}

// Native Ollama

#[derive(Serialize)]
pub(super) struct OllamaRequest<'a> {
    messages: Vec<OllamaMessage<'a>>,
    model: &'a str,
    options: Value,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) think: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<Tool<'a>>,
}

#[derive(Serialize)]
struct OllamaMessage<'a> {
    content: Cow<'a, str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    images: Vec<&'a str>,
    role: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tool_calls: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_name: Option<&'a str>,
}

impl<'a> OllamaMessage<'a> {
    fn new(role: &'static str, content: impl Into<Cow<'a, str>>) -> Self {
        Self {
            content: content.into(),
            role,
            images: Vec::new(),
            thinking: None,
            tool_calls: Vec::new(),
            tool_name: None,
        }
    }
}

pub(super) fn build_ollama_payload<'a>(
    route: &'a ResolvedRoute,
    messages: &'a [ChatMessage],
    tools: &'a [ToolDefinition],
    temperature: f32,
    max_tokens: u32,
    num_ctx: u32,
) -> OllamaRequest<'a> {
    let messages = messages
        .iter()
        .map(|m| match m {
            ChatMessage::System(s) => OllamaMessage::new("system", s.as_str()),
            ChatMessage::User(s, media) => {
                let mut msg = OllamaMessage::new("user", with_unread(s, media, false));
                msg.images = media
                    .iter()
                    .filter(|m| m.is_image())
                    .map(|m| m.data.as_str())
                    .collect();
                msg
            }
            ChatMessage::Assistant {
                text,
                reasoning,
                tool_calls,
            } => {
                let mut msg = OllamaMessage::new("assistant", text.as_str());
                msg.thinking = reasoning.as_deref().filter(|r| !r.is_empty());
                msg.tool_calls = tool_calls
                    .iter()
                    .map(|tc| {
                        let mut call = json!({"function":{"name":tc.name}});
                        // Ollama requires the arguments to be an object.
                        call["function"]["arguments"] =
                            serde_json::from_str::<Value>(&tc.arguments)
                                .ok()
                                .filter(Value::is_object)
                                .unwrap_or_else(|| json!({}));
                        call
                    })
                    .collect();
                msg
            }
            ChatMessage::Tool { name, content, .. } => {
                let mut msg = OllamaMessage::new("tool", content.as_str());
                msg.tool_name = Some(name);
                msg
            }
        })
        .collect();
    OllamaRequest {
        messages,
        model: &route.model,
        options: json!({"num_ctx":num_ctx,"num_predict":max_tokens,"temperature":temperature}),
        stream: true,
        think: None,
        tools: functions(tools),
    }
}

// Google Gemini

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiRequest<'a> {
    contents: Vec<GeminiMessage<'a>>,
    generation_config: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    system_instruction: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<Declarations<'a>>,
}

#[derive(Serialize)]
struct Declarations<'a> {
    #[serde(rename = "functionDeclarations")]
    functions: Vec<Schema<'a>>,
}

#[derive(Serialize)]
struct GeminiMessage<'a> {
    parts: Vec<GeminiPart<'a>>,
    role: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum GeminiPart<'a> {
    Text(&'a str),
    #[serde(rename = "inline_data")]
    Media {
        data: &'a str,
        mime_type: &'a str,
    },
    FunctionCall {
        args: Value,
        name: &'a str,
    },
    FunctionResponse {
        name: &'a str,
        response: GeminiResult<'a>,
    },
}

#[derive(Serialize)]
struct GeminiResult<'a> {
    result: &'a str,
}

pub(super) fn build_gemini_payload<'a>(
    route: &ResolvedRoute,
    messages: &'a [ChatMessage],
    tools: &'a [ToolDefinition],
    temperature: f32,
    max_tokens: u32,
    reasoning: ReasoningEffort,
) -> impl Serialize + 'a {
    let mut system = Vec::new();
    let mut contents = Vec::with_capacity(messages.len());
    for msg in messages {
        match msg {
            ChatMessage::System(s) => system.push(s.as_str()),
            ChatMessage::User(s, media) => {
                let mut parts = Vec::with_capacity(media.len() + 1);
                parts.extend(media.iter().map(|m| GeminiPart::Media {
                    data: &m.data,
                    mime_type: &m.mime,
                }));
                parts.push(GeminiPart::Text(s));
                contents.push(GeminiMessage {
                    parts,
                    role: "user",
                });
            }
            ChatMessage::Assistant {
                text, tool_calls, ..
            } => {
                let mut parts =
                    Vec::with_capacity(tool_calls.len() + usize::from(!text.is_empty()));
                if !text.is_empty() {
                    parts.push(GeminiPart::Text(text));
                }
                parts.extend(tool_calls.iter().map(|tc| GeminiPart::FunctionCall {
                    args: serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({})),
                    name: &tc.name,
                }));
                contents.push(GeminiMessage {
                    parts,
                    role: "model",
                });
            }
            ChatMessage::Tool { name, content, .. } => {
                contents.push(GeminiMessage {
                    parts: vec![GeminiPart::FunctionResponse {
                        name,
                        response: GeminiResult { result: content },
                    }],
                    role: "user",
                });
            }
        }
    }
    let mut generation_config = json!({"temperature":temperature,"maxOutputTokens":max_tokens});
    if let Some(thinking) = gemini_thinking(&route.model, reasoning) {
        generation_config["thinkingConfig"] = thinking;
    }
    GeminiRequest {
        contents,
        generation_config,
        system_instruction: (!system.is_empty())
            .then(|| json!({"parts":[{"text":system.join("\n\n")}]})),
        tools: if tools.is_empty() {
            Vec::new()
        } else {
            vec![Declarations {
                functions: tools.iter().map(Schema::from).collect(),
            }]
        },
    }
}

// Anthropic Messages

#[derive(Serialize)]
struct AnthropicRequest<'a> {
    max_tokens: u32,
    messages: Vec<AnthropicMessage<'a>>,
    model: &'a str,
    stream: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    system: Vec<Block<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<AnthropicTool<'a>>,
}

#[derive(Serialize)]
struct AnthropicMessage<'a> {
    content: Vec<Block<'a>>,
    role: &'static str,
}

#[derive(Serialize)]
struct CacheControl {
    r#type: &'static str,
}

const EPHEMERAL: Option<CacheControl> = Some(CacheControl {
    r#type: "ephemeral",
});

#[derive(Serialize)]
struct AnthropicTool<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<CacheControl>,
    description: &'a str,
    input_schema: &'a Value,
    name: &'a str,
}

#[derive(Serialize)]
struct Block<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_control: Option<CacheControl>,
    #[serde(flatten)]
    data: BlockData<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum BlockData<'a> {
    Text {
        text: &'a str,
        r#type: &'static str,
    },
    Media {
        source: Source<'a>,
        r#type: &'static str,
    },
    Call {
        id: &'a str,
        input: Value,
        name: &'a str,
        r#type: &'static str,
    },
    Result {
        content: &'a str,
        tool_use_id: &'a str,
        r#type: &'static str,
    },
}

#[derive(Serialize)]
struct Source<'a> {
    data: &'a str,
    media_type: &'a str,
    r#type: &'static str,
}

impl<'a> Block<'a> {
    fn new(data: BlockData<'a>) -> Self {
        Self {
            data,
            cache_control: None,
        }
    }
    fn text(text: &'a str) -> Self {
        Self::new(BlockData::Text {
            text,
            r#type: "text",
        })
    }
}

/// Preserve the four cache breakpoints: final tool, final system block,
/// then the last block of each of the two most recent user/tool-result rows.
pub(super) fn build_anthropic_payload<'a>(
    route: &'a ResolvedRoute,
    messages: &'a [ChatMessage],
    tools: &'a [ToolDefinition],
    temperature: f32,
    max_tokens: u32,
    reasoning: ReasoningEffort,
) -> impl Serialize + 'a {
    let mut system = Vec::new();
    let mut rows: Vec<AnthropicMessage<'a>> = Vec::with_capacity(messages.len());
    for msg in messages {
        match msg {
            ChatMessage::System(s) => {
                if !s.trim().is_empty() {
                    system.push(Block::text(s));
                }
            }
            ChatMessage::User(s, media) => {
                let mut content = Vec::with_capacity(media.len() + 1);
                content.extend(media.iter().map(|m| {
                    Block::new(BlockData::Media {
                        source: Source {
                            data: &m.data,
                            media_type: &m.mime,
                            r#type: "base64",
                        },
                        r#type: if m.is_image() { "image" } else { "document" },
                    })
                }));
                content.push(Block::text(s));
                rows.push(AnthropicMessage {
                    content,
                    role: "user",
                });
            }
            ChatMessage::Assistant {
                text, tool_calls, ..
            } => {
                let mut content = Vec::with_capacity(tool_calls.len() + 1);
                if !text.is_empty() || tool_calls.is_empty() {
                    content.push(Block::text(text));
                }
                content.extend(tool_calls.iter().map(|tc| {
                    Block::new(BlockData::Call {
                        id: &tc.id,
                        input: serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({})),
                        name: &tc.name,
                        r#type: "tool_use",
                    })
                }));
                rows.push(AnthropicMessage {
                    content,
                    role: "assistant",
                });
            }
            ChatMessage::Tool {
                tool_call_id,
                content,
                ..
            } => {
                let result = Block::new(BlockData::Result {
                    content,
                    tool_use_id: tool_call_id,
                    r#type: "tool_result",
                });
                if let Some(last) = rows.last_mut().filter(|row| row.role == "user") {
                    last.content.push(result);
                } else {
                    rows.push(AnthropicMessage {
                        content: vec![result],
                        role: "user",
                    });
                }
            }
        }
    }
    if let Some(last) = system.last_mut() {
        last.cache_control = EPHEMERAL;
    }
    for row in rows
        .iter_mut()
        .rev()
        .filter(|row| row.role == "user")
        .take(2)
    {
        if let Some(last) = row.content.last_mut() {
            last.cache_control = EPHEMERAL;
        }
    }
    let mut schemas: Vec<_> = tools
        .iter()
        .map(|t| AnthropicTool {
            cache_control: None,
            description: &t.description,
            input_schema: &t.parameters,
            name: &t.name,
        })
        .collect();
    if let Some(last) = schemas.last_mut() {
        last.cache_control = EPHEMERAL;
    }
    let desired = match reasoning {
        ReasoningEffort::Low => 2048,
        ReasoningEffort::Medium => 8192,
        ReasoningEffort::High => 16384,
        ReasoningEffort::Off => 0,
    };
    let budget = desired.min(max_tokens.saturating_sub(1024));
    AnthropicRequest {
        max_tokens,
        messages: rows,
        model: &route.model,
        stream: true,
        system,
        temperature: (budget < 1024).then(|| json!(temperature)),
        thinking: (budget >= 1024).then(|| json!({"type":"enabled","budget_tokens":budget})),
        tools: schemas,
    }
}
