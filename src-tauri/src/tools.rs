//! Workspace tools, shell execution, web search, memory/plan tools,
//! diff snapshots, and interactive permission approval gates.

use std::{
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
        AppSettings, BackendEvent, EntryDto, EntryKindDto, PlanStepDto, ShellKind,
        WebSearchProvider,
    },
    providers::ToolDefinition,
    state::{expand_tilde, AppState, FileSnapshot, PermissionDecision},
};

#[derive(Clone)]
pub struct ToolContext {
    pub state: Arc<AppState>,
    pub session_id: u32,
    pub bot_id: Option<u32>,
    pub workspace: PathBuf,
    pub allow_subagents: bool,
    pub mcp_tools: Vec<McpRemoteTool>,
}

/// Returns the JSON-schema tool definitions enabled for this session.
pub fn builtin_tool_definitions(
    settings: &AppSettings,
    skills_on: &EnabledSkills,
    allow_subagents: bool,
    is_persistent: bool,
) -> Vec<ToolDefinition> {
    let mut tools = Vec::new();

    if skills_on.files {
        tools.push(ToolDefinition {
            name: "read_file".into(),
            description: "Read a file inside the workspace. Supports optional 1-based line range.".into(),
            parameters: json!({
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
            parameters: json!({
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
            parameters: json!({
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
            parameters: json!({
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
            parameters: json!({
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
            parameters: json!({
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
            description: "Search the web for current information and return titles, URLs, and snippets.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search query" }
                },
                "required": ["query"]
            }),
        });
        tools.push(ToolDefinition {
            name: "fetch_url".into(),
            description: "Fetch the text content of an http(s) URL.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "HTTP or HTTPS URL to fetch" }
                },
                "required": ["url"]
            }),
        });
    }

    tools.push(ToolDefinition {
        name: "update_plan".into(),
        description: "Publish or update the checklist of steps for a multi-step task.".into(),
        parameters: json!({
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

    tools.push(ToolDefinition {
        name: "remember_fact".into(),
        description: "Save a durable user preference or project fact to memory.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "text": { "type": "string", "description": "Short factual statement to remember" },
                "global": { "type": "boolean", "description": "True to save in global memory for all chats & bots" }
            },
            "required": ["text"]
        }),
    });

    if is_persistent {
        tools.push(ToolDefinition {
            name: "search_history".into(),
            description: "Search older compacted conversation history in this bot session by keyword. Use only when you need past details no longer in active context.".into(),
            parameters: json!({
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
            parameters: json!({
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
            parameters: json!({
                "type": "object",
                "properties": {
                    "bot_name": { "type": "string", "description": "Exact name of the teammate bot to hand off to" },
                    "message": { "type": "string", "description": "Clear instructions, context, or results to hand off" }
                },
                "required": ["bot_name", "message"]
            }),
        });
    }

    if allow_subagents && settings.subagents.enabled {
        tools.push(ToolDefinition {
            name: "spawn_subagent".into(),
            description: "Delegate a focused sub-task to an independent subagent and receive its summary.".into(),
            parameters: json!({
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
    let pretty_input = serde_json::to_string_pretty(&args).unwrap_or_else(|_| raw_args.to_string());
    let title = step_title(name, &args);

    ctx.state.emit(BackendEvent::StepUpdated {
        session_id: ctx.session_id,
        title: title.clone(),
        detail: "running…".into(),
        working: true,
        fault: false,
        input: pretty_input.clone(),
        output: String::new(),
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
            let spill_dir = crate::state::data_dir_for(&ctx.state.settings()).join("spill");
            let spill_id = ctx.state.next_id();
            let ui_preview = retain_head_tail(&output, 4_000, 2_000, 1_500, None);
            let model_output = retain_head_tail(
                &output,
                8_192,
                4_096,
                3_072,
                Some((&spill_dir, spill_id)),
            );
            ctx.state.emit(BackendEvent::StepUpdated {
                session_id: ctx.session_id,
                title,
                detail,
                working: false,
                fault: false,
                input: pretty_input,
                output: ui_preview,
            });
            model_output
        }
        Err(err) => {
            let msg = err.to_string();
            ctx.state.emit(BackendEvent::StepUpdated {
                session_id: ctx.session_id,
                title,
                detail: "failed".into(),
                working: false,
                fault: true,
                input: pretty_input,
                output: msg.clone(),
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
            let cmd = args.get("command").and_then(Value::as_str).unwrap_or("command");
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
        "update_plan" => "Update plan".into(),
        "remember_fact" => "Save to memory".into(),
        "search_history" => format!(
            "Recall history · {}",
            args.get("query").and_then(Value::as_str).unwrap_or("")
        ),
        "read_history" => "Read earlier messages".into(),
        "handoff_to_bot" => format!(
            "Hand off to {}",
            args.get("bot_name").and_then(Value::as_str).unwrap_or("bot")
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
        let inside = allowed_roots.iter().any(|root| normalized.starts_with(root));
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

fn session_permissions(state: &AppState, bot_id: Option<u32>) -> (bool, bool, bool) {
    let guard = state.data.lock().expect("state mutex poisoned");
    if let Some(bid) = bot_id {
        if let Some(bot) = guard.bootstrap.bots.iter().find(|b| b.id == bid) {
            return (bot.edit_freely, bot.run_freely, bot.web_freely);
        }
    }
    let p = &guard.bootstrap.settings.permissions;
    (p.edit_freely, p.run_freely, p.web_freely)
}

async fn require_permission(
    ctx: &ToolContext,
    question: String,
    command: Option<String>,
    edits: bool,
    runs: bool,
    web: bool,
    cancel: &mut watch::Receiver<bool>,
) -> Result<()> {
    let (edit_ok, run_ok, web_ok) = session_permissions(&ctx.state, ctx.bot_id);
    if (edits && edit_ok) || (runs && run_ok) || (web && web_ok) {
        return Ok(());
    }

    let request_id = format!("req-{}", ctx.state.next_id());
    let rx = ctx.state.register_permission(request_id.clone());
    ctx.state.emit(BackendEvent::PermissionRequested {
        session_id: ctx.session_id,
        request_id: request_id.clone(),
        bot_id: ctx.bot_id,
        question,
        command,
        edits,
        runs,
        web,
    });

    let decision = tokio::select! {
        res = rx => res.unwrap_or(PermissionDecision::Declined),
        _ = cancel.changed() => return Err(anyhow!("Cancelled while waiting for permission")),
    };

    match decision {
        PermissionDecision::Allowed => Ok(()),
        PermissionDecision::Always => {
            {
                let mut guard = ctx.state.data.lock().expect("state mutex poisoned");
                if let Some(bid) = ctx.bot_id {
                    if let Some(bot) = guard.bootstrap.bots.iter_mut().find(|b| b.id == bid) {
                        if edits {
                            bot.edit_freely = true;
                        }
                        if runs {
                            bot.run_freely = true;
                        }
                        if web {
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
                    if web {
                        p.web_freely = true;
                    }
                }
            }
            ctx.state.save();
            Ok(())
        }
        PermissionDecision::Declined => Err(anyhow!("Permission declined by user.")),
    }
}

// ---------- Built-in Tool Implementations ----------

fn tool_read_file(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let raw_path = args
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'path' argument"))?;
    let (path, display) = resolve_workspace_path(ctx, raw_path, true)?;
    let content = fs::read_to_string(&path)
        .map_err(|e| anyhow!("Could not read {display}: {e}"))?;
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

pub fn compute_simple_diff(old: &str, new: &str) -> (Vec<String>, Vec<String>) {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut old_end = old_lines.len();
    let mut new_end = new_lines.len();
    while old_end > prefix && new_end > prefix && old_lines[old_end - 1] == new_lines[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    let removed = old_lines[prefix..old_end]
        .iter()
        .take(16)
        .map(|s| (*s).to_string())
        .collect();
    let added = new_lines[prefix..new_end]
        .iter()
        .take(16)
        .map(|s| (*s).to_string())
        .collect();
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
        if path.is_dir() {
            out.push(format!("{rel}/"));
            walk_dir(base, &path, depth + 1, max_depth, ignored, out, limit);
        } else {
            out.push(rel);
        }
    }
}

fn tool_search_files(ctx: &ToolContext, args: &Value) -> Result<(String, String)> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing 'query' argument"))?;
    let needle = query.to_ascii_lowercase();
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
            if line.to_ascii_lowercase().contains(&needle) {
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
    let lower_cmd = command.to_ascii_lowercase();
    for blocked in &settings.permissions.blocked_commands {
        let b = blocked.trim().to_ascii_lowercase();
        if !b.is_empty() && lower_cmd.contains(&b) {
            return Err(anyhow!("Blocked by safety rule: `{blocked}`"));
        }
    }

    let allowlisted = settings.permissions.allowed_commands.iter().any(|prefix| {
        let p = prefix.trim().to_ascii_lowercase();
        !p.is_empty() && lower_cmd.starts_with(&p)
    });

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

    let timeout = Duration::from_secs(settings.permissions.command_timeout_secs.clamp(5, 600) as u64);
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
    match shell {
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
    }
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
        WebSearchProvider::Brave if !cfg.api_key.trim().is_empty() => {
            let url = reqwest::Url::parse_with_params(
                "https://api.search.brave.com/res/v1/web/search",
                &[("q", query), ("count", "6")],
            )?;
            let resp = ctx
                .state
                .http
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
                .http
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
                .http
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
                .http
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
                    "No instant results returned for “{query}”. Configure Brave, Tavily, or SearXNG in Settings → Tools for full web search."
                ));
            }
            Ok((format!("{} items", lines.len()), lines.join("\n")))
        }
    }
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

    let resp = ctx
        .state
        .http
        .get(url)
        .timeout(Duration::from_secs(15))
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    let text = strip_html_tags(&body);
    Ok((format!("HTTP {status}"), truncate_str(&text, 10_000)))
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(16_384));
    let mut in_tag = false;
    for ch in input.chars() {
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
    out.split_whitespace().collect::<Vec<_>>().join(" ")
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
    let global = args.get("global").and_then(Value::as_bool).unwrap_or(ctx.bot_id.is_none());
    let target_bot = if global { None } else { ctx.bot_id };
    let source = if global { "Chat" } else { "Conversation" }.to_string();
    let fact = ctx.state.add_fact(target_bot, text.clone(), source.clone());
    ctx.state.emit(BackendEvent::FactRemembered {
        session_id: ctx.session_id,
        bot_id: target_bot,
        text,
        source,
    });
    Ok((format!("id {}", fact.id), format!("Remembered: {}", fact.text)))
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
    let start_index = args.get("start_index").and_then(Value::as_u64).map(|v| v as usize);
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

fn format_history_entry(
    idx: usize,
    entry: &EntryDto,
    bots: &[crate::protocol::BotDto],
) -> Option<(String, String)> {
    let bot_label = |id: Option<u32>| -> String {
        id.and_then(|bid| bots.iter().find(|b| b.id == bid).map(|b| b.name.clone()))
            .unwrap_or_else(|| "Assistant".into())
    };
    let when = entry.at.as_deref().unwrap_or("-");
    match &entry.body {
        EntryKindDto::Said { text, files } => {
            let mut body = text.clone();
            if !files.is_empty() {
                if !body.is_empty() {
                    body.push(' ');
                }
                body.push_str(&format!("[files: {}]", files.join(", ")));
            }
            Some((format!("[#{idx} | {when} | You]"), body))
        }
        EntryKindDto::Reply { text } => {
            Some((format!("[#{idx} | {when} | {}]", bot_label(entry.from)), text.clone()))
        }
        EntryKindDto::Change { file, reverted, .. } => {
            let status = if *reverted { "reverted" } else { "changed" };
            Some((format!("[#{idx} | {when} | File]"), format!("{status} {file}")))
        }
        EntryKindDto::Routine { name } => {
            Some((format!("[#{idx} | {when} | Schedule]"), name.clone()))
        }
        EntryKindDto::Note { text } if !text.starts_with("Compacted summary:") => {
            Some((format!("[#{idx} | {when} | Note]"), text.clone()))
        }
        _ => None,
    }
}

pub fn search_session_entries(
    entries: &[EntryDto],
    bots: &[crate::protocol::BotDto],
    query: &str,
    limit: usize,
) -> Vec<String> {
    let needle = query.to_ascii_lowercase();
    let mut hits = Vec::new();
    // Search newest-to-oldest so the most relevant recent archived context appears first
    for (idx, entry) in entries.iter().enumerate().rev() {
        let Some((prefix, body)) = format_history_entry(idx, entry, bots) else {
            continue;
        };
        if body.to_ascii_lowercase().contains(&needle) {
            let one_line = body.replace('\n', " ");
            hits.push(format!("{prefix} {}", truncate_str(&one_line, 200)));
            if hits.len() >= limit {
                break;
            }
        }
    }
    hits
}

pub fn read_session_entries_slice(
    entries: &[EntryDto],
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
        return Err(anyhow!("Subagents cannot recursively spawn other subagents."));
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
    let out = mcp::call_server_tool(&ctx.state.http, &server, &remote.tool_name, args).await?;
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
            fs::create_dir_all(dir).ok()?;
            let path = dir.join(format!("tool-{id}.txt"));
            fs::write(&path, output).ok()?;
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
    fn simple_diff_extracts_changed_lines() {
        let old = "a\nb\nc\nd";
        let new = "a\nB\nC\nd";
        let (rem, add) = compute_simple_diff(old, new);
        assert_eq!(rem, vec!["b", "c"]);
        assert_eq!(add, vec!["B", "C"]);
    }

    #[test]
    fn head_tail_retention_preserves_beginning_and_errors_at_end() {
        let mut big = String::from("HEADER_START\n");
        for i in 0..400 {
            big.push_str(&format!("noise line {i}: compiling intermediate module...\n"));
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
        let mk = |id: u32, body: EntryKindDto| EntryDto {
            id,
            body,
            at: Some("Yesterday".into()),
            read: true,
            from: None,
            reactions: vec![],
            reply_to: None,
            edited: false,
        };
        let entries = vec![
            mk(1, EntryKindDto::Said { text: "Set timeout to 45s in nginx.conf".into(), files: vec![] }),
            mk(2, EntryKindDto::Reply { text: "Updated proxy_read_timeout to 45s.".into() }),
            mk(3, EntryKindDto::Note { text: "Compacted summary: earlier config work".into() }),
            mk(4, EntryKindDto::Said { text: "What did we set nginx timeout to?".into(), files: vec![] }),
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
    }
}
