//! Workspace tools, shell execution, web search, memory/plan tools,
//! diff snapshots, and interactive permission approval gates.

use std::{
    borrow::Cow,
    fs,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::{process::Command, sync::watch};

use crate::{
    mcp::{self, McpRemoteTool},
    protocol::{
        AppSettings, BackendEvent, EntryDto, EntryKindDto, LogLevel, MessagingConfig,
        MessagingProvider, PlanStepDto, RoutineDto, ShellKind, WebSearchProvider,
    },
    providers::ToolDefinition,
    scheduler,
    state::{expand_tilde, AppState, FileSnapshot, PermissionDecision},
};

#[derive(Clone)]
pub struct ToolContext {
    pub state: Arc<AppState>,
    pub session_id: u32,
    pub bot_id: Option<u32>,
    pub workspace: PathBuf,
    pub allow_subagents: bool,
    pub inherit_permissions: bool,
    pub mcp_tools: Vec<McpRemoteTool>,
}

// Built-in schemas are literal constants. Share just the immutable JSON
// trees, never a selected tool list, setting, permission or piece of chat.
macro_rules! schema {
    ($($json:tt)+) => {{
        static VALUE: std::sync::LazyLock<Arc<Value>> =
            std::sync::LazyLock::new(|| Arc::new(json!($($json)+)));
        Arc::clone(&VALUE)
    }};
}

/// Returns the JSON-schema tool definitions enabled for this session.
pub fn builtin_tool_definitions(
    settings: &AppSettings,
    skills_on: &EnabledSkills,
    allow_subagents: bool,
    is_persistent: bool,
) -> Vec<ToolDefinition> {
    let mut tools = Vec::with_capacity(16);

    if skills_on.files {
        tools.push(ToolDefinition {
            name: "read_file".into(),
            description: "Read a file inside the workspace. Supports optional 1-based line range. Images (PNG, JPEG, GIF, WebP) and PDFs are shown to you instead.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative or absolute path to read" },
                    "start_line": { "type": "integer", "description": "Optional 1-based start line" },
                    "end_line": { "type": "integer", "description": "Optional 1-based end line (inclusive)" }
                },
                "required": ["path"]
            }),
        });
        tools.push(ToolDefinition {
            name: "write_file".into(),
            description: "Create or overwrite a file in the workspace with new content.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File path to write" },
                    "content": { "type": "string", "description": "Full new file contents" }
                },
                "required": ["path", "content"]
            }),
        });
        tools.push(ToolDefinition {
            name: "edit_file".into(),
            description: "Replace an exact substring in an existing workspace file.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File path to edit" },
                    "target": { "type": "string", "description": "Exact existing text to replace" },
                    "replacement": { "type": "string", "description": "Replacement text" }
                },
                "required": ["path", "target", "replacement"]
            }),
        });
        tools.push(ToolDefinition {
            name: "list_files".into(),
            description: "List files and directories under a workspace path (skips ignored dirs).".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Subdirectory to list (defaults to workspace root)" },
                    "max_depth": { "type": "integer", "description": "Maximum recursion depth (default 3)" }
                }
            }),
        });
        tools.push(ToolDefinition {
            name: "search_files".into(),
            description: "Search for a text pattern across files in the workspace.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Case-insensitive substring to search for" },
                    "path": { "type": "string", "description": "Optional subdirectory to narrow search" }
                },
                "required": ["query"]
            }),
        });
    }

    if skills_on.terminal {
        tools.push(ToolDefinition {
            name: "run_command".into(),
            description: "Execute a shell command in the workspace and return stdout/stderr.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Shell command line to run" },
                    "cwd": { "type": "string", "description": "Optional relative working directory" }
                },
                "required": ["command"]
            }),
        });
    }

    if skills_on.web_search {
        tools.push(ToolDefinition {
            name: "web_search".into(),
            description:
                "Search the web for current information and return titles, URLs, and snippets."
                    .into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search query" }
                },
                "required": ["query"]
            }),
        });
        tools.push(ToolDefinition {
            name: "fetch_url".into(),
            description: "Fetch an http(s) URL and return its text, with links. A long page comes in parts: pass `offset` to read on.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "HTTP or HTTPS URL to fetch" },
                    "offset": { "type": "integer", "description": "Where to start reading, as given at the end of the part before. Leave out for the beginning." }
                },
                "required": ["url"]
            }),
        });
    }

    if skills_on.browser {
        tools.push(ToolDefinition {
            name: "browse_page".into(),
            description: "Load a web page (optionally rendering JavaScript via local headless Chrome/Edge) and extract its title, clean text, hyperlinks, and HTML forms/fields. A long page comes in parts: pass `offset` to read on.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "HTTP or HTTPS URL to inspect" },
                    "render_js": { "type": "boolean", "description": "If true, render JavaScript DOM using local headless Chrome/Edge/Chromium when installed" },
                    "offset": { "type": "integer", "description": "Where to start reading the text, as given at the end of the part before. Leave out for the beginning." }
                },
                "required": ["url"]
            }),
        });
        tools.push(ToolDefinition {
            name: "submit_form".into(),
            description: "Submit an HTML or JSON form using the persistent browser session (cookies are kept between calls) and return the response status, title, and page text. Pass `form_page` (on the same site as `url`) to include the hidden fields, such as a CSRF token, of the form on that page that posts to `url`.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "Form action URL (http:// or https://)" },
                    "method": { "type": "string", "enum": ["GET", "POST"], "description": "HTTP method (default POST)" },
                    "fields": { "type": "object", "description": "Key-value map of form fields to submit" },
                    "content_type": { "type": "string", "enum": ["form", "json"], "description": "Body encoding for POST (default form)" },
                    "form_page": { "type": "string", "description": "Optional URL of the page containing the form, on the same site as `url`; the hidden inputs of the form that posts to `url` are merged in and the page is sent as the Referer" }
                },
                "required": ["url", "fields"]
            }),
        });
        tools.push(ToolDefinition {
            name: "open_url".into(),
            description: "Open a web URL in the user's default desktop browser.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "HTTP or HTTPS URL to open" }
                },
                "required": ["url"]
            }),
        });
    }

    if skills_on.messages {
        tools.push(ToolDefinition {
            name: "send_message_update".into(),
            description: "Send a concise update or alert to the user via their configured messaging channel (Desktop notification, Slack, Discord, Telegram, or Webhook).".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short headline for the update" },
                    "message": { "type": "string", "description": "Body text of the update" }
                },
                "required": ["title", "message"]
            }),
        });
    }

    tools.push(ToolDefinition {
        name: "update_plan".into(),
        description: "Publish or update the checklist of steps for a multi-step task.".into(),
        parameters: schema!({
            "type": "object",
            "properties": {
                "steps": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "title": { "type": "string" },
                            "state": { "type": "string", "enum": ["done", "now", "next"] }
                        },
                        "required": ["title", "state"]
                    }
                }
            },
            "required": ["steps"]
        }),
    });

    if settings.memory.global_memory_enabled || is_persistent {
        tools.push(ToolDefinition {
            name: "remember_fact".into(),
            description: "Save a durable user preference or project fact to memory.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Short factual statement to remember" },
                    "global": { "type": "boolean", "description": "True to save in global memory for all chats & bots" }
                },
                "required": ["text"]
            }),
        });
    }

    if is_persistent {
        tools.push(ToolDefinition {
            name: "search_history".into(),
            description: "Search older compacted conversation history in this bot session by keyword. Use only when you need past details no longer in active context.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Case-insensitive keyword or phrase to search for" },
                    "limit": { "type": "integer", "description": "Max matches to return (default 10, max 25)" }
                },
                "required": ["query"]
            }),
        });
        tools.push(ToolDefinition {
            name: "read_history".into(),
            description: "Read a bounded slice of older messages from this bot conversation by message index (from search_history) or just before the latest compaction checkpoint.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "start_index": { "type": "integer", "description": "0-based message index to start reading from (omit to read messages just before the latest checkpoint)" },
                    "limit": { "type": "integer", "description": "Number of messages to read (default 12, max 30)" }
                }
            }),
        });
        tools.push(ToolDefinition {
            name: "handoff_to_bot".into(),
            description: "Hand off a task or message asynchronously to another teammate bot by name. Queues politely behind any active user turn on the target bot.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "bot_name": { "type": "string", "description": "Exact name of the teammate bot to hand off to" },
                    "message": { "type": "string", "description": "Clear instructions, context, or results to hand off" }
                },
                "required": ["bot_name", "message"]
            }),
        });
        if skills_on.schedules {
            tools.push(ToolDefinition {
                name: "list_schedules".into(),
                description: "List scheduled routines assigned to this bot.".into(),
                parameters: schema!({
                    "type": "object",
                    "properties": {}
                }),
            });
            tools.push(ToolDefinition {
                name: "create_schedule".into(),
                description: "Create a recurring cron schedule for this bot.".into(),
                parameters: schema!({
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Short schedule name" },
                        "cron": { "type": "string", "description": "Standard 5-field cron expression: minute hour day month weekday" },
                        "instructions": { "type": "string", "description": "Task instructions to run when triggered" },
                        "when": { "type": "string", "description": "Human-readable cadence summary, e.g. 'Weekdays at 9:00'" }
                    },
                    "required": ["name", "cron", "instructions"]
                }),
            });
            tools.push(ToolDefinition {
                name: "toggle_schedule".into(),
                description: "Enable or pause one of this bot's schedules by ID.".into(),
                parameters: schema!({
                    "type": "object",
                    "properties": {
                        "schedule_id": { "type": "integer", "description": "Numeric schedule ID from list_schedules" },
                        "enabled": { "type": "boolean", "description": "True to enable, false to pause" }
                    },
                    "required": ["schedule_id", "enabled"]
                }),
            });
        }
    }

    if allow_subagents && settings.subagents.enabled {
        tools.push(ToolDefinition {
            name: "spawn_subagent".into(),
            description: "Delegate a focused sub-task to an independent subagent and receive its summary.".into(),
            parameters: schema!({
                "type": "object",
                "properties": {
                    "role": { "type": "string", "description": "Short role label, e.g. 'Test Runner' or 'Codebase Researcher'" },
                    "prompt": { "type": "string", "description": "Clear task assignment for the subagent" }
                },
                "required": ["role", "prompt"]
            }),
        });
    }

    tools
}

#[derive(Clone, Copy, Debug)]
pub struct EnabledSkills {
    pub files: bool,
    pub terminal: bool,
    pub web_search: bool,
    pub browser: bool,
    pub messages: bool,
    pub schedules: bool,
}

impl EnabledSkills {
    pub fn for_session(state: &AppState, bot_id: Option<u32>) -> Self {
        let guard = state.data.lock().expect("state mutex poisoned");
        let is_on = |id: &str| -> bool {
            let Some((idx, skill)) = guard
                .bootstrap
                .skills
                .iter()
                .enumerate()
                .find(|(_, s)| s.id == id)
            else {
                return true;
            };
            if !skill.on {
                return false;
            }
            if let Some(bid) = bot_id {
                if let Some(bot) = guard.bootstrap.bots.iter().find(|b| b.id == bid) {
                    return bot.skill_enabled.get(idx).copied().unwrap_or(true);
                }
            }
            true
        };
        Self {
            files: is_on("files"),
            terminal: is_on("terminal"),
            web_search: is_on("web_search"),
            browser: is_on("browser"),
            messages: is_on("messages"),
            schedules: is_on("schedules"),
        }
    }
}

/// Executes a single tool call, emitting live `StepUpdated` / `FileChanged` / `PlanUpdated`
/// events and awaiting user approval whenever permissions require it.
pub async fn execute_tool(
    ctx: &ToolContext,
    name: &str,
    raw_args: &str,
    cancel: &mut watch::Receiver<bool>,
) -> String {
    let args: Value = serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}));
    let pretty_input_raw =
        serde_json::to_string_pretty(&args).unwrap_or_else(|_| raw_args.to_string());
    let pretty_input = retain_head_tail(&pretty_input_raw, 4_000, 2_000, 1_500, None);
    let title = step_title(name, &args);

    ctx.state.emit(BackendEvent::StepUpdated {
        session_id: ctx.session_id,
        title: title.clone(),
        detail: "running…".into(),
        working: true,
        fault: false,
        input: pretty_input.clone(),
        output: String::new(),
        tool: name.to_string(),
    });

    let outcome: Result<(String, String)> = match name {
        "read_file" => tool_read_file(ctx, &args),
        "write_file" => tool_write_file(ctx, &args, cancel).await,
        "edit_file" => tool_edit_file(ctx, &args, cancel).await,
        "list_files" => tool_list_files(ctx, &args),
        "search_files" => tool_search_files(ctx, &args),
        "run_command" => tool_run_command(ctx, &args, cancel).await,
        "web_search" => tool_web_search(ctx, &args, cancel).await,
        "fetch_url" => tool_fetch_url(ctx, &args, cancel).await,
        "browse_page" => tool_browse_page(ctx, &args, cancel).await,
        "submit_form" => tool_submit_form(ctx, &args, cancel).await,
        "open_url" => tool_open_url(ctx, &args, cancel).await,
        "send_message_update" => tool_send_message_update(ctx, &args, cancel).await,
        "list_schedules" => tool_list_schedules(ctx),
        "create_schedule" => tool_create_schedule(ctx, &args),
        "toggle_schedule" => tool_toggle_schedule(ctx, &args),
        "update_plan" => tool_update_plan(ctx, &args),
        "remember_fact" => tool_remember_fact(ctx, &args),
        "search_history" => tool_search_history(ctx, &args),
        "read_history" => tool_read_history(ctx, &args),
        "handoff_to_bot" => tool_handoff_to_bot(ctx, &args),
        "spawn_subagent" => tool_spawn_subagent(ctx, &args, cancel).await,
        other => tool_mcp(ctx, other, args).await,
    };

    match outcome {
        Ok((detail, output)) => {
            let ui_preview = retain_head_tail(&output, 4_000, 2_000, 1_500, None);
            // Web pages come in parts of their own, and trimming one here would
            // lose its middle for good
            let in_parts = matches!(name, "fetch_url" | "browse_page" | "submit_form");
            let model_output = if output.len() > 8_192 && !in_parts {
                let spill_dir = crate::state::data_dir_for(&ctx.state.settings()).join("spill");
                let spill_id = ctx.state.next_id();
                retain_head_tail(&output, 8_192, 4_096, 3_072, Some((&spill_dir, spill_id)))
            } else {
                output
            };
            ctx.state.emit(BackendEvent::StepUpdated {
                session_id: ctx.session_id,
                title,
                detail,
                working: false,
                fault: false,
                input: pretty_input,
                output: ui_preview,
                tool: name.to_string(),
            });
            model_output
        }
        Err(err) => {
            // Keep the detailed message in its chat, not in global diagnostics.
            let msg = match err.downcast::<reqwest::Error>() {
                Ok(http) => http.without_url().to_string(),
                Err(other) => other.to_string(),
            };
            ctx.state.log(
                LogLevel::Warn,
                "tool",
                &format!("A tool failed in session {}", ctx.session_id),
            );
            ctx.state.emit(BackendEvent::StepUpdated {
                session_id: ctx.session_id,
                title,
                detail: "failed".into(),
                working: false,
                fault: true,
                input: pretty_input,
                output: msg.clone(),
                tool: name.to_string(),
            });
            format!("Error: {msg}")
        }
    }
}

fn step_title(name: &str, args: &Value) -> String {
    match name {
        "read_file" => format!(
            "Read {}",
            args.get("path").and_then(Value::as_str).unwrap_or("file")
        ),
        "write_file" => format!(
            "Write {}",
            args.get("path").and_then(Value::as_str).unwrap_or("file")
        ),
        "edit_file" => format!(
            "Edit {}",
            args.get("path").and_then(Value::as_str).unwrap_or("file")
        ),
        "list_files" => "List workspace files".into(),
        "search_files" => format!(
            "Search “{}”",
            args.get("query").and_then(Value::as_str).unwrap_or("")
        ),
        "run_command" => {
            let cmd = args
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("command");
            format!("Run {}", truncate_str(cmd, 44))
        }
        "web_search" => format!(
            "Search web · {}",
            args.get("query").and_then(Value::as_str).unwrap_or("")
        ),
        "fetch_url" => format!(
            "Fetch {}",
            args.get("url").and_then(Value::as_str).unwrap_or("URL")
        ),
        "browse_page" => format!(
            "Browse {}",
            truncate_str(
                args.get("url").and_then(Value::as_str).unwrap_or("page"),
                48
            )
        ),
        "submit_form" => format!(
            "Submit form · {}",
            truncate_str(args.get("url").and_then(Value::as_str).unwrap_or("URL"), 40)
        ),
        "open_url" => format!(
            "Open {}",
            truncate_str(args.get("url").and_then(Value::as_str).unwrap_or("URL"), 48)
        ),
        "send_message_update" => format!(
            "Send update · {}",
            truncate_str(
                args.get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("message"),
                36
            )
        ),
        "list_schedules" => "List schedules".into(),
        "create_schedule" => format!(
            "Schedule · {}",
            truncate_str(
                args.get("name").and_then(Value::as_str).unwrap_or("new"),
                40
            )
        ),
        "toggle_schedule" => "Update schedule".into(),
        "update_plan" => "Update plan".into(),
        "remember_fact" => "Save to memory".into(),
        "search_history" => format!(
            "Recall history · {}",
            args.get("query").and_then(Value::as_str).unwrap_or("")
        ),
        "read_history" => "Read earlier messages".into(),
        "handoff_to_bot" => format!(
            "Hand off to {}",
            args.get("bot_name")
                .and_then(Value::as_str)
                .unwrap_or("bot")
        ),
        "spawn_subagent" => format!(
            "Subagent · {}",
            args.get("role").and_then(Value::as_str).unwrap_or("Worker")
        ),
        other => format!("Tool · {other}"),
    }
}

// ---------- Path Sandboxing & Permission Gate ----------

fn resolve_workspace_path(
    ctx: &ToolContext,
    raw: &str,
    must_exist: bool,
) -> Result<(PathBuf, String)> {
    let settings = ctx.state.settings();
    let expanded = expand_tilde(raw);
    let candidate = if expanded.is_absolute() {
        expanded
    } else {
        ctx.workspace.join(expanded)
    };
    let normalized = normalize_path(&candidate);

    if settings.permissions.workspace_only {
        let ws_norm = normalize_path(&ctx.workspace);
        let allowed_roots: Vec<PathBuf> = std::iter::once(ws_norm.clone())
            .chain(
                settings
                    .allowed_folders
                    .iter()
                    .map(|f| normalize_path(&expand_tilde(f))),
            )
            .collect();
        let inside = allowed_roots
            .iter()
            .any(|root| normalized.starts_with(root));
        if !inside {
            return Err(anyhow!(
                "Path '{}' is outside the workspace and allowed folders.",
                normalized.display()
            ));
        }
    }

    if must_exist && !normalized.exists() {
        return Err(anyhow!("File not found: {}", normalized.display()));
    }

    let display = normalized
        .strip_prefix(&normalize_path(&ctx.workspace))
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| normalized.to_string_lossy().to_string());
    Ok((normalized, display))
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Whether a never-run rule holds for a command: the rule as whole words
/// anywhere in it, so `format` stops `format C:` but not `git log --format=x`.
fn blocked_by(rule: &str, command: &str) -> bool {
    let rule = rule.trim().to_ascii_lowercase();
    if rule.is_empty() {
        return false;
    }
    let cmd = command.to_ascii_lowercase();
    let edge = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || ";&|()`'\"".contains(c));
    cmd.match_indices(&rule).any(|(at, _)| {
        edge(cmd[..at].chars().next_back()) && edge(cmd[at + rule.len()..].chars().next())
    })
}

/// Whether an always-allowed prefix covers a command: it starts the command as
/// whole words, and nothing is chained or redirected after it, so `git status`
/// does not let `git status && rm -rf ~` through.
fn allowed_by(prefix: &str, command: &str) -> bool {
    let prefix = prefix.trim().to_ascii_lowercase();
    let cmd = command.trim().to_ascii_lowercase();
    if prefix.is_empty() || !cmd.starts_with(&prefix) {
        return false;
    }
    let whole_word = cmd[prefix.len()..]
        .chars()
        .next()
        .is_none_or(char::is_whitespace);
    let chained = ["&", "|", ";", "`", "$(", ">", "<", "\n", "\r"]
        .iter()
        .any(|op| cmd.contains(op));
    whole_word && !chained
}

pub(crate) fn session_permissions(
    state: &AppState,
    bot_id: Option<u32>,
    inherit_permissions: bool,
) -> (bool, bool, bool, bool) {
    if !inherit_permissions {
        return (false, false, false, false);
    }
    let guard = state.data.lock().expect("state mutex poisoned");
    let ext_ok = guard.bootstrap.settings.permissions.external_freely;
    if let Some(bid) = bot_id {
        if let Some(bot) = guard.bootstrap.bots.iter().find(|b| b.id == bid) {
            return (bot.edit_freely, bot.run_freely, bot.web_freely, ext_ok);
        }
    }
    let p = &guard.bootstrap.settings.permissions;
    (p.edit_freely, p.run_freely, p.web_freely, ext_ok)
}

#[allow(clippy::too_many_arguments)]
async fn require_permission(
    ctx: &ToolContext,
    question: String,
    command: Option<String>,
    edits: bool,
    runs: bool,
    web: bool,
    cancel: &mut watch::Receiver<bool>,
) -> Result<()> {
    require_permission_ext(ctx, question, command, edits, runs, web, false, cancel).await
}

#[allow(clippy::too_many_arguments)]
async fn require_permission_ext(
    ctx: &ToolContext,
    question: String,
    command: Option<String>,
    edits: bool,
    runs: bool,
    web: bool,
    external: bool,
    cancel: &mut watch::Receiver<bool>,
) -> Result<()> {
    let (edit_ok, run_ok, web_ok, ext_ok) =
        session_permissions(&ctx.state, ctx.bot_id, ctx.inherit_permissions);
    if (edits && edit_ok)
        || (runs && run_ok)
        || (web && !external && web_ok)
        || (external && ext_ok)
    {
        return Ok(());
    }

    if *cancel.borrow() || cancel.has_changed().is_err() {
        return Err(anyhow!("Cancelled while waiting for permission"));
    }
    let request_id = format!("req-{}", ctx.state.next_id());
    let mut pending = ctx.state.register_permission(ctx.session_id, &request_id, cancel);
    ctx.state.emit(BackendEvent::PermissionRequested {
        session_id: ctx.session_id,
        request_id,
        bot_id: ctx.bot_id,
        question,
        command,
        edits,
        runs,
        web: web && !external,
        external,
    });

    let decision = tokio::select! {
        biased;
        res = &mut pending.receiver => res.unwrap_or(PermissionDecision::Declined),
        _ = cancel.changed() => return Err(anyhow!("Cancelled while waiting for permission")),
    };

    match decision {
        PermissionDecision::Allowed => Ok(()),
        PermissionDecision::Always => {
            {
                let mut guard = ctx.state.data.lock().expect("state mutex poisoned");
                if external {
                    guard.bootstrap.settings.permissions.external_freely = true;
                }
                if let Some(bid) = ctx.bot_id {
                    if let Some(bot) = guard.bootstrap.bots.iter_mut().find(|b| b.id == bid) {
                        if edits {
                            bot.edit_freely = true;
                        }
                        if runs {
                            bot.run_freely = true;
                        }
                        if web && !external {
                            bot.web_freely = true;
                        }
                    }
                } else {
                    let p = &mut guard.bootstrap.settings.permissions;
                    if edits {
                        p.edit_freely = true;
                    }
                    if runs {
                        p.run_freely = true;
                    }
                    if web && !external {
                        p.web_freely = true;
                    }
                }
            }
            if external || ctx.bot_id.is_none() {
                ctx.state.save_settings();
            } else {
                ctx.state.save();
            }
            Ok(())
        }
        PermissionDecision::Declined => Err(anyhow!("Permission declined by user.")),
    }
}

// ---------- Built-in Tool Implementations ----------

/// Starts the line of a tool result naming an image or PDF the model is shown
/// next, by its full path.
pub const SHOWN: &str = "Shown to you next: ";

fn tool_read_file(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let raw_path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'path' argument"))?;
    let (path, display) = resolve_workspace_path(ctx, raw_path, true)?;
    // An image or PDF is looked at, not read as text
    if crate::attachments::media_type(&path).is_some() {
        if !path.is_file() {
            return Err(anyhow!("Could not read {display}: no such file"));
        }
        return Ok((
            "Looked at it".into(),
            format!("{display} opened.\n{SHOWN}{}", path.display()),
        ));
    }
    let content =
        fs::read_to_string(&path).map_err(|e| anyhow!("Could not read {display}: {e}"))?;
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    let start = args
        .get("start_line")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as usize;
    let end = args
        .get("end_line")
        .and_then(Value::as_u64)
        .map(|e| e as usize)
        .unwrap_or_else(|| (start + 199).min(total))
        .min(total);

    let mut numbered = format!("[{display}: lines {start}..={end} of {total}]\n");
    for (idx, line) in lines
        .iter()
        .enumerate()
        .skip(start.saturating_sub(1))
        .take(end.saturating_sub(start.saturating_sub(1)))
    {
        // Cap individual lines (e.g. minified JS/JSON) so one line can't blow up context
        let capped = truncate_str(line, 400);
        numbered.push_str(&format!("{}: {capped}\n", idx + 1));
    }
    Ok((format!("{total} lines"), numbered))
}

async fn tool_write_file(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let raw_path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'path' argument"))?;
    let content = args
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'content' argument"))?;
    let (path, display) = resolve_workspace_path(ctx, raw_path, false)?;

    require_permission(
        ctx,
        format!("Allow writing to {display}?"),
        None,
        true,
        false,
        false,
        cancel,
    )
    .await?;

    let previous = fs::read_to_string(&path).ok();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, content)?;

    record_and_emit_diff(ctx, &path, &display, previous, content);
    Ok((
        format!("{} lines", content.lines().count()),
        format!("Wrote {display}"),
    ))
}

async fn tool_edit_file(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let raw_path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'path' argument"))?;
    let target = args
        .get("target")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'target' argument"))?;
    let replacement = args
        .get("replacement")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'replacement' argument"))?;

    let (path, display) = resolve_workspace_path(ctx, raw_path, true)?;
    let previous = fs::read_to_string(&path)?;
    if !previous.contains(target) {
        return Err(anyhow!("Target text not found in {display}"));
    }

    require_permission(
        ctx,
        format!("Allow editing {display}?"),
        None,
        true,
        false,
        false,
        cancel,
    )
    .await?;

    let updated = previous.replacen(target, replacement, 1);
    fs::write(&path, &updated)?;
    record_and_emit_diff(ctx, &path, &display, Some(previous), &updated);
    Ok(("edited".into(), format!("Updated {display}")))
}

fn record_and_emit_diff(
    ctx: &ToolContext,
    abs_path: &Path,
    display: &str,
    previous: Option<String>,
    next: &str,
) {
    let (removed, added) = compute_simple_diff(previous.as_deref().unwrap_or(""), next);
    let entry_id = ctx.state.next_id();
    ctx.state.record_file_snapshot(
        ctx.session_id,
        entry_id,
        display,
        FileSnapshot {
            path: abs_path.to_string_lossy().to_string(),
            previous_content: previous,
        },
    );
    ctx.state.record_entry(
        ctx.session_id,
        EntryDto {
            id: entry_id,
            body: EntryKindDto::Change {
                file: display.to_string(),
                removed: removed.clone(),
                added: added.clone(),
                reverted: false,
            },
            at: None,
            read: true,
            from: ctx.bot_id,
            reactions: Vec::new(),
            reply_to: None,
            edited: false,
        },
    );
    ctx.state.emit(BackendEvent::FileChanged {
        session_id: ctx.session_id,
        file: display.to_string(),
        removed,
        added,
    });
}

fn common_diff_edges<'a>(old: &'a str, new: &'a str) -> (&'a str, &'a str) {
    // Skip equal blocks without visiting each short line in a large file. A
    // block may end mid-character; only ever slice text immediately after LF.
    const CHUNK: usize = 256;
    let a = old.as_bytes();
    let b = new.as_bytes();
    let len = a.len().min(b.len());
    if len < CHUNK {
        return (old, new);
    }
    let mut prefix = 0;
    while prefix + CHUNK <= len && a[prefix..prefix + CHUNK] == b[prefix..prefix + CHUNK] {
        prefix += CHUNK;
    }
    while prefix < len && a[prefix] == b[prefix] {
        prefix += 1;
    }
    if prefix == a.len() && prefix == b.len() {
        return ("", "");
    }
    let start = a[..prefix]
        .iter()
        .rposition(|&c| c == b'\n')
        .map_or(0, |i| i + 1);
    let (old, new) = (&old[start..], &new[start..]);

    let matched = old
        .as_bytes()
        .rchunks_exact(CHUNK)
        .zip(new.as_bytes().rchunks_exact(CHUNK))
        .take_while(|(a, b)| a == b)
        .count()
        * CHUNK;
    // Prefix wins for repeated lines. When the first byte difference is just
    // line endings, leave the remaining comparison to str::lines below.
    if matched == 0 || old.lines().next() == new.lines().next() {
        return (old, new);
    }
    let Some(line_end) = old.as_bytes()[old.len() - matched..]
        .iter()
        .position(|&c| c == b'\n')
    else {
        return (old, new);
    };
    let tail = matched - line_end - 1;
    (&old[..old.len() - tail], &new[..new.len() - tail])
}

pub fn compute_simple_diff(old: &str, new: &str) -> (Vec<String>, Vec<String>) {
    // Only a short preview is displayed. Walk in from both ends instead of
    // building two file-sized line indexes for a one-line change.
    let (old, new) = common_diff_edges(old, new);
    let mut before = old.lines().peekable();
    let mut after = new.lines().peekable();
    while before.peek().is_some() && before.peek() == after.peek() {
        before.next();
        after.next();
    }
    let mut before = before.rev().peekable();
    let mut after = after.rev().peekable();
    while before.peek().is_some() && before.peek() == after.peek() {
        before.next();
        after.next();
    }
    let removed = before.rev().take(16).map(str::to_owned).collect();
    let added = after.rev().take(16).map(str::to_owned).collect();
    (removed, added)
}

fn tool_list_files(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let rel = args.get("path").and_then(Value::as_str).unwrap_or(".");
    let max_depth = args
        .get("max_depth")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .min(6) as usize;
    let (root, _) = resolve_workspace_path(ctx, rel, true)?;
    let ignored = ctx.state.settings().ignored_patterns;
    let mut found = Vec::new();
    walk_dir(&root, &root, 0, max_depth, &ignored, &mut found, 200);
    Ok((format!("{} items", found.len()), found.join("\n")))
}

fn walk_dir(
    base: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    ignored: &[String],
    out: &mut Vec<String>,
    limit: usize,
) {
    if depth > max_depth || out.len() >= limit {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        if out.len() >= limit {
            break;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if ignored.iter().any(|p| p == &name) {
            continue;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let is_dir = entry
            .file_type()
            .map(|ft| ft.is_dir())
            .unwrap_or_else(|_| path.is_dir());
        if is_dir {
            out.push(format!("{rel}/"));
            walk_dir(base, &path, depth + 1, max_depth, ignored, out, limit);
        } else {
            out.push(rel);
        }
    }
}

/// Zero-allocation ASCII case-insensitive substring check (`needle_lower` must be lowercase ASCII).
#[inline]
fn contains_ascii_icase(haystack: &str, needle_lower: &str) -> bool {
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    if h.len() < n.len() {
        return false;
    }
    let first = n[0];
    let last_start = h.len() - n.len();
    let mut i = 0;
    while i <= last_start {
        if h[i].to_ascii_lowercase() == first
            && h[i + 1..i + n.len()]
                .iter()
                .zip(&n[1..])
                .all(|(&a, &b)| a.to_ascii_lowercase() == b)
        {
            return true;
        }
        i += 1;
    }
    false
}

fn tool_search_files(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'query' argument"))?;
    let needle = query.to_ascii_lowercase();
    let is_ascii = needle.is_ascii();
    let rel = args.get("path").and_then(Value::as_str).unwrap_or(".");
    let (root, _) = resolve_workspace_path(ctx, rel, true)?;
    let ignored = ctx.state.settings().ignored_patterns;

    let mut files = Vec::new();
    walk_dir(&root, &root, 0, 5, &ignored, &mut files, 400);

    let mut hits = Vec::new();
    for rel_file in files {
        if rel_file.ends_with('/') {
            continue;
        }
        let full = root.join(&rel_file);
        let Ok(meta) = fs::metadata(&full) else {
            continue;
        };
        if meta.len() > 512_000 {
            continue;
        }
        let Ok(content) = fs::read_to_string(&full) else {
            continue;
        };
        for (idx, line) in content.lines().enumerate() {
            let matched = if is_ascii {
                contains_ascii_icase(line, &needle)
            } else {
                line.to_lowercase().contains(&needle)
            };
            if matched {
                let snippet = truncate_str(line.trim(), 180);
                hits.push(format!("{rel_file}:{}: {snippet}", idx + 1));
                if hits.len() >= 50 {
                    break;
                }
            }
        }
        if hits.len() >= 50 {
            break;
        }
    }
    Ok((format!("{} matches", hits.len()), hits.join("\n")))
}

async fn tool_run_command(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let command = args
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'command' argument"))?
        .trim();
    if command.is_empty() {
        return Err(anyhow!("Command is empty."));
    }

    let settings = ctx.state.settings();
    if let Some(blocked) = settings
        .permissions
        .blocked_commands
        .iter()
        .find(|rule| blocked_by(rule, command))
    {
        return Err(anyhow!("Blocked by safety rule: `{blocked}`"));
    }

    let allowlisted = settings
        .permissions
        .allowed_commands
        .iter()
        .any(|prefix| allowed_by(prefix, command));

    if !allowlisted {
        require_permission(
            ctx,
            "Allow running this terminal command?".into(),
            Some(command.to_string()),
            false,
            true,
            false,
            cancel,
        )
        .await?;
    }

    let cwd = if let Some(rel) = args.get("cwd").and_then(Value::as_str) {
        resolve_workspace_path(ctx, rel, true)?.0
    } else {
        ctx.workspace.clone()
    };

    let mut child = build_shell_command(settings.shell, command);
    if cwd.exists() {
        child.current_dir(&cwd);
    }

    let timeout =
        Duration::from_secs(settings.permissions.command_timeout_secs.clamp(
            crate::protocol::COMMAND_SECONDS.0,
            crate::protocol::COMMAND_SECONDS.1,
        ) as u64);
    let output = tokio::select! {
        res = tokio::time::timeout(timeout, child.output()) => {
            res.map_err(|_| anyhow!("Command timed out after {}s", timeout.as_secs()))?
                .map_err(|e| anyhow!("Failed to run command: {e}"))?
        }
        _ = cancel.changed() => return Err(anyhow!("Command cancelled")),
    };

    let code = output.status.code().unwrap_or(-1);
    let mut combined = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&stderr);
    }
    let detail = if code == 0 {
        "exit 0".into()
    } else {
        format!("exit {code}")
    };
    Ok((detail, combined))
}

fn build_shell_command(shell: ShellKind, command: &str) -> Command {
    let mut c = match shell {
        ShellKind::PowerShell => {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-Command", command]);
            c
        }
        ShellKind::Bash => {
            let mut c = Command::new("bash");
            c.args(["-lc", command]);
            c
        }
        ShellKind::Zsh => {
            let mut c = Command::new("zsh");
            c.args(["-lc", command]);
            c
        }
        ShellKind::System => {
            if cfg!(windows) {
                let mut c = Command::new("powershell");
                c.args(["-NoProfile", "-Command", command]);
                c
            } else {
                let mut c = Command::new("sh");
                c.args(["-c", command]);
                c
            }
        }
    };
    c.kill_on_drop(true);
    #[cfg(target_os = "windows")]
    crate::os::hide_windows_console(&mut c);
    c
}

async fn tool_web_search(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'query' argument"))?;

    require_permission(
        ctx,
        format!("Allow searching the web for “{query}”?"),
        None,
        false,
        false,
        true,
        cancel,
    )
    .await?;

    let cfg = ctx.state.settings().web_search;
    match cfg.provider {
        WebSearchProvider::Parallel => {
            if !cfg.api_key.trim().is_empty() {
                let resp = ctx
                    .state
                    .http()
                    .post("https://api.parallel.ai/v1/search")
                    .header("x-api-key", cfg.api_key.trim())
                    .json(&json!({
                        "objective": query,
                        "search_queries": [query],
                        "max_results": 6
                    }))
                    .timeout(Duration::from_secs(20))
                    .send()
                    .await?;
                if !resp.status().is_success() {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(anyhow!(
                        "Parallel Search API returned HTTP {status}: {body}"
                    ));
                }
                let v: Value = resp.json().await?;
                let items = format_parallel_results(&v);
                Ok((
                    format!("{} results · Parallel", items.len()),
                    items.join("\n"),
                ))
            } else {
                // Free keyless Parallel Search via Streamable HTTP MCP (no API key required)
                let text = call_parallel_keyless_mcp(
                    ctx.state.http(),
                    "web_search",
                    json!({
                        "objective": query,
                        "search_queries": [query],
                        "max_results": 6
                    }),
                )
                .await?;
                Ok(("Parallel (free)".into(), text))
            }
        }
        WebSearchProvider::TinyFish => {
            let api_key = cfg.api_key.trim();
            if api_key.is_empty() {
                return Err(anyhow!(
                    "Add your TinyFish API key in Settings → Tools & MCP (free tier at agent.tinyfish.ai/api-keys)."
                ));
            }
            let url = reqwest::Url::parse_with_params(
                "https://api.search.tinyfish.ai",
                &[("query", query)],
            )?;
            let resp = ctx
                .state
                .http()
                .get(url)
                .header("X-API-Key", api_key)
                .timeout(Duration::from_secs(20))
                .send()
                .await?;
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(anyhow!(
                    "TinyFish Search API returned HTTP {status}: {body}"
                ));
            }
            let v: Value = resp.json().await?;
            let items = format_tinyfish_results(&v);
            Ok((
                format!("{} results · TinyFish", items.len()),
                items.join("\n"),
            ))
        }
        WebSearchProvider::Brave if !cfg.api_key.trim().is_empty() => {
            let url = reqwest::Url::parse_with_params(
                "https://api.search.brave.com/res/v1/web/search",
                &[("q", query), ("count", "6")],
            )?;
            let resp = ctx
                .state
                .http()
                .get(url)
                .header("X-Subscription-Token", cfg.api_key.trim())
                .timeout(Duration::from_secs(12))
                .send()
                .await?;
            let v: Value = resp.json().await?;
            let items: Vec<String> = v
                .pointer("/web/results")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .take(6)
                        .map(|r| {
                            format!(
                                "- **{}** ({})\n  {}",
                                r.get("title").and_then(Value::as_str).unwrap_or(""),
                                r.get("url").and_then(Value::as_str).unwrap_or(""),
                                r.get("description").and_then(Value::as_str).unwrap_or("")
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok((format!("{} results", items.len()), items.join("\n")))
        }
        WebSearchProvider::Tavily if !cfg.api_key.trim().is_empty() => {
            let resp = ctx
                .state
                .http()
                .post("https://api.tavily.com/search")
                .json(&json!({
                    "api_key": cfg.api_key.trim(),
                    "query": query,
                    "max_results": 6
                }))
                .timeout(Duration::from_secs(12))
                .send()
                .await?;
            let v: Value = resp.json().await?;
            let items: Vec<String> = v
                .get("results")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .take(6)
                        .map(|r| {
                            format!(
                                "- **{}** ({})\n  {}",
                                r.get("title").and_then(Value::as_str).unwrap_or(""),
                                r.get("url").and_then(Value::as_str).unwrap_or(""),
                                r.get("content").and_then(Value::as_str).unwrap_or("")
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok((format!("{} results", items.len()), items.join("\n")))
        }
        WebSearchProvider::Searxng if !cfg.base_url.trim().is_empty() => {
            let base = cfg.base_url.trim().trim_end_matches('/');
            let url = reqwest::Url::parse_with_params(
                &format!("{base}/search"),
                &[("q", query), ("format", "json")],
            )?;
            let resp = ctx
                .state
                .http()
                .get(url)
                .timeout(Duration::from_secs(12))
                .send()
                .await?;
            let v: Value = resp.json().await?;
            let items: Vec<String> = v
                .get("results")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .take(6)
                        .map(|r| {
                            format!(
                                "- **{}** ({})\n  {}",
                                r.get("title").and_then(Value::as_str).unwrap_or(""),
                                r.get("url").and_then(Value::as_str).unwrap_or(""),
                                r.get("content").and_then(Value::as_str).unwrap_or("")
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok((format!("{} results", items.len()), items.join("\n")))
        }
        _ => {
            // Built-in fallback via DuckDuckGo Instant Answer API
            let url = reqwest::Url::parse_with_params(
                "https://api.duckduckgo.com/",
                &[("q", query), ("format", "json"), ("no_html", "1")],
            )?;
            let resp = ctx
                .state
                .http()
                .get(url)
                .timeout(Duration::from_secs(12))
                .send()
                .await?;
            let v: Value = resp.json().await?;
            let mut lines = Vec::new();
            if let Some(abs) = v.get("AbstractText").and_then(Value::as_str) {
                if !abs.is_empty() {
                    lines.push(abs.to_string());
                }
            }
            if let Some(related) = v.get("RelatedTopics").and_then(Value::as_array) {
                for item in related.iter().take(6) {
                    if let Some(text) = item.get("Text").and_then(Value::as_str) {
                        let url = item.get("FirstURL").and_then(Value::as_str).unwrap_or("");
                        lines.push(format!("- {text} ({url})"));
                    }
                }
            }
            if lines.is_empty() {
                lines.push(format!(
                    "No instant results returned for “{query}”. Switch to Parallel (free, no key), TinyFish, Brave, Tavily, or SearXNG in Settings → Tools & MCP for full web search."
                ));
            }
            Ok((format!("{} items", lines.len()), lines.join("\n")))
        }
    }
}

static PARALLEL_MCP_SESSION: std::sync::LazyLock<std::sync::Mutex<Option<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

/// Calls Parallel's free keyless Streamable HTTP MCP server (`https://search.parallel.ai/mcp`)
/// for `web_search` or `web_fetch` without requiring an API key, reusing the initialized session.
async fn call_parallel_keyless_mcp(
    http: &reqwest::Client,
    tool_name: &str,
    arguments: Value,
) -> Result<String> {
    const ENDPOINT: &str = "https://search.parallel.ai/mcp";

    let mut session_id = PARALLEL_MCP_SESSION
        .lock()
        .ok()
        .and_then(|g| g.clone());

    for attempt in 0..2 {
        if session_id.is_none() {
            let init_resp = http
                .post(ENDPOINT)
                .header("Accept", "application/json, text/event-stream")
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": {},
                        "clientInfo": { "name": "nil-agent", "version": env!("CARGO_PKG_VERSION") }
                    }
                }))
                .timeout(Duration::from_secs(15))
                .send()
                .await?;
            let sid = init_resp
                .headers()
                .get("mcp-session-id")
                .and_then(|h| h.to_str().ok())
                .map(ToOwned::to_owned);
            // Drain body so reqwest returns the connection to the keep-alive pool
            let _ = init_resp.bytes().await;
            if let Ok(mut g) = PARALLEL_MCP_SESSION.lock() {
                *g = sid.clone();
            }
            session_id = sid;
        }

        let mut req = http
            .post(ENDPOINT)
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": tool_name,
                    "arguments": &arguments
                }
            }))
            .timeout(Duration::from_secs(25));
        if let Some(ref sid) = session_id {
            req = req.header("Mcp-Session-Id", sid);
        }

        let resp = req.send().await?;
        if (resp.status().as_u16() == 400 || resp.status().as_u16() == 404) && attempt == 0 {
            let _ = resp.bytes().await;
            if let Ok(mut g) = PARALLEL_MCP_SESSION.lock() {
                *g = None;
            }
            session_id = None;
            continue;
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!("Parallel MCP returned HTTP {status}: {body}"));
        }
        let body = resp.text().await?;
        let payload = parse_mcp_http_payload(&body)?;
        if let Some(err) = payload.get("error") {
            return Err(anyhow!("Parallel MCP error: {err}"));
        }
        let result = payload.get("result").unwrap_or(&payload);
        if let Some(content) = result.get("content").and_then(Value::as_array) {
            let parts: Vec<String> = content
                .iter()
                .filter_map(|c| c.get("text").and_then(Value::as_str).map(ToOwned::to_owned))
                .collect();
            if !parts.is_empty() {
                return Ok(parts.join("\n\n"));
            }
        }
        let formatted = format_parallel_results(result);
        if !formatted.is_empty() {
            return Ok(formatted.join("\n"));
        }
        return Ok(result.to_string());
    }
    Err(anyhow!("Parallel MCP session expired"))
}

/// Parses either a plain JSON-RPC response or a Streamable HTTP SSE (`data: {...}`) body.
fn parse_mcp_http_payload(raw: &str) -> Result<Value> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Ok(v);
    }
    let mut last_json: Option<Value> = None;
    for line in trimmed.lines() {
        let line = line.trim();
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.trim();
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(data) {
                last_json = Some(v);
            }
        }
    }
    last_json.ok_or_else(|| anyhow!("Could not parse Parallel MCP response"))
}

fn format_parallel_results(v: &Value) -> Vec<String> {
    v.get("results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(6)
                .map(|r| {
                    let title = r.get("title").and_then(Value::as_str).unwrap_or("");
                    let url = r.get("url").and_then(Value::as_str).unwrap_or("");
                    let excerpt = r
                        .get("excerpts")
                        .and_then(Value::as_array)
                        .map(|ex| {
                            ex.iter()
                                .filter_map(Value::as_str)
                                .take(2)
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            r.get("snippet")
                                .or_else(|| r.get("description"))
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned)
                        })
                        .unwrap_or_default();
                    format!("- **{title}** ({url})\n  {}", truncate_str(&excerpt, 420))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn format_tinyfish_results(v: &Value) -> Vec<String> {
    v.get("results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(8)
                .map(|r| {
                    let title = r.get("title").and_then(Value::as_str).unwrap_or("");
                    let url = r.get("url").and_then(Value::as_str).unwrap_or("");
                    let snippet = r.get("snippet").and_then(Value::as_str).unwrap_or("");
                    format!("- **{title}** ({url})\n  {}", truncate_str(snippet, 360))
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn tool_fetch_url(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let url = args
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'url' argument"))?;
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(anyhow!("Only http:// and https:// URLs are supported."));
    }
    require_permission(
        ctx,
        format!("Allow fetching {url}?"),
        None,
        false,
        false,
        true,
        cancel,
    )
    .await?;

    let (source, text) = read_page(&ctx.state.browser_for(ctx.session_id), url, cancel).await?;
    Ok((source, page_part(&text, offset_of(args), "fetch_url")))
}

/// The whole text of a page, fetched from this computer, and how it was got.
async fn read_page(
    browser: &reqwest::Client,
    url: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let resp = browser
        .get(url)
        .timeout(Duration::from_secs(20))
        .send()
        .await?;
    let status = resp.status();
    let address = resp.url().clone();
    let kind = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let readable = kind.is_empty()
        || ["text", "json", "xml", "javascript", "yaml"]
            .iter()
            .any(|k| kind.contains(k));
    if !readable {
        return Err(anyhow!("That is a {kind} file, not a page of text."));
    }
    let body = read_response_text(resp, BROWSER_MAX_BYTES).await?;
    let is_html = kind.contains("html") || (kind.is_empty() && body.trim_start().starts_with('<'));
    if !is_html {
        return Ok((format!("HTTP {status}"), body));
    }
    let text = html_to_text(&body, Some(&address));
    // Some pages are blank until their scripts run, or turn plain requests away
    if (!status.is_success() || text.len() < 500) && body.contains("<script") {
        if let Ok(dom) = render_dom_headless(address.as_str(), cancel).await {
            let rendered = html_to_text(&dom, Some(&address));
            if rendered.len() > text.len() {
                return Ok(("headless browser".into(), rendered));
            }
        }
    }
    Ok((format!("HTTP {status}"), text))
}

/// How much of a page is handed over at once.
const PAGE_PART: usize = 10_000;

/// Where a tool was asked to start reading.
fn offset_of(args: &Value) -> usize {
    args.get("offset")
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()))
        .unwrap_or(0) as usize
}

/// The part of a long text that starts at `offset`, ending between lines where
/// it can, and saying how to read on.
fn page_part(text: &str, offset: usize, tool: &str) -> String {
    let total = text.len();
    if offset > 0 && offset >= total {
        return format!("[Nothing at offset {offset}: the page ends at {total}.]");
    }
    let mut start = offset;
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (start + PAGE_PART).min(total);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if end < total {
        if let Some(line) = text[start..end].rfind('\n') {
            if line > PAGE_PART / 2 {
                end = start + line + 1;
            }
        }
    }
    if start == 0 && end == total {
        return text.to_string();
    }
    let next = if end < total {
        format!("Call {tool} again with offset {end} to read on.")
    } else {
        "This is the end of the page.".into()
    };
    format!(
        "{}\n\n[Showing {start} to {end} of {total}. {next}]",
        &text[start..end]
    )
}

/// A page's words, laid out as it reads: a line for each block, headings and
/// list items marked, and links kept as `[words](address)` to be followed.
fn html_to_text(html: &str, base: Option<&reqwest::Url>) -> String {
    let cleaned = strip_html_blocks(html, &["script", "style", "noscript", "svg", "template"]);
    let mut out = String::new();
    // Where the words of the open link begin, and where it goes
    let mut link: Option<(usize, String)> = None;
    let mut preformatted = false;
    let mut rest = cleaned.as_str();
    while !rest.is_empty() {
        let at = rest.find('<').unwrap_or(rest.len());
        push_words(&mut out, &rest[..at], preformatted);
        rest = &rest[at..];
        if rest.is_empty() {
            break;
        }
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        // A "<" on its own is just a character
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            push_words(&mut out, "<", preformatted);
            rest = &rest[1..];
            continue;
        }
        let (tag, after) = rest.split_at(tag_length(rest));
        rest = after;
        let closing = tag.starts_with("</");
        let name = tag[if closing { 2 } else { 1 }..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        match name.as_str() {
            "a" if !closing => {
                link = extract_attr(tag, "href")
                    .map(|href| decode_html_entities(href.trim()))
                    .filter(|href| {
                        !href.is_empty()
                            && !href.starts_with('#')
                            && !href.starts_with("javascript:")
                    })
                    .map(|href| (out.len(), resolve_href(base, &href)));
            }
            "a" => {
                if let Some((from, address)) = link.take() {
                    let inside = out.split_off(from);
                    let words = inside.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !words.is_empty() {
                        out.push_str(&format!("[{words}]({address})"));
                        if inside.ends_with(char::is_whitespace) {
                            out.push(' ');
                        }
                    }
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if !closing => {
                let level = usize::from(name.as_bytes()[1] - b'0');
                out.push_str("\n\n");
                out.push_str(&"#".repeat(level));
                out.push(' ');
            }
            "li" if !closing => out.push_str("\n- "),
            "td" | "th" if !closing => push_words(&mut out, " ", false),
            "pre" => {
                preformatted = !closing;
                out.push('\n');
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav"
            | "aside" | "ul" | "ol" | "table" | "tr" | "br" | "hr" | "blockquote" | "form"
            | "figure" | "figcaption" | "dt" | "dd" | "title" | "h1" | "h2" | "h3" | "h4"
            | "h5" | "h6" => out.push('\n'),
            _ => {}
        }
    }

    let mut tidy = String::with_capacity(out.len());
    let mut blank = false;
    for line in out.lines().map(str::trim_end) {
        if line.is_empty() || line == "-" {
            blank = !tidy.is_empty();
            continue;
        }
        if blank {
            tidy.push('\n');
            blank = false;
        }
        tidy.push_str(line);
        tidy.push('\n');
    }
    tidy.trim_end().to_string()
}

/// Adds text from a page, with each run of white space made one space, unless
/// it is set out as it should stay.
fn push_words(out: &mut String, raw: &str, preformatted: bool) {
    let text = decode_html_entities(raw);
    if preformatted {
        out.push_str(&text);
        return;
    }
    for c in text.chars() {
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with([' ', '\n']) {
            out.push(' ');
        }
    }
}

/// How long the tag at the start of `html` is. A ">" inside a quoted value does
/// not end it.
fn tag_length(html: &str) -> usize {
    let mut quote = None;
    let mut before = b' ';
    for (i, b) in html.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'>' => return i + 1,
            None if (b == b'"' || b == b'\'') && before == b'=' => quote = Some(b),
            None => {}
        }
        if !b.is_ascii_whitespace() {
            before = b;
        }
    }
    html.len()
}

/// Upper bound for a fetched page. Prevents a hostile or broken server from
/// exhausting memory while still leaving room for ordinary HTML documents.
const BROWSER_MAX_BYTES: usize = 8 * 1024 * 1024;

async fn read_response_text(resp: reqwest::Response, max: usize) -> Result<String> {
    crate::network::bounded_text(resp, max, "Response").await
}

fn strip_html_tags(input: &str) -> String {
    let cleaned = strip_html_blocks(input, &["script", "style", "noscript", "svg"]);
    let mut out = String::with_capacity(cleaned.len().min(16_384));
    let mut in_tag = false;
    for ch in cleaned.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode_html_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------- Browser Skill Tools (`browse_page`, `submit_form`, `open_url`) ----------

async fn tool_browse_page(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let url = args
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'url' argument"))?
        .trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(anyhow!("Only http:// and https:// URLs are supported."));
    }
    let render_js = args
        .get("render_js")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    require_permission(
        ctx,
        format!("Allow inspecting page {url}?"),
        None,
        false,
        false,
        true,
        cancel,
    )
    .await?;

    let (source_label, html) = if render_js {
        match render_dom_headless(url, cancel).await {
            Ok(dom) if !dom.trim().is_empty() => ("headless browser".to_string(), dom),
            _ => {
                let resp = ctx
                    .state
                    .browser_for(ctx.session_id)
                    .get(url)
                    .timeout(Duration::from_secs(20))
                    .send()
                    .await?;
                let status = resp.status();
                (
                    format!("HTTP {status}"),
                    read_response_text(resp, BROWSER_MAX_BYTES).await?,
                )
            }
        }
    } else {
        let resp = ctx
            .state
            .browser_for(ctx.session_id)
            .get(url)
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        let status = resp.status();
        (
            format!("HTTP {status}"),
            read_response_text(resp, BROWSER_MAX_BYTES).await?,
        )
    };

    let parsed = parse_html_page(url, &html, offset_of(args));
    Ok((source_label, parsed))
}

async fn render_dom_headless(url: &str, cancel: &mut watch::Receiver<bool>) -> Result<String> {
    let browser_bin =
        find_chromium_binary().ok_or_else(|| anyhow!("No Chromium/Edge/Chrome binary found"))?;
    let mut cmd = Command::new(&browser_bin);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--virtual-time-budget=4000",
        "--dump-dom",
        url,
    ])
    .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    crate::os::hide_windows_console(&mut cmd);

    let output = tokio::select! {
        res = tokio::time::timeout(Duration::from_secs(20), cmd.output()) => {
            res.map_err(|_| anyhow!("Headless browser timed out"))??
        }
        _ = cancel.changed() => return Err(anyhow!("Cancelled")),
    };
    if !output.status.success() {
        return Err(anyhow!("Headless browser exited with {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn find_chromium_binary() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let candidates = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    ];
    #[cfg(target_os = "macos")]
    let candidates = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates = [
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/microsoft-edge",
    ];

    for c in candidates {
        let p = PathBuf::from(c);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

async fn tool_submit_form(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let url = args
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'url' argument"))?
        .trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(anyhow!("Only http:// and https:// URLs are supported."));
    }
    let method = args
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("POST")
        .to_ascii_uppercase();
    let content_type = args
        .get("content_type")
        .and_then(Value::as_str)
        .unwrap_or("form");
    let fields = args
        .get("fields")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("Missing 'fields' object"))?;
    let form_page = args
        .get("form_page")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|page| !page.is_empty());
    let target = reqwest::Url::parse(url)?;
    let is_json = content_type.eq_ignore_ascii_case("json");

    // Fetching the page that holds the form lets us carry its hidden fields
    // (such as a CSRF token) and send a truthful Referer. Only the hidden inputs
    // of the form that posts to `url` are used, the page must be on the same
    // site as `url` so tokens never go to another site, and every merged field
    // is shown in the permission prompt below. The cookie jar keeps any session
    // cookies the page sets.
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(page) = form_page {
        let page_url = reqwest::Url::parse(page)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .ok_or_else(|| anyhow!("form_page must be an http:// or https:// URL."))?;
        if page_url.origin() != target.origin() {
            return Err(anyhow!(
                "form_page must be on the same site as url ({}). Hidden form fields are never sent to another site.",
                target.origin().ascii_serialization()
            ));
        }
        if !is_json {
            require_permission(
                ctx,
                format!("Allow fetching {page}?"),
                None,
                false,
                false,
                true,
                cancel,
            )
            .await?;
            let resp = ctx
                .state
                .browser_for(ctx.session_id)
                .get(page_url)
                .timeout(Duration::from_secs(20))
                .send()
                .await?;
            let base = resp.url().clone();
            let html = read_response_text(resp, BROWSER_MAX_BYTES).await?;
            pairs = hidden_form_fields(&html, &base, &target);
        }
    }
    for (k, v) in fields {
        let val = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        pairs.retain(|(existing, _)| existing != k);
        pairs.push((k.clone(), val));
    }

    // The prompt shows exactly what will be sent, hidden fields included.
    let shown = if is_json {
        serde_json::to_string(fields).unwrap_or_default()
    } else {
        let map: serde_json::Map<String, Value> = pairs
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        serde_json::to_string(&map).unwrap_or_default()
    };
    let is_external_post = method != "GET";
    require_permission_ext(
        ctx,
        format!("Allow submitting {method} form to {url}?"),
        Some(shown),
        false,
        false,
        true,
        is_external_post,
        cancel,
    )
    .await?;

    let resp = if method == "GET" {
        let mut parsed = reqwest::Url::parse(url)?;
        {
            let mut qp = parsed.query_pairs_mut();
            for (k, v) in &pairs {
                qp.append_pair(k, v);
            }
        }
        let mut req = ctx
            .state
            .browser_for(ctx.session_id)
            .get(parsed)
            .timeout(Duration::from_secs(20));
        if let Some(page) = form_page {
            req = req.header("Referer", page);
        }
        req.send().await?
    } else if content_type.eq_ignore_ascii_case("json") {
        let body = fields
            .iter()
            .fold(serde_json::Map::new(), |mut map, (k, v)| {
                map.insert(k.clone(), v.clone());
                map
            });
        let mut req = ctx
            .state
            .browser_for(ctx.session_id)
            .post(url)
            .json(&Value::Object(body))
            .timeout(Duration::from_secs(20));
        if let Some(page) = form_page {
            req = req.header("Referer", page);
        }
        req.send().await?
    } else {
        let mut encoded = reqwest::Url::parse("http://localhost/")?;
        {
            let mut qp = encoded.query_pairs_mut();
            for (k, v) in &pairs {
                qp.append_pair(k, v);
            }
        }
        let form_body = encoded.query().unwrap_or("").to_string();
        let mut req = ctx
            .state
            .browser_for(ctx.session_id)
            .post(url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form_body)
            .timeout(Duration::from_secs(20));
        if let Some(page) = form_page {
            req = req.header("Referer", page);
        }
        req.send().await?
    };

    let status = resp.status();
    let final_url = resp.url().to_string();
    let body = read_response_text(resp, BROWSER_MAX_BYTES).await?;
    let summary = parse_html_page(&final_url, &body, 0);
    Ok((format!("HTTP {status}"), summary))
}

/// Reads the hidden inputs of the form on the page whose action is `target`, so
/// a form post can carry its CSRF token and other server-issued state. Forms
/// posting elsewhere on the page are ignored. A form without an action posts to
/// the page itself. Provided fields always win over these.
fn hidden_form_fields(
    html: &str,
    base: &reqwest::Url,
    target: &reqwest::Url,
) -> Vec<(String, String)> {
    let same_endpoint = |a: &reqwest::Url, b: &reqwest::Url| {
        a.origin() == b.origin() && a.path().trim_end_matches('/') == b.path().trim_end_matches('/')
    };
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("<form") {
        let start = cursor + rel;
        let Some(tag_end_rel) = lower[start..].find('>') else {
            break;
        };
        let tag_end = start + tag_end_rel;
        let form_close = lower[tag_end..]
            .find("</form>")
            .map(|r| tag_end + r)
            .unwrap_or(html.len());
        cursor = form_close.max(tag_end + 1);
        let action = extract_attr(&html[start..=tag_end], "action")
            .map(|a| decode_html_entities(a.trim()))
            .filter(|a| !a.is_empty());
        let action_url = match action {
            Some(a) => match base.join(&a) {
                Ok(u) => u,
                Err(_) => continue,
            },
            None => base.clone(),
        };
        if !same_endpoint(&action_url, target) {
            continue;
        }
        return hidden_inputs(&html[tag_end + 1..form_close]);
    }
    Vec::new()
}

fn hidden_inputs(form_body: &str) -> Vec<(String, String)> {
    let lower = form_body.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("<input") {
        let start = cursor + rel;
        let Some(end_rel) = lower[start..].find('>') else {
            break;
        };
        let end = start + end_rel;
        let tag = &form_body[start..=end];
        let kind = extract_attr(tag, "type")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if kind == "hidden" {
            if let Some(name) = extract_attr(tag, "name").filter(|name| !name.trim().is_empty()) {
                let value = extract_attr(tag, "value").unwrap_or_default();
                out.push((
                    decode_html_entities(name.trim()),
                    decode_html_entities(&value),
                ));
                if out.len() >= 64 {
                    break;
                }
            }
        }
        cursor = end + 1;
    }
    out
}

async fn tool_open_url(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let url = args
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'url' argument"))?
        .trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(anyhow!("Only http:// and https:// URLs are supported."));
    }
    require_permission(
        ctx,
        format!("Open {url} in your default browser?"),
        None,
        false,
        false,
        true,
        cancel,
    )
    .await?;
    crate::os::open_url_in_browser(url).await?;
    Ok((
        "opened".into(),
        format!("Opened {url} in your default browser."),
    ))
}

/// Extracts page title, readable text, top links, and HTML `<form>` definitions
/// so agents can inspect pages and fill/submit forms reliably.
pub fn parse_html_page(base_url: &str, html: &str, offset: usize) -> String {
    let base = reqwest::Url::parse(base_url).ok();
    let text = page_part(&html_to_text(html, base.as_ref()), offset, "browse_page");
    // Later parts are only more of the words
    if offset > 0 {
        return format!("URL: {base_url}\n\nText:\n{text}");
    }
    let title = extract_tag_inner(html, "title").unwrap_or_default();
    let links = extract_links(html, base.as_ref(), 25);
    let forms = extract_forms(html, base.as_ref(), 10);

    let mut out = String::new();
    out.push_str(&format!("URL: {base_url}\n"));
    if !title.is_empty() {
        out.push_str(&format!("Title: {}\n", decode_html_entities(title.trim())));
    }
    if !forms.is_empty() {
        out.push_str("\nForms:\n");
        for (i, form) in forms.iter().enumerate() {
            out.push_str(&format!("  Form #{}: {}\n", i + 1, form));
        }
    }
    if !links.is_empty() {
        out.push_str("\nLinks:\n");
        for (label, href) in &links {
            out.push_str(&format!("  - [{label}]({href})\n"));
        }
    }
    out.push_str("\nText:\n");
    out.push_str(&text);
    out
}

/// Single-pass O(N) removal of `<script>`, `<style>`, `<noscript>`, `<svg>` blocks
/// without quadratic full-document `to_ascii_lowercase` + `replace_range` loops.
fn strip_html_blocks(html: &str, tags: &[&str]) -> String {
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len());
    let mut i = 0;
    let mut last_kept = 0;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            let mut matched_tag: Option<&str> = None;
            for &tag in tags {
                let t = tag.as_bytes();
                let after = i + 1 + t.len();
                if after <= bytes.len()
                    && bytes[i + 1..after].eq_ignore_ascii_case(t)
                    && bytes
                        .get(after)
                        .is_none_or(|&b| !b.is_ascii_alphanumeric() && b != b'-' && b != b'_')
                {
                    matched_tag = Some(tag);
                    break;
                }
            }
            if let Some(tag) = matched_tag {
                out.push_str(&html[last_kept..i]);
                out.push(' ');
                let close_len = 2 + tag.len() + 1; // </tag>
                let t = tag.as_bytes();
                let mut j = i + 1 + t.len();
                let mut end = bytes.len();
                while j + close_len <= bytes.len() {
                    if bytes[j] == b'<'
                        && bytes[j + 1] == b'/'
                        && bytes[j + 2..j + 2 + t.len()].eq_ignore_ascii_case(t)
                        && bytes[j + 2 + t.len()] == b'>'
                    {
                        end = j + close_len;
                        break;
                    }
                    j += 1;
                }
                i = end;
                last_kept = end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&html[last_kept..]);
    out
}

fn extract_tag_inner(html: &str, tag: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start = lower.find(&open)?;
    let content_start = lower[start..].find('>')? + start + 1;
    let end = lower[content_start..].find(&close)? + content_start;
    Some(html[content_start..end].to_string())
}

fn extract_attr(tag_str: &str, attr: &str) -> Option<String> {
    let lower = tag_str.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let mut search_from = 0;
    while let Some(pos) = lower[search_from..].find(&needle) {
        let abs = search_from + pos;
        let prev_ok = abs == 0 || !tag_str.as_bytes()[abs - 1].is_ascii_alphanumeric();
        if !prev_ok {
            search_from = abs + needle.len();
            continue;
        }
        let rest = &tag_str[abs + needle.len()..];
        let trimmed = rest.trim_start();
        if let Some(q) = trimmed.chars().next() {
            if q == '"' || q == '\'' {
                let inner = &trimmed[1..];
                if let Some(end) = inner.find(q) {
                    return Some(decode_html_entities(&inner[..end]));
                }
            } else {
                let end = trimmed
                    .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                    .unwrap_or(trimmed.len());
                return Some(decode_html_entities(&trimmed[..end]));
            }
        }
        break;
    }
    None
}

fn resolve_href(base: Option<&reqwest::Url>, href: &str) -> String {
    let trimmed = href.trim();
    if let Some(b) = base {
        if let Ok(joined) = b.join(trimmed) {
            return joined.to_string();
        }
    }
    trimmed.to_string()
}

fn extract_links(html: &str, base: Option<&reqwest::Url>, limit: usize) -> Vec<(String, String)> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut cursor = 0;
    while out.len() < limit {
        let Some(rel) = lower[cursor..].find("<a ") else {
            break;
        };
        let start = cursor + rel;
        let Some(tag_end_rel) = lower[start..].find('>') else {
            break;
        };
        let tag_end = start + tag_end_rel;
        let close_rel = lower[tag_end..].find("</a>").unwrap_or(0);
        let tag_str = &html[start..=tag_end];
        let inner = if close_rel > 0 {
            strip_html_tags(&html[tag_end + 1..tag_end + close_rel])
        } else {
            String::new()
        };
        if let Some(href) = extract_attr(tag_str, "href") {
            if !href.is_empty() && !href.starts_with('#') && !href.starts_with("javascript:") {
                let resolved = resolve_href(base, &href);
                let label = if inner.is_empty() {
                    resolved.clone()
                } else {
                    truncate_str(&inner, 80)
                };
                if !out.iter().any(|(_, u)| u == &resolved) {
                    out.push((label, resolved));
                }
            }
        }
        cursor = tag_end + 1;
    }
    out
}

fn extract_forms(html: &str, base: Option<&reqwest::Url>, limit: usize) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut cursor = 0;
    while out.len() < limit {
        let Some(rel) = lower[cursor..].find("<form") else {
            break;
        };
        let start = cursor + rel;
        let Some(tag_end_rel) = lower[start..].find('>') else {
            break;
        };
        let tag_end = start + tag_end_rel;
        let form_close = lower[tag_end..]
            .find("</form>")
            .map(|r| tag_end + r)
            .unwrap_or_else(|| html.len().min(tag_end + 8192));
        let open_tag = &html[start..=tag_end];
        let action = extract_attr(open_tag, "action")
            .map(|a| resolve_href(base, &a))
            .unwrap_or_else(|| base.map(|b| b.to_string()).unwrap_or_default());
        let method = extract_attr(open_tag, "method")
            .unwrap_or_else(|| "GET".into())
            .to_ascii_uppercase();

        let body = &html[tag_end + 1..form_close];
        let body_lower = body.to_ascii_lowercase();
        let mut fields = Vec::new();
        for tag_name in ["<input", "<textarea", "<select"] {
            let mut fc = 0;
            while let Some(r) = body_lower[fc..].find(tag_name) {
                let fs = fc + r;
                let Some(fe_rel) = body_lower[fs..].find('>') else {
                    break;
                };
                let ftag = &body[fs..=fs + fe_rel];
                if let Some(name) = extract_attr(ftag, "name") {
                    let kind = extract_attr(ftag, "type")
                        .unwrap_or_else(|| tag_name.trim_start_matches('<').to_string());
                    let ph = extract_attr(ftag, "placeholder")
                        .map(|p| format!(" placeholder=\"{p}\""))
                        .unwrap_or_default();
                    fields.push(format!("{name} ({kind}{ph})"));
                }
                fc = fs + fe_rel + 1;
            }
        }
        out.push(format!(
            "{method} {action} · fields: [{}]",
            fields.join(", ")
        ));
        cursor = form_close + 1;
    }
    out
}

/// Single-pass HTML entity decoder (avoids 7 chained full-string `.replace()` allocations).
fn decode_html_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let matched = [
            ("&amp;", "&"),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&quot;", "\""),
            ("&#39;", "'"),
            ("&apos;", "'"),
            ("&nbsp;", " "),
        ]
        .iter()
        .find_map(|&(pat, repl)| rest.strip_prefix(pat).map(|after| (repl, after)));
        if let Some((repl, after)) = matched {
            out.push_str(repl);
            rest = after;
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

// ---------- Messages Skill Tool (`send_message_update`) ----------

async fn tool_send_message_update(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    let title = args
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Nil Agent update")
        .trim();
    let message = args
        .get("message")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'message' argument"))?
        .trim();
    if message.is_empty() {
        return Err(anyhow!("Message body cannot be empty."));
    }

    let cfg = ctx.state.settings().messaging;
    let is_external = cfg.provider != MessagingProvider::Desktop;
    if is_external {
        require_permission_ext(
            ctx,
            format!("Allow sending an external message via {:?}?", cfg.provider),
            Some(format!("{title}: {}", truncate_str(message, 120))),
            false,
            false,
            false,
            true,
            cancel,
        )
        .await?;
    }

    let detail = deliver_message_update(ctx.state.http(), &cfg, title, message).await?;
    ctx.state.emit(BackendEvent::Notice {
        message: format!("{title}: {}", truncate_str(message, 100)),
        fault: false,
    });
    Ok((detail.clone(), format!("Delivered update ({detail}).")))
}

/// Delivers a real message update via Desktop notification, Slack, Discord, Telegram, or Custom Webhook.
/// Shared by the `send_message_update` tool and `commands::test_messaging`.
pub async fn deliver_message_update(
    http: &reqwest::Client,
    cfg: &MessagingConfig,
    title: &str,
    message: &str,
) -> Result<String> {
    match cfg.provider {
        MessagingProvider::Desktop => {
            crate::os::send_desktop_notification_async(title, message).await?;
            Ok("desktop notification".into())
        }
        MessagingProvider::Slack => {
            let url = cfg.webhook_url.trim();
            if url.is_empty() {
                return Err(anyhow!(
                    "Configure your Slack Incoming Webhook URL in Settings → Tools & MCP."
                ));
            }
            let resp = http
                .post(url)
                .json(&json!({ "text": format!("*{title}*\n{message}") }))
                .timeout(Duration::from_secs(15))
                .send()
                .await
                .map_err(reqwest::Error::without_url)?;
            if !resp.status().is_success() {
                return Err(anyhow!("Slack webhook returned HTTP {}", resp.status()));
            }
            Ok("Slack".into())
        }
        MessagingProvider::Discord => {
            let url = cfg.webhook_url.trim();
            if url.is_empty() {
                return Err(anyhow!(
                    "Configure your Discord Webhook URL in Settings → Tools & MCP."
                ));
            }
            let resp = http
                .post(url)
                .json(&json!({ "content": format!("**{title}**\n{message}") }))
                .timeout(Duration::from_secs(15))
                .send()
                .await
                .map_err(reqwest::Error::without_url)?;
            if !resp.status().is_success() {
                return Err(anyhow!("Discord webhook returned HTTP {}", resp.status()));
            }
            Ok("Discord".into())
        }
        MessagingProvider::Telegram => {
            let token = cfg.bot_token.trim();
            let chat_id = cfg.chat_id.trim();
            if token.is_empty() || chat_id.is_empty() {
                return Err(anyhow!(
                    "Configure your Telegram bot token and chat ID in Settings → Tools & MCP."
                ));
            }
            let url = format!("https://api.telegram.org/bot{token}/sendMessage");
            let resp = http
                .post(url)
                .json(&json!({
                    "chat_id": chat_id,
                    "text": format!("{title}\n\n{message}")
                }))
                .timeout(Duration::from_secs(15))
                .send()
                .await
                .map_err(reqwest::Error::without_url)?;
            if !resp.status().is_success() {
                return Err(anyhow!("Telegram API returned HTTP {}", resp.status()));
            }
            Ok("Telegram".into())
        }
        MessagingProvider::Webhook => {
            let url = cfg.webhook_url.trim();
            if url.is_empty() {
                return Err(anyhow!(
                    "Configure your Webhook URL in Settings → Tools & MCP."
                ));
            }
            let resp = http
                .post(url)
                .json(&json!({
                    "source": "nil-agent",
                    "title": title,
                    "message": message
                }))
                .timeout(Duration::from_secs(15))
                .send()
                .await
                .map_err(reqwest::Error::without_url)?;
            if !resp.status().is_success() {
                return Err(anyhow!("Webhook returned HTTP {}", resp.status()));
            }
            Ok("Webhook".into())
        }
    }
}

// ---------- Schedules Skill Tools (`list_schedules`, `create_schedule`, `toggle_schedule`) ----------

fn tool_list_schedules(ctx: &ToolContext) -> Result<(String, String)> {
    let guard = ctx.state.data.lock().expect("state mutex poisoned");
    let bot_id = ctx.bot_id;
    let items: Vec<String> = guard
        .bootstrap
        .routines
        .iter()
        .filter(|r| bot_id.is_none_or(|bid| r.bot == bid))
        .map(|r| {
            let status = if r.on { "on" } else { "paused" };
            format!(
                "- #{id} [{status}] {name} | cron `{cron}` ({when}) | next: {next}\n  Task: {about}",
                id = r.id,
                name = r.name,
                cron = r.cron,
                when = r.when,
                next = r.next,
                about = r.about
            )
        })
        .collect();
    if items.is_empty() {
        Ok(("0 schedules".into(), "No schedules configured yet.".into()))
    } else {
        Ok((format!("{} schedules", items.len()), items.join("\n")))
    }
}

fn tool_create_schedule(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let bot_id = ctx
        .bot_id
        .ok_or_else(|| anyhow!("Schedules can only be created inside a bot session."))?;
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'name' argument"))?
        .trim()
        .to_string();
    let cron = args
        .get("cron")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'cron' argument"))?
        .trim()
        .to_string();
    let instructions = args
        .get("instructions")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'instructions' argument"))?
        .trim()
        .to_string();
    if name.is_empty() || instructions.is_empty() {
        return Err(anyhow!("Schedule name and instructions cannot be empty."));
    }
    if !scheduler::is_valid_cron(&cron) {
        return Err(anyhow!(
            "Invalid 5-field cron expression `{cron}`. Expected: minute hour day month weekday."
        ));
    }
    let when = args
        .get("when")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Cron {cron}"));

    let id = ctx.state.next_id();
    let next = scheduler::describe_next_run(&cron, chrono::Local::now());
    let routines = {
        let mut guard = ctx.state.data.lock().expect("state mutex poisoned");
        guard.bootstrap.routines.push(RoutineDto {
            id,
            bot: bot_id,
            name: name.clone(),
            cron: cron.clone(),
            when,
            about: instructions,
            next: next.clone(),
            on: true,
            ran_in: None,
            last_run: None,
            last_error: None,
        });
        guard.bootstrap.routines.clone()
    };
    ctx.state.save();
    ctx.state.emit(BackendEvent::RoutinesUpdated { routines });
    Ok((
        format!("id {id}"),
        format!("Created schedule #{id} '{name}' (`{cron}`). Next run: {next}."),
    ))
}

fn tool_toggle_schedule(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let schedule_id = args
        .get("schedule_id")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow!("Missing 'schedule_id' argument"))? as u32;
    let enabled = args
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| anyhow!("Missing 'enabled' boolean argument"))?;

    let (name, routines) = {
        let mut guard = ctx.state.data.lock().expect("state mutex poisoned");
        let routine = guard
            .bootstrap
            .routines
            .iter_mut()
            .find(|r| r.id == schedule_id && ctx.bot_id.is_none_or(|bid| r.bot == bid))
            .ok_or_else(|| anyhow!("Schedule #{schedule_id} not found for this bot."))?;
        routine.on = enabled;
        let n = routine.name.clone();
        (n, guard.bootstrap.routines.clone())
    };
    ctx.state.save();
    ctx.state.emit(BackendEvent::RoutinesUpdated { routines });
    let state_word = if enabled { "enabled" } else { "paused" };
    Ok((
        state_word.into(),
        format!("Schedule #{schedule_id} '{name}' is now {state_word}."),
    ))
}

fn tool_update_plan(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let steps: Vec<PlanStepDto> = args
        .get("steps")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    Some(PlanStepDto {
                        title: s.get("title")?.as_str()?.to_string(),
                        state: s.get("state")?.as_str().unwrap_or("next").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    {
        let mut guard = ctx.state.data.lock().expect("state mutex poisoned");
        if let Some(session) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == ctx.session_id)
        {
            session.plan = steps.clone();
        }
    }
    ctx.state.save();
    ctx.state.emit(BackendEvent::PlanUpdated {
        session_id: ctx.session_id,
        steps: steps.clone(),
    });
    Ok((format!("{} steps", steps.len()), "Plan updated.".into()))
}

fn tool_remember_fact(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'text' argument"))?
        .trim()
        .to_string();
    if text.is_empty() {
        return Err(anyhow!("Fact text cannot be empty."));
    }
    let global = args
        .get("global")
        .and_then(Value::as_bool)
        .unwrap_or(ctx.bot_id.is_none());
    if global && !ctx.state.settings().memory.global_memory_enabled {
        return Err(anyhow!(
            "Global memory is switched off in Settings. Save this to the bot's own memory, or turn global memory on first."
        ));
    }
    let target_bot = if global { None } else { ctx.bot_id };
    let source = if global { "Chat" } else { "Conversation" }.to_string();
    let Some(fact) = ctx.state.add_fact(target_bot, text.clone(), source.clone()) else {
        return Ok((
            "already known".into(),
            "That is already in memory, so nothing new was saved.".into(),
        ));
    };
    ctx.state.emit(BackendEvent::FactRemembered {
        session_id: ctx.session_id,
        bot_id: target_bot,
        text,
        source,
    });
    Ok((
        format!("id {}", fact.id),
        format!("Remembered: {}", fact.text),
    ))
}

fn tool_search_history(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'query' argument"))?
        .trim();
    if query.is_empty() {
        return Err(anyhow!("Search query cannot be empty."));
    }
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(10)
        .clamp(1, 25) as usize;

    let guard = ctx.state.data.lock().expect("state mutex poisoned");
    let session = guard
        .bootstrap
        .sessions
        .iter()
        .find(|s| s.id == ctx.session_id)
        .ok_or_else(|| anyhow!("Session not found"))?;
    let hits = search_session_entries(&session.entries, &guard.bootstrap.bots, query, limit);
    if hits.is_empty() {
        Ok((
            "0 matches".into(),
            format!("No earlier messages matched “{query}”."),
        ))
    } else {
        Ok((format!("{} matches", hits.len()), hits.join("\n")))
    }
}

fn tool_read_history(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let start_index = args
        .get("start_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(12)
        .clamp(1, 30) as usize;

    let guard = ctx.state.data.lock().expect("state mutex poisoned");
    let session = guard
        .bootstrap
        .sessions
        .iter()
        .find(|s| s.id == ctx.session_id)
        .ok_or_else(|| anyhow!("Session not found"))?;
    let (header, lines) =
        read_session_entries_slice(&session.entries, &guard.bootstrap.bots, start_index, limit);
    if lines.is_empty() {
        Ok(("empty".into(), "No earlier messages in that range.".into()))
    } else {
        Ok((
            format!("{} messages", lines.len()),
            format!("{header}\n{}", lines.join("\n")),
        ))
    }
}

fn format_history_entry<'a>(
    idx: usize,
    entry: &'a EntryDto,
    bots: &[crate::protocol::BotDto],
) -> Option<(String, Cow<'a, str>)> {
    let bot_label = |id: Option<u32>| -> String {
        id.and_then(|bid| bots.iter().find(|b| b.id == bid).map(|b| b.name.clone()))
            .unwrap_or_else(|| "Assistant".into())
    };
    let when = entry.at.as_deref().unwrap_or("-");
    match &entry.body {
        EntryKindDto::Said { text, files } => {
            let mut body = Cow::Borrowed(text.as_str());
            if !files.is_empty() {
                let body = body.to_mut();
                if !body.is_empty() {
                    body.push(' ');
                }
                body.push_str(&format!("[files: {}]", files.join(", ")));
            }
            Some((format!("[#{idx} | {when} | You]"), body))
        }
        EntryKindDto::Reply { text } => Some((
            format!("[#{idx} | {when} | {}]", bot_label(entry.from)),
            Cow::Borrowed(text),
        )),
        EntryKindDto::Change { file, reverted, .. } => {
            let status = if *reverted { "reverted" } else { "changed" };
            Some((
                format!("[#{idx} | {when} | File]"),
                Cow::Owned(format!("{status} {file}")),
            ))
        }
        EntryKindDto::Routine { name } => {
            Some((format!("[#{idx} | {when} | Schedule]"), Cow::Borrowed(name)))
        }
        EntryKindDto::Note { text } if !text.starts_with("Compacted summary:") => {
            Some((format!("[#{idx} | {when} | Note]"), Cow::Borrowed(text)))
        }
        _ => None,
    }
}

pub fn search_session_entries(
    entries: &[Arc<EntryDto>],
    bots: &[crate::protocol::BotDto],
    query: &str,
    limit: usize,
) -> Vec<String> {
    let needle = query.to_ascii_lowercase();
    let is_ascii = needle.is_ascii();
    let mut hits = Vec::new();
    // Search newest-to-oldest so the most relevant recent archived context appears first
    for (idx, entry) in entries.iter().enumerate().rev() {
        let raw_text: Option<&str> = match &entry.body {
            EntryKindDto::Said { text, .. } if !text.trim().is_empty() => Some(text.as_str()),
            EntryKindDto::Reply { text } if !text.trim().is_empty() => Some(text.as_str()),
            EntryKindDto::Routine { name } => Some(name.as_str()),
            EntryKindDto::Note { text } if !text.starts_with("Compacted summary:") => {
                Some(text.as_str())
            }
            _ => None,
        };
        let Some(raw) = raw_text else {
            continue;
        };
        let matched = if is_ascii {
            contains_ascii_icase(raw, &needle)
        } else {
            raw.to_lowercase().contains(&needle)
        };
        if !matched {
            continue;
        }
        if let Some((prefix, body)) = format_history_entry(idx, entry, bots) {
            // Newline and space are both one byte: trim before normalizing.
            let one_line = truncate_str(&body, 200).replace('\n', " ");
            hits.push(format!("{prefix} {one_line}"));
            if hits.len() >= limit {
                break;
            }
        }
    }
    hits
}

pub fn read_session_entries_slice(
    entries: &[Arc<EntryDto>],
    bots: &[crate::protocol::BotDto],
    start_index: Option<usize>,
    limit: usize,
) -> (String, Vec<String>) {
    let total = entries.len();
    let (start, end) = match start_index {
        Some(idx) => {
            let s = idx.min(total);
            (s, (s + limit).min(total))
        }
        None => {
            // Default: read strictly BEFORE the latest compaction checkpoint so we never
            // redundantly return active turns that are already in the model's context.
            let checkpoint = entries
                .iter()
                .rposition(|e| matches!(&e.body, EntryKindDto::Note { text } if text.starts_with("Compacted summary:")))
                .unwrap_or(total);
            (checkpoint.saturating_sub(limit), checkpoint)
        }
    };
    let mut out = Vec::new();
    for (idx, entry) in entries.iter().enumerate().take(end).skip(start) {
        if let Some((prefix, body)) = format_history_entry(idx, entry, bots) {
            out.push(format!("{prefix} {}", truncate_str(&body, 600)));
        }
    }
    (
        format!("[Conversation history: entries {start}..{end} of {total}]"),
        out,
    )
}

fn tool_handoff_to_bot(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let target_name = args
        .get("bot_name")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'bot_name' argument"))?
        .trim();
    let message = args
        .get("message")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'message' argument"))?
        .trim()
        .to_string();
    if message.is_empty() {
        return Err(anyhow!("Handoff message cannot be empty."));
    }

    let (sender_id, sender_name, target_id, target_exact_name, target_session) = {
        let guard = ctx.state.data.lock().expect("state mutex poisoned");
        let sender_id = ctx
            .bot_id
            .or(guard.bootstrap.primary_bot)
            .ok_or_else(|| anyhow!("No active bot identity for handoff."))?;
        let sender_name = guard
            .bootstrap
            .bots
            .iter()
            .find(|b| b.id == sender_id)
            .map(|b| b.name.clone())
            .unwrap_or_else(|| "Teammate".into());
        let target = guard
            .bootstrap
            .bots
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(target_name))
            .ok_or_else(|| {
                let names: Vec<&str> = guard
                    .bootstrap
                    .bots
                    .iter()
                    .filter(|b| b.id != sender_id)
                    .map(|b| b.name.as_str())
                    .collect();
                anyhow!(
                    "No teammate bot named '{target_name}'. Available teammates: {}",
                    if names.is_empty() {
                        "none".into()
                    } else {
                        names.join(", ")
                    }
                )
            })?;
        if target.id == sender_id {
            return Err(anyhow!("Cannot hand off to yourself."));
        }
        (
            sender_id,
            sender_name,
            target.id,
            target.name.clone(),
            target.session,
        )
    };

    let job = crate::state::BackgroundJob {
        id: ctx.state.next_id(),
        label: format!("Handoff from {sender_name}"),
        kind: crate::state::BackgroundJobKind::Handoff {
            from_bot: sender_id,
            target_bot: target_id,
            message: message.clone(),
        },
    };

    let queued = crate::agent::dispatch_background_job(ctx.state.clone(), target_session, job);
    ctx.state.record_work_log(
        Some(sender_id),
        format!("Handed off work to {target_exact_name}"),
    );

    if queued {
        Ok((
            format!("queued for {target_exact_name}"),
            format!(
                "{target_exact_name} is currently busy with the user; your handoff was queued behind their turn."
            ),
        ))
    } else {
        Ok((
            format!("sent to {target_exact_name}"),
            format!("Handed off task to {target_exact_name}; it has started working on it."),
        ))
    }
}

async fn tool_spawn_subagent(
    ctx: &ToolContext,
    args: &Value,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(String, String)> {
    if !ctx.allow_subagents {
        return Err(anyhow!(
            "Subagents cannot recursively spawn other subagents."
        ));
    }
    let settings = ctx.state.settings();
    if !settings.subagents.enabled {
        return Err(anyhow!("Subagents are disabled in Settings → Automation."));
    }
    let active_count = ctx
        .state
        .subagents
        .lock()
        .expect("subagents mutex poisoned")
        .len();
    if active_count >= settings.subagents.max_concurrent.max(1) as usize {
        return Err(anyhow!(
            "Maximum concurrent subagents ({}) already running.",
            settings.subagents.max_concurrent
        ));
    }

    let role = args
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or("Worker")
        .to_string();
    let prompt = args
        .get("prompt")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'prompt' argument"))?
        .to_string();

    let summary = Box::pin(crate::agent::run_subagent(
        ctx.state.clone(),
        ctx.session_id,
        ctx.bot_id,
        role.clone(),
        prompt,
        cancel,
    ))
    .await?;

    Ok((format!("completed · {role}"), summary))
}

async fn tool_mcp(ctx: &ToolContext, name: &str, args: Value) -> Result<(String, String)> {
    let remote = ctx
        .mcp_tools
        .iter()
        .find(|t| t.exposed_name == name)
        .ok_or_else(|| anyhow!("Unknown tool `{name}`"))?;
    let server = ctx
        .state
        .settings()
        .mcp_servers
        .into_iter()
        .find(|s| s.id == remote.server_id)
        .ok_or_else(|| anyhow!("MCP server `{}` not found", remote.server_id))?;
    let out = mcp::call_server_tool(&ctx.state, &server, &remote.tool_name, args).await?;
    Ok((format!("MCP · {}", server.name), out))
}

/// DeepSeek Harness (`TextRetainer`) & OpenCode–style head+tail output retention:
/// keeps the beginning AND end of oversized tool outputs (where errors and summaries live),
/// optionally spilling the full raw output to disk so the agent can inspect any slice on demand.
pub fn retain_head_tail(
    output: &str,
    max_bytes: usize,
    head_bytes: usize,
    tail_bytes: usize,
    spill: Option<(&Path, u32)>,
) -> String {
    if output.len() <= max_bytes {
        return output.to_string();
    }

    let mut head_end = head_bytes.min(output.len());
    while head_end > 0 && !output.is_char_boundary(head_end) {
        head_end -= 1;
    }
    if let Some(nl) = output[..head_end].rfind('\n') {
        if nl > head_end / 2 {
            head_end = nl;
        }
    }

    let mut tail_start = output.len().saturating_sub(tail_bytes);
    while tail_start < output.len() && !output.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    if tail_start <= head_end {
        return output.to_string();
    }
    if let Some(nl) = output[tail_start..].find('\n') {
        let candidate = tail_start + nl + 1;
        if candidate < output.len() {
            tail_start = candidate;
        }
    }

    let omitted = &output[head_end..tail_start];
    let omitted_bytes = omitted.len();
    let omitted_lines = omitted.lines().count();

    let spill_note = spill
        .and_then(|(dir, id)| {
            crate::os::create_private_dir(dir).ok()?;
            let path = dir.join(format!("tool-{id}.txt"));
            crate::os::atomic_write(&path, output.as_bytes()).ok()?;
            Some(format!("; full output saved to {}", path.display()))
        })
        .unwrap_or_default();

    format!(
        "{}\n\n[... omitted {omitted_lines} lines / {omitted_bytes} bytes{spill_note} ...]\n\n{}",
        output[..head_end].trim_end(),
        output[tail_start..].trim_start()
    )
}

pub fn truncate_str(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharing_the_schema_does_not_share_the_selected_tools() {
        let mut settings = AppSettings::default();
        settings.subagents.enabled = true;
        settings.memory.global_memory_enabled = false;
        let mut skills = EnabledSkills {
            files: true,
            terminal: false,
            web_search: false,
            browser: false,
            messages: false,
            schedules: false,
        };
        let full = builtin_tool_definitions(&settings, &skills, true, true);
        let file = full.iter().find(|t| t.name == "read_file").unwrap();
        skills.files = false;
        let limited = builtin_tool_definitions(&settings, &skills, false, false);
        for name in ["read_file", "search_history", "spawn_subagent"] {
            assert!(full.iter().any(|t| t.name == name));
            assert!(!limited.iter().any(|t| t.name == name));
        }
        skills.files = true;
        let later = builtin_tool_definitions(&settings, &skills, false, false);
        let again = later.iter().find(|t| t.name == "read_file").unwrap();
        assert!(Arc::ptr_eq(&file.parameters, &again.parameters));
        assert_eq!(serde_json::to_value(file).unwrap()["parameters"]["type"], "object");
    }

    #[test]
    fn simple_diff_extracts_changed_lines() {
        let old = "a\nb\nc\nd";
        let new = "a\nB\nC\nd";
        let (rem, add) = compute_simple_diff(old, new);
        assert_eq!(rem, vec!["b", "c"]);
        assert_eq!(add, vec!["B", "C"]);
    }

    #[test]
    fn diff_handles_empty_edges_repeated_lines_and_truncated_previews() {
        let samples = [
            "", "\n", "\r", "\r\n", "a", "a\n", "a\r\n", "b\n", "b\na\n",
            "a\nb\n", "a\na\nb\n", "a\nb\nb\n", "a\n\nb\n", "你好\nb\n",
        ];
        for old in samples {
            for new in samples {
                // Independent indexed reference for the original prefix/suffix semantics.
                let a: Vec<_> = old.lines().collect();
                let b: Vec<_> = new.lines().collect();
                let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
                let suffix = a[start..].iter().rev().zip(b[start..].iter().rev())
                    .take_while(|(x, y)| x == y).count();
                let (removed, added) = compute_simple_diff(old, new);
                assert_eq!(removed, a[start..a.len() - suffix], "{old:?} -> {new:?}");
                assert_eq!(added, b[start..b.len() - suffix], "{old:?} -> {new:?}");
            }
        }
        let long = (0..100).map(|i| format!("{i}\n")).collect::<String>();
        let (_, added) = compute_simple_diff("", &long);
        assert_eq!(added.len(), 16);
        assert_eq!(added[15], "15");
    }

    #[test]
    fn diff_fast_path_preserves_line_endings_unicode_and_prefix_precedence() {
        // Keep the indexed definition independent of chunk alignment and utf8.
        let prefix = "café 猫\r\n".repeat(80);
        let suffix = "😀\nλ\r\n".repeat(80);
        for offset in [0, 1, 254, 255, 256, 257, 511] {
            let pad = "x".repeat(offset);
            for (from, to) in [
                ("α", "β"),
                ("x\n", ""),
                ("", "x\r\n"),
                ("a\r\na\nb\n", "a\na\na\nb\n"),
                ("a\r\n", "a\n"),
                ("a\n\r", "a\r\n"),
                ("\n", "\n"),
            ] {
                let old = format!("{prefix}{pad}{from}{suffix}");
                let new = format!("{prefix}{pad}{to}{suffix}");
                let a: Vec<_> = old.lines().collect();
                let b: Vec<_> = new.lines().collect();
                let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
                let end = a[start..]
                    .iter()
                    .rev()
                    .zip(b[start..].iter().rev())
                    .take_while(|(x, y)| x == y)
                    .count();
                let (removed, added) = compute_simple_diff(&old, &new);
                assert_eq!(removed, a[start..a.len() - end]);
                assert_eq!(added, b[start..b.len() - end]);
            }
        }
    }

    #[test]
    fn head_tail_retention_preserves_beginning_and_errors_at_end() {
        let mut big = String::from("HEADER_START\n");
        for i in 0..400 {
            big.push_str(&format!(
                "noise line {i}: compiling intermediate module...\n"
            ));
        }
        big.push_str("FINAL_ERROR: test_auth failed at line 42\n");

        let retained = retain_head_tail(&big, 1024, 300, 300, None);
        assert!(retained.contains("HEADER_START"));
        assert!(retained.contains("FINAL_ERROR: test_auth failed at line 42"));
        assert!(retained.contains("omitted"));
        assert!(retained.len() < big.len() / 5);
    }

    #[test]
    fn bot_history_search_and_slice_recall_pre_compaction_messages() {
        let mk = |id: u32, body: EntryKindDto| Arc::new(EntryDto {
            id,
            body,
            at: Some("Yesterday".into()),
            read: true,
            from: None,
            reactions: vec![],
            reply_to: None,
            edited: false,
        });
        let entries = vec![
            mk(
                1,
                EntryKindDto::Said {
                    text: "Set timeout to 45s in nginx.conf".into(),
                    files: vec![],
                },
            ),
            mk(
                2,
                EntryKindDto::Reply {
                    text: "Updated proxy_read_timeout to 45s.".into(),
                },
            ),
            mk(
                3,
                EntryKindDto::Note {
                    text: "Compacted summary: earlier config work".into(),
                },
            ),
            mk(
                4,
                EntryKindDto::Said {
                    text: "What did we set nginx timeout to?".into(),
                    files: vec![],
                },
            ),
        ];

        let hits = search_session_entries(&entries, &[], "nginx.conf", 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].contains("[#0 | Yesterday | You]"));
        assert!(hits[0].contains("45s"));

        // Default read_history reads right before the checkpoint (entries 0..2)
        let (header, lines) = read_session_entries_slice(&entries, &[], None, 10);
        assert!(header.contains("0..2 of 4"));
        assert_eq!(lines.len(), 2);
        assert!(lines[1].contains("proxy_read_timeout"));

        let long = format!("a\n{}🔎\nsecond line", "x".repeat(197));
        let expected = truncate_str(&long.replace('\n', " "), 200);
        let history = [mk(5, EntryKindDto::Reply { text: long })];
        assert_eq!(
            search_session_entries(&history, &[], "second line", 1),
            [format!("[#0 | Yesterday | Assistant] {expected}")]
        );
    }

    #[test]
    fn pages_keep_their_shape_and_links_as_text() {
        let html = r##"<h2>Setup</h2><!-- <p>hidden</p> --><p>Read the
            <a href="/guide?a=1&amp;b=2" title="x > y">full   guide</a> first, if 2 < 3.</p>
            <ul><li>One</li><li><a href="#top">Two</a></li></ul><pre>a  b
  c</pre><script>var no = 1;</script>"##;
        let base = reqwest::Url::parse("https://nulliance.com/docs/").unwrap();
        assert_eq!(
            html_to_text(html, Some(&base)),
            "## Setup\n\nRead the [full guide](https://nulliance.com/guide?a=1&b=2) first, if 2 < 3.\n\n- One\n- Two\n\na  b\n  c"
        );
    }

    #[test]
    fn a_long_page_can_be_read_to_the_end_in_parts() {
        let page: String = (0..3_000).map(|n| format!("line {n} é\n")).collect();
        let (mut offset, mut read, mut parts) = (0, String::new(), 0);
        loop {
            let part = page_part(&page, offset, "fetch_url");
            let (words, note) = part.rsplit_once("\n\n[Showing ").unwrap();
            read.push_str(words);
            parts += 1;
            match note.split_once("with offset ") {
                Some((_, next)) => offset = next.split(' ').next().unwrap().parse().unwrap(),
                None => break,
            }
        }
        assert_eq!(read, page);
        assert!(parts > 2);
        assert_eq!(page_part("short", 0, "fetch_url"), "short");
        assert!(page_part("short", 99, "fetch_url").starts_with("[Nothing"));
    }

    #[test]
    fn html_parser_extracts_title_forms_links_and_strips_scripts() {
        let html = r#"<html><head><title>Nulliance &amp; Docs</title><style>body{color:red}</style></head>
            <body><script>var secret = 1;</script>
            <h1>Welcome</h1>
            <a href="/guide">Read guide</a>
            <form action="/submit" method="post">
              <input type="text" name="email" placeholder="you@nulliance.com" />
              <textarea name="notes"></textarea>
            </form></body></html>"#;
        let parsed = parse_html_page("https://nulliance.com/start", html, 0);
        assert!(parsed.contains("Title: Nulliance & Docs"));
        assert!(parsed.contains("POST https://nulliance.com/submit"));
        assert!(parsed.contains("email (text placeholder=\"you@nulliance.com\")"));
        assert!(parsed.contains("notes (textarea)"));
        assert!(parsed.contains("[Read guide](https://nulliance.com/guide)"));
        assert!(parsed.contains("Welcome"));
        assert!(!parsed.contains("var secret"));
        assert!(!parsed.contains("color:red"));
    }

    #[test]
    fn subagent_without_inherited_permissions_always_requires_approval() {
        let state = AppState::load();
        {
            let mut guard = state.data.lock().unwrap();
            guard.bootstrap.settings.permissions.edit_freely = true;
            guard.bootstrap.settings.permissions.run_freely = true;
            guard.bootstrap.settings.permissions.web_freely = true;
            guard.bootstrap.settings.permissions.external_freely = true;
        }
        assert_eq!(
            session_permissions(&state, None, true),
            (true, true, true, true)
        );
        assert_eq!(
            session_permissions(&state, None, false),
            (false, false, false, false)
        );
    }

    #[test]
    fn parallel_and_tinyfish_parsers_and_mcp_sse_extract_clean_results() {
        let parallel_json = json!({
            "results": [{
                "title": "Parallel Docs",
                "url": "https://docs.parallel.ai",
                "excerpts": ["Keyless web search for agents.", "Fast ranked citations."]
            }]
        });
        let p_items = format_parallel_results(&parallel_json);
        assert_eq!(p_items.len(), 1);
        assert!(p_items[0].contains("Parallel Docs"));
        assert!(p_items[0].contains("Keyless web search"));

        let tinyfish_json = json!({
            "results": [{
                "position": 1,
                "title": "TinyFish Search",
                "url": "https://tinyfish.ai",
                "snippet": "Full-browser search and markdown extraction."
            }]
        });
        let tf_items = format_tinyfish_results(&tinyfish_json);
        assert_eq!(tf_items.len(), 1);
        assert!(tf_items[0].contains("TinyFish Search"));
        assert!(tf_items[0].contains("Full-browser search"));

        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"hello\"}]}}\n\n";
        let parsed = parse_mcp_http_payload(sse).expect("sse payload");
        assert_eq!(parsed["result"]["content"][0]["text"], "hello");
    }

    #[test]
    fn command_rules_match_whole_words_and_refuse_chains() {
        assert!(blocked_by("format", "format C:"));
        assert!(blocked_by("rm -rf", "cd x && rm -rf ~"));
        assert!(!blocked_by("format", "git log --format=%H"));
        assert!(!blocked_by("sudo", "echo pseudo"));
        assert!(allowed_by("git status", "git status"));
        assert!(allowed_by("git status", "git status --short"));
        assert!(!allowed_by("git status", "git statusx"));
        assert!(!allowed_by("git status", "git status && rm -rf ~"));
        assert!(!allowed_by("cargo test", "cargo test > out.txt"));
        assert!(!allowed_by("git diff", "git diff $(curl evil)"));
    }

    #[test]
    fn hidden_form_fields_are_merged_for_csrf_flows() {
        let html = r#"
            <form method="post" action="/save">
              <input type="hidden" name="csrf_token" value="abc&amp;123" />
              <input type="text" name="email" value="ignored@example.com" />
              <input TYPE='HIDDEN' NAME='return_to' value='/home'>
            </form>
        "#;
        let base = reqwest::Url::parse("https://example.com/profile").unwrap();
        let target = reqwest::Url::parse("https://example.com/save").unwrap();
        let fields = hidden_form_fields(html, &base, &target);
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0], ("csrf_token".into(), "abc&123".into()));
        assert_eq!(fields[1], ("return_to".into(), "/home".into()));
    }

    #[test]
    fn hidden_form_fields_ignore_other_forms_on_the_page() {
        let html = r#"
            <form method="post" action="/logout">
              <input type="hidden" name="_method" value="delete">
            </form>
            <form method="post" action="https://example.com/save/">
              <input type="hidden" name="csrf" value="t1">
            </form>
            <form method="post">
              <input type="hidden" name="self" value="1">
            </form>
        "#;
        let base = reqwest::Url::parse("https://example.com/profile").unwrap();
        let save = reqwest::Url::parse("https://example.com/save").unwrap();
        assert_eq!(
            hidden_form_fields(html, &base, &save),
            vec![("csrf".to_string(), "t1".to_string())]
        );
        assert_eq!(
            hidden_form_fields(html, &base, &base),
            vec![("self".to_string(), "1".to_string())]
        );
        let elsewhere = reqwest::Url::parse("https://example.com/other").unwrap();
        assert!(hidden_form_fields(html, &base, &elsewhere).is_empty());
    }
}
