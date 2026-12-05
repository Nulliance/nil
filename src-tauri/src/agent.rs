//! Agentic execution engine: streaming multi-step tool loop, Chat Queue & Steer,
//! Bot/Group direct-interrupt & multi-bot turns, Subagent runner, and Compaction.

use std::{
    path::PathBuf,
    sync::Arc,
    time::Instant,
};

use anyhow::{anyhow, Result};
use chrono::Local;
use tokio::sync::watch;

use crate::{
    mcp,
    protocol::{
        AppSettings, BackendEvent, BotDto, EntryDto, EntryKindDto, StepDto, SubagentDto,
        UsageStats,
    },
    providers::{self, ChatMessage, StreamDelta},
    state::{expand_tilde, AppState},
    tools::{self, EnabledSkills, ToolContext},
};

/// Spawns a full turn on `session_id` for either a Chat, Bot, or Group.
pub fn spawn_session_turn(
    state: Arc<AppState>,
    session_id: u32,
    targets: Vec<Option<u32>>,
    model_override: Option<String>,
    active_routine: Option<(u32, String)>,
) {
    let (generation, mut cancel, displaced) = state.start_run(session_id, active_routine.clone());
    if let Some((_, paused_label)) = displaced {
        state.emit(BackendEvent::BotInterrupted {
            session_id,
            paused_task: Some(paused_label),
        });
    }

    tauri::async_runtime::spawn(async move {
        let mut current_targets = if targets.is_empty() {
            vec![None]
        } else {
            targets
        };

        'drain: loop {
            for bot_id in current_targets.drain(..) {
                if *cancel.borrow() {
                    break 'drain;
                }
                if let Some(bid) = bot_id {
                    state.emit(BackendEvent::BotTyping {
                        session_id,
                        bot_id: Some(bid),
                    });
                }

                let res = run_single_turn(
                    state.clone(),
                    session_id,
                    bot_id,
                    model_override.clone(),
                    &mut cancel,
                )
                .await;

                if let Err(err) = res {
                    let msg = err.to_string();
                    if msg == "Cancelled" || *cancel.borrow() {
                        break 'drain;
                    }
                    {
                        let mut guard = state.data.lock().expect("state mutex poisoned");
                        if let Some(s) = guard
                            .bootstrap
                            .sessions
                            .iter_mut()
                            .find(|s| s.id == session_id)
                        {
                            s.fault = Some(msg.clone());
                        }
                    }
                    state.save();
                    state.emit(BackendEvent::RunFault {
                        session_id,
                        message: msg,
                    });
                    break 'drain;
                }
            }

            // If this is a Chat and queued follow-up messages are waiting, drain the next one!
            if *cancel.borrow() {
                break;
            }
            if let Some(next_q) = state.pop_next_queued(session_id) {
                let is_steer = next_q.mode == crate::protocol::BusySendMode::Steer;
                let entry_id = state.next_id();
                state.record_entry(
                    session_id,
                    EntryDto {
                        id: entry_id,
                        body: EntryKindDto::Said {
                            text: next_q.text,
                            files: next_q.files,
                        },
                        at: Some("Now".into()),
                        read: true,
                        from: None,
                        reactions: Vec::new(),
                        reply_to: next_q.reply_to,
                        edited: false,
                    },
                );
                state.emit(BackendEvent::QueuedConsumed {
                    session_id,
                    queue_id: next_q.queue_id,
                    steered: is_steer,
                });
                current_targets = vec![None];
                continue;
            }

            break;
        }

        state.finish_run(session_id, generation);
    });
}

async fn run_single_turn(
    state: Arc<AppState>,
    session_id: u32,
    bot_id: Option<u32>,
    model_override: Option<String>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<()> {
    let (settings, workspace_str, model_id, mut messages, needs_title) = {
        let guard = state.data.lock().expect("state mutex poisoned");
        let settings = guard.bootstrap.settings.clone();
        let session = guard
            .bootstrap
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .ok_or_else(|| anyhow!("Session {session_id} not found"))?;
        let bot = bot_id
            .or(session.bot)
            .and_then(|bid| guard.bootstrap.bots.iter().find(|b| b.id == bid).cloned());
        let workspace_str = bot
            .as_ref()
            .filter(|b| !b.workspace.trim().is_empty())
            .map(|b| b.workspace.clone())
            .unwrap_or_else(|| session.workspace.clone());
        let model_id = model_override
            .filter(|m| !m.trim().is_empty())
            .or_else(|| bot.as_ref().map(|b| b.model.clone()))
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| settings.default_model.clone());

        let (static_prompt, memory_prompt) = build_system_prompts(
            &settings,
            bot.as_ref(),
            &workspace_str,
            &guard.bootstrap.facts,
            &guard.bootstrap.log,
        );
        let mut msgs = vec![ChatMessage::System(static_prompt)];
        if let Some(mem) = memory_prompt {
            msgs.push(ChatMessage::System(mem));
        }
        // Only replay entries after the latest compaction checkpoint so compacted turns stay compact
        let start_idx = session
            .entries
            .iter()
            .rposition(|e| matches!(&e.body, EntryKindDto::Note { text } if text.starts_with("Compacted summary:")))
            .unwrap_or(0);
        for entry in &session.entries[start_idx..] {
            match &entry.body {
                EntryKindDto::Said { text, files } => {
                    let mut body = text.clone();
                    if !files.is_empty() {
                        if !body.is_empty() {
                            body.push_str("\n\n");
                        }
                        body.push_str(&format!("[Attached files: {}]", files.join(", ")));
                    }
                    if !body.trim().is_empty() {
                        msgs.push(ChatMessage::User(body));
                    }
                }
                EntryKindDto::Reply { text } => {
                    if !text.trim().is_empty() {
                        msgs.push(ChatMessage::Assistant {
                            text: text.clone(),
                            // Cleared across completed turns to avoid chain-of-thought bloat
                            reasoning: None,
                            tool_calls: Vec::new(),
                        });
                    }
                }
                EntryKindDto::Note { text } if text.starts_with("Compacted summary:") => {
                    msgs.push(ChatMessage::User(format!(
                        "[Previous conversation summary]\n{}",
                        text.trim_start_matches("Compacted summary:").trim()
                    )));
                }
                _ => {}
            }
        }
        let needs_title = session.bot.is_none()
            && session.group_name.is_none()
            && (session.title == "New chat" || session.title.trim().is_empty());
        (settings, workspace_str, model_id, msgs, needs_title)
    };

    // Auto-title new chats cleanly from the first user prompt
    if needs_title {
        if let Some(ChatMessage::User(first_prompt)) = messages.iter().find(|m| matches!(m, ChatMessage::User(_))) {
            let title = derive_title(first_prompt);
            {
                let mut guard = state.data.lock().expect("state mutex poisoned");
                if let Some(s) = guard
                    .bootstrap
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == session_id)
                {
                    s.title = title.clone();
                }
            }
            state.save();
            state.emit(BackendEvent::SessionUpdated {
                session_id,
                title: Some(title),
                workspace: None,
                usage: None,
            });
        }
    }

    // Auto-compact cleanly when context approaches 80% of window limit
    let auto_compact_threshold = ((settings.max_context_tokens as u64 * 80) / 100) as u32;
    if providers::estimate_messages_tokens(&messages) >= auto_compact_threshold {
        let _ = compact_session(state.clone(), session_id).await;
    }

    let workspace = expand_tilde(&workspace_str);
    let skills_on = EnabledSkills::for_session(&state, bot_id);
    let mcp_tools = mcp::discover_enabled_tools_cached(&state, &settings.mcp_servers).await;
    let mut tool_defs = tools::builtin_tool_definitions(&settings, &skills_on, true);
    for remote in &mcp_tools {
        tool_defs.push(remote.definition.clone());
    }

    let tool_ctx = ToolContext {
        state: state.clone(),
        session_id,
        bot_id,
        workspace,
        allow_subagents: true,
        mcp_tools,
    };

    let cache_key = format!("null-agent-s{session_id}");
    let max_steps = settings.permissions.max_steps_per_turn.clamp(1, 50) as usize;
    let mut final_reply_text = String::new();
    let mut final_usage = UsageStats::default();
    let mut reply_entry_id = state.next_id();
    let mut last_tool_sig = String::new();
    let mut repeat_count = 0u8;

    for _step_idx in 0..max_steps {
        if *cancel.borrow() {
            return Err(anyhow!("Cancelled"));
        }

        // Model-free stale tool output pruning (OpenCode PRUNE_PROTECT / PRUNE_MINIMUM)
        // only fires once significant bloat has accumulated, keeping prefix cache warm.
        prune_stale_tool_outputs(&mut messages);

        let thinking_entry_id = state.next_id();
        let mut thinking_started: Option<Instant> = None;
        let mut emitted_thinking = false;
        let state_ref = state.clone();
        let stream_enabled = settings.stream_replies;

        let response = providers::complete_streaming(
            &state.http,
            &settings,
            &model_id,
            &messages,
            &tool_defs,
            Some(&cache_key),
            cancel,
            move |delta| match delta {
                StreamDelta::Thinking(chunk) => {
                    if thinking_started.is_none() {
                        thinking_started = Some(Instant::now());
                    }
                    emitted_thinking = true;
                    state_ref.emit(BackendEvent::ThinkingChunk {
                        session_id,
                        entry_id: thinking_entry_id,
                        chunk,
                        bot_id,
                    });
                }
                StreamDelta::Text(chunk) => {
                    if emitted_thinking {
                        if let Some(started) = thinking_started.take() {
                            state_ref.emit(BackendEvent::ThinkingCompleted {
                                session_id,
                                entry_id: thinking_entry_id,
                                elapsed_ms: Some(started.elapsed().as_millis() as u64),
                            });
                        }
                    }
                    if stream_enabled {
                        state_ref.emit(BackendEvent::TokenChunk {
                            session_id,
                            entry_id: reply_entry_id,
                            chunk,
                            bot_id,
                        });
                    }
                }
            },
        )
        .await?;

        if !response.thinking.is_empty() {
            let elapsed_ms = Some(response.usage.elapsed_ms);
            state.emit(BackendEvent::ThinkingCompleted {
                session_id,
                entry_id: thinking_entry_id,
                elapsed_ms,
            });
            state.record_entry(
                session_id,
                EntryDto {
                    id: thinking_entry_id,
                    body: EntryKindDto::Thinking {
                        text: response.thinking.clone(),
                        elapsed_ms,
                    },
                    at: None,
                    read: true,
                    from: bot_id,
                    reactions: Vec::new(),
                    reply_to: None,
                    edited: false,
                },
            );
        }

        final_usage = response.usage.clone();

        if response.tool_calls.is_empty() {
            final_reply_text = response.text;
            break;
        }

        // Persist assistant tool-request message in context, preserving active-turn
        // `reasoning_content` for DeepSeek reasoning KV-cache continuity.
        messages.push(ChatMessage::Assistant {
            text: response.text.clone(),
            reasoning: (!response.thinking.is_empty()).then(|| response.thinking.clone()),
            tool_calls: response.tool_calls.clone(),
        });

        // If the model wrote interim text before tools, finalize it cleanly and start a fresh entry ID for the post-tool answer
        if !response.text.trim().is_empty() {
            state.record_entry(
                session_id,
                EntryDto {
                    id: reply_entry_id,
                    body: EntryKindDto::Reply {
                        text: response.text.clone(),
                    },
                    at: None,
                    read: true,
                    from: bot_id,
                    reactions: Vec::new(),
                    reply_to: None,
                    edited: false,
                },
            );
            state.emit(BackendEvent::ReplyCompleted {
                session_id,
                entry_id: reply_entry_id,
                text: response.text,
                bot_id,
                usage: None,
            });
            reply_entry_id = state.next_id();
        }

        for tc in &response.tool_calls {
            if *cancel.borrow() {
                return Err(anyhow!("Cancelled"));
            }
            let sig = format!("{}:{}", tc.name, tc.arguments);
            if sig == last_tool_sig {
                repeat_count = repeat_count.saturating_add(1);
            } else {
                last_tool_sig = sig;
                repeat_count = 1;
            }
            if repeat_count >= 3 {
                messages.push(ChatMessage::Tool {
                    tool_call_id: tc.id.clone(),
                    name: tc.name.clone(),
                    content: "Duplicate tool call detected (identical arguments 3 times in a row). Use the previous output or try a different approach.".into(),
                });
                continue;
            }
            let result_text = tools::execute_tool(&tool_ctx, &tc.name, &tc.arguments, cancel).await;
            messages.push(ChatMessage::Tool {
                tool_call_id: tc.id.clone(),
                name: tc.name.clone(),
                content: result_text,
            });
        }

        // Steer check right after tool step boundary!
        if let Some(steered) = state.pop_next_steer(session_id) {
            let steered_entry_id = state.next_id();
            state.record_entry(
                session_id,
                EntryDto {
                    id: steered_entry_id,
                    body: EntryKindDto::Said {
                        text: steered.text.clone(),
                        files: steered.files.clone(),
                    },
                    at: Some("Now".into()),
                    read: true,
                    from: None,
                    reactions: Vec::new(),
                    reply_to: steered.reply_to,
                    edited: false,
                },
            );
            state.emit(BackendEvent::QueuedConsumed {
                session_id,
                queue_id: steered.queue_id,
                steered: true,
            });
            messages.push(ChatMessage::User(format!(
                "[User steering update]: {}",
                steered.text
            )));
        }
    }

    // Mark prior user messages as read and persist the final reply
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(session) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            for e in &mut session.entries {
                if matches!(e.body, EntryKindDto::Said { .. }) && !e.read {
                    e.read = true;
                }
            }
            session.fault = None;
            session.usage = Some(final_usage.clone());
            session.entries.push(EntryDto {
                id: reply_entry_id,
                body: EntryKindDto::Reply {
                    text: final_reply_text.clone(),
                },
                at: None,
                read: true,
                from: bot_id,
                reactions: Vec::new(),
                reply_to: None,
                edited: false,
            });
        }
    }
    state.save();

    if bot_id.is_some() {
        let preview = tools::truncate_str(&final_reply_text.replace('\n', " "), 80);
        state.record_work_log(bot_id, preview);
    }

    state.emit(BackendEvent::ReplyCompleted {
        session_id,
        entry_id: reply_entry_id,
        text: final_reply_text,
        bot_id,
        usage: Some(final_usage),
    });
    Ok(())
}

// ---------- Subagent Runner ----------

/// Runs an isolated, tool-capable subagent whose live progress, steering inbox,
/// and cancellation are surfaced in the session's `Agents` tab.
pub async fn run_subagent(
    state: Arc<AppState>,
    session_id: u32,
    bot_id: Option<u32>,
    role: String,
    prompt: String,
    parent_cancel: &mut watch::Receiver<bool>,
) -> Result<String> {
    let settings = state.settings();
    let sub_id = format!("sub-{}", state.next_id());
    let model_id = if !settings.subagents.default_model.trim().is_empty() {
        settings.subagents.default_model.clone()
    } else {
        settings.default_model.clone()
    };

    let workspace_str = {
        let guard = state.data.lock().expect("state mutex poisoned");
        guard
            .bootstrap
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.workspace.clone())
            .unwrap_or_else(|| settings.default_workspace.clone())
    };
    let workspace = PathBuf::from(expand_tilde(&workspace_str));

    state.add_subagent(
        session_id,
        SubagentDto {
            id: sub_id.clone(),
            role: role.clone(),
            prompt: prompt.clone(),
            model: model_id.clone(),
            state: "working".into(),
            detail: "Starting…".into(),
            steps: Vec::new(),
            messages: Vec::new(),
            summary: None,
        },
    );

    let (mut sub_cancel, mut inbox) = state.register_subagent(sub_id.clone());

    let skills_on = EnabledSkills::for_session(&state, bot_id);
    // Subagents do not recursively spawn sub-subagents
    let tool_defs = tools::builtin_tool_definitions(&settings, &skills_on, false);
    let tool_ctx = ToolContext {
        state: state.clone(),
        session_id,
        bot_id,
        workspace,
        allow_subagents: false,
        mcp_tools: Vec::new(),
    };

    let mut messages = vec![
        ChatMessage::System(format!(
            "You are a focused subagent with role '{role}' working in workspace '{workspace_str}'. \
             Complete the delegated task accurately using tools when needed, then return a concise, factual summary."
        )),
        ChatMessage::User(prompt),
    ];

    let mut summary = String::new();
    let mut failed = false;

    for _ in 0..8 {
        if *parent_cancel.borrow() || *sub_cancel.borrow() {
            failed = true;
            summary = "Stopped before completion.".into();
            break;
        }
        // Pull any direct steering messages from the user
        while let Ok(user_note) = inbox.try_recv() {
            messages.push(ChatMessage::User(format!(
                "[Direct message from user]: {user_note}"
            )));
            state.push_subagent_message(
                session_id,
                &sub_id,
                false,
                "Got your note — incorporating it into my next step.".into(),
            );
        }

        state.emit(BackendEvent::SubagentUpdated {
            session_id,
            subagent_id: sub_id.clone(),
            state: "working".into(),
            detail: "Thinking…".into(),
            step: None,
        });

        let sub_cache_key = format!("null-agent-sub-{sub_id}");
        let response = tokio::select! {
            res = providers::complete_streaming(
                &state.http,
                &settings,
                &model_id,
                &messages,
                &tool_defs,
                Some(&sub_cache_key),
                &mut sub_cancel,
                |_| {},
            ) => res,
            _ = parent_cancel.changed() => Err(anyhow!("Cancelled")),
        };

        let response = match response {
            Ok(r) => r,
            Err(err) => {
                failed = true;
                summary = format!("Subagent error: {err}");
                break;
            }
        };

        if response.tool_calls.is_empty() {
            summary = response.text;
            break;
        }

        messages.push(ChatMessage::Assistant {
            text: response.text,
            reasoning: (!response.thinking.is_empty()).then_some(response.thinking),
            tool_calls: response.tool_calls.clone(),
        });

        for tc in &response.tool_calls {
            let step = StepDto {
                title: format!("{} {}", tc.name, tools::truncate_str(&tc.arguments, 36)),
                detail: "running…".into(),
                state: "working".into(),
                input: tc.arguments.clone(),
                output: String::new(),
            };
            state.emit(BackendEvent::SubagentUpdated {
                session_id,
                subagent_id: sub_id.clone(),
                state: "working".into(),
                detail: step.title.clone(),
                step: Some(step),
            });

            let out = tools::execute_tool(&tool_ctx, &tc.name, &tc.arguments, &mut sub_cancel).await;
            let done_step = StepDto {
                title: tc.name.clone(),
                detail: "done".into(),
                state: "idle".into(),
                input: tc.arguments.clone(),
                output: tools::truncate_str(&out, 1500),
            };
            {
                let mut guard = state.data.lock().expect("state mutex poisoned");
                if let Some(session) = guard
                    .bootstrap
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == session_id)
                {
                    if let Some(sa) = session.subagents.iter_mut().find(|a| a.id == sub_id) {
                        sa.steps.push(done_step.clone());
                    }
                }
            }
            state.emit(BackendEvent::SubagentUpdated {
                session_id,
                subagent_id: sub_id.clone(),
                state: "working".into(),
                detail: "Analyzing result…".into(),
                step: Some(done_step),
            });

            messages.push(ChatMessage::Tool {
                tool_call_id: tc.id.clone(),
                name: tc.name.clone(),
                content: out,
            });
        }
    }

    state.remove_subagent_handle(&sub_id);

    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(session) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            if let Some(sa) = session.subagents.iter_mut().find(|a| a.id == sub_id) {
                sa.state = if failed { "fault" } else { "idle" }.into();
                sa.detail = if failed { "Stopped" } else { "Done" }.into();
                sa.summary = Some(summary.clone());
            }
        }
    }
    state.save();

    state.emit(BackendEvent::SubagentFinished {
        session_id,
        subagent_id: sub_id,
        summary: summary.clone(),
        failed,
    });

    Ok(summary)
}

// ---------- Cache-Friendly Conversation Compaction ----------

/// Compacts older turns using OpenCode's "summarize by appending" strategy:
/// appends the compaction instruction directly onto the existing cached prefix
/// so provider KV caches serve the history instead of re-prefilling from scratch.
pub async fn compact_session(state: Arc<AppState>, session_id: u32) -> Result<()> {
    let (settings, model_id, mut append_messages, fallback_len, keep_tail) = {
        let guard = state.data.lock().expect("state mutex poisoned");
        let settings = guard.bootstrap.settings.clone();
        let session = guard
            .bootstrap
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .ok_or_else(|| anyhow!("Session {session_id} not found"))?;
        if session.entries.len() <= 4 {
            state.emit(BackendEvent::Notice {
                message: "Conversation is already short — nothing to compact.".into(),
                fault: false,
            });
            return Ok(());
        }
        let bot = session
            .bot
            .and_then(|bid| guard.bootstrap.bots.iter().find(|b| b.id == bid).cloned());
        let (static_prompt, memory_prompt) = build_system_prompts(
            &settings,
            bot.as_ref(),
            &session.workspace,
            &guard.bootstrap.facts,
            &guard.bootstrap.log,
        );
        let mut msgs = vec![ChatMessage::System(static_prompt)];
        if let Some(mem) = memory_prompt {
            msgs.push(ChatMessage::System(mem));
        }

        let split_at = session.entries.len().saturating_sub(4);
        let mut char_len = 0usize;
        for e in &session.entries[..split_at] {
            match &e.body {
                EntryKindDto::Said { text, .. } if !text.trim().is_empty() => {
                    char_len += text.len();
                    msgs.push(ChatMessage::User(text.clone()));
                }
                EntryKindDto::Reply { text } if !text.trim().is_empty() => {
                    char_len += text.len();
                    msgs.push(ChatMessage::Assistant {
                        text: text.clone(),
                        reasoning: None,
                        tool_calls: Vec::new(),
                    });
                }
                _ => {}
            }
        }
        // Use the session's active model so it hits the SAME warm provider KV cache!
        let model_id = bot
            .as_ref()
            .map(|b| b.model.clone())
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| settings.default_model.clone());
        (
            settings,
            model_id,
            msgs,
            char_len,
            session.entries[split_at..].to_vec(),
        )
    };

    append_messages.push(ChatMessage::User(
        "Create a concise handoff summary of our conversation so far in bullet points. \
         Preserve key decisions, exact file paths, symbol names, completed changes, and open tasks. \
         Omit small talk and redundant logs."
            .into(),
    ));

    let (_tx, mut rx) = watch::channel(false);
    let cache_key = format!("null-agent-s{session_id}");
    let summary_text = match providers::complete_streaming(
        &state.http,
        &settings,
        &model_id,
        &append_messages,
        &[],
        Some(&cache_key),
        &mut rx,
        |_| {},
    )
    .await
    {
        Ok(resp) if !resp.text.trim().is_empty() => resp.text,
        _ => format!("Earlier turns summarized ({fallback_len} chars condensed)."),
    };

    let note_id = state.next_id();
    let mut updated_usage = None;
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(session) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            let mut next_entries = vec![EntryDto {
                id: note_id,
                body: EntryKindDto::Note {
                    text: format!("Compacted summary: {summary_text}"),
                },
                at: Some("Compacted".into()),
                read: true,
                from: None,
                reactions: Vec::new(),
                reply_to: None,
                edited: false,
            }];
            next_entries.extend(keep_tail);
            session.entries = next_entries;
            if let Some(u) = &mut session.usage {
                u.input_tokens = ((summary_text.len() / 4) as u32).max(250);
                updated_usage = Some(u.clone());
            }
        }
    }
    state.save();

    state.emit(BackendEvent::SessionUpdated {
        session_id,
        title: None,
        workspace: None,
        usage: updated_usage,
    });
    state.emit(BackendEvent::Notice {
        message: "Conversation compacted.".into(),
        fault: false,
    });
    Ok(())
}

// ---------- Model-Free Stale Tool Output Pruning (OpenCode + DeepSeek Harness) ----------

/// Protect the most recent ~24KB (~6k tokens) of tool outputs untouched.
const PRUNE_PROTECT_BYTES: usize = 24_000;
/// Only prune once at least ~16KB (~4k tokens) can be reclaimed, avoiding pointless cache churn.
const PRUNE_MINIMUM_BYTES: usize = 16_000;
/// Individual tool outputs smaller than this aren't worth replacing.
const PRUNE_ITEM_THRESHOLD: usize = 1_200;

/// Deterministically prunes old, bulky tool results in-place without calling an LLM.
/// Returns the number of bytes reclaimed.
pub fn prune_stale_tool_outputs(messages: &mut [ChatMessage]) -> usize {
    let mut protected_bytes = 0usize;
    let mut candidates: Vec<(usize, usize)> = Vec::new();

    for (idx, msg) in messages.iter().enumerate().rev() {
        if let ChatMessage::Tool { content, .. } = msg {
            if content.starts_with("[Pruned older tool output") {
                continue;
            }
            let len = content.len();
            if protected_bytes < PRUNE_PROTECT_BYTES {
                protected_bytes += len;
            } else if len >= PRUNE_ITEM_THRESHOLD {
                candidates.push((idx, len));
            }
        }
    }

    let reclaimable: usize = candidates.iter().map(|(_, len)| *len).sum();
    if reclaimable < PRUNE_MINIMUM_BYTES {
        return 0;
    }

    let mut reclaimed = 0usize;
    for (idx, len) in candidates {
        if let Some(ChatMessage::Tool { name, content, .. }) = messages.get_mut(idx) {
            let placeholder = format!(
                "[Pruned older tool output from {name} ({len} bytes) — re-run if needed]"
            );
            reclaimed += len.saturating_sub(placeholder.len());
            *content = placeholder;
        }
    }
    reclaimed
}

// ---------- Cache-Stable Prompt Assembly Helpers ----------

/// Splits system context into two cache-friendly layers:
/// 1. Static prefix (identity, instructions, workspace, date-only — stable all day)
/// 2. Semi-static memory & work-log layer (only changes when facts/work log update)
fn build_system_prompts(
    settings: &AppSettings,
    bot: Option<&BotDto>,
    workspace: &str,
    facts: &[crate::protocol::FactDto],
    log: &[crate::protocol::WorkDto],
) -> (String, Option<String>) {
    let mut static_parts = Vec::new();
    // Date-only (YYYY-MM-DD): never put HH:MM timestamps in the cached system prefix!
    let today = Local::now().format("%Y-%m-%d");

    if let Some(b) = bot {
        static_parts.push(format!(
            "You are {}, a persistent AI teammate in Null Agent.\nJob: {}",
            b.name, b.job
        ));
        if !b.instructions.trim().is_empty() {
            static_parts.push(format!("Bot instructions:\n{}", b.instructions.trim()));
        }
    } else {
        static_parts.push(
            "You are Null Agent, a calm, capable desktop AI assistant with local workspace tools."
                .into(),
        );
    }

    if !settings.user_name.trim().is_empty() {
        static_parts.push(format!("User: {}", settings.user_name.trim()));
    }
    if !settings.global_instructions.trim().is_empty() {
        static_parts.push(format!(
            "Global instructions:\n{}",
            settings.global_instructions.trim()
        ));
    }
    static_parts.push(format!("Date: {today}\nWorkspace: {workspace}"));

    // Layer 2: Semi-static durable memory & bot work log
    let mut mem_sections = Vec::new();
    let mut mem_lines = Vec::new();
    if settings.memory.global_memory_enabled {
        for f in facts.iter().filter(|f| f.bot.is_none()).take(40) {
            mem_lines.push(format!("- [Global] {}", f.text));
        }
    }
    if let Some(b) = bot {
        for f in facts.iter().filter(|f| f.bot == Some(b.id)).take(40) {
            mem_lines.push(format!("- [{}] {}", b.name, f.text));
        }
    }
    if !mem_lines.is_empty() {
        mem_sections.push(format!("Remembered facts:\n{}", mem_lines.join("\n")));
    }

    if let Some(b) = bot {
        let recent_work: Vec<String> = log
            .iter()
            .filter(|w| w.bot == b.id)
            .take(12)
            .map(|w| format!("- {} {}: {}", w.day, w.at, w.what))
            .collect();
        if !recent_work.is_empty() {
            mem_sections.push(format!("Recent work log:\n{}", recent_work.join("\n")));
        }
    }

    let memory_layer = (!mem_sections.is_empty()).then(|| mem_sections.join("\n\n"));
    (static_parts.join("\n\n"), memory_layer)
}

fn derive_title(prompt: &str) -> String {
    let first_line = prompt.lines().next().unwrap_or(prompt).trim();
    let words: Vec<&str> = first_line.split_whitespace().take(7).collect();
    let title = words.join(" ");
    if title.is_empty() {
        "New chat".into()
    } else if title.len() > 54 {
        tools::truncate_str(&title, 54)
    } else {
        title
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_prompt_omits_volatile_minute_timestamp() {
        let settings = AppSettings::default();
        let (static_sys, _) = build_system_prompts(&settings, None, "/repo", &[], &[]);
        assert!(static_sys.contains("Date: "));
        assert!(!static_sys.contains("Current local time:"));
    }

    #[test]
    fn pruner_protects_recent_tool_outputs_and_prunes_stale_bloat() {
        let mut msgs = vec![
            ChatMessage::User("inspect repo".into()),
            ChatMessage::Tool {
                tool_call_id: "1".into(),
                name: "read_file".into(),
                content: "a".repeat(20_000),
            },
            ChatMessage::Tool {
                tool_call_id: "2".into(),
                name: "read_file".into(),
                content: "b".repeat(15_000),
            },
            ChatMessage::Tool {
                tool_call_id: "3".into(),
                name: "run_command".into(),
                content: "recent output".repeat(1_000),
            },
        ];

        let reclaimed = prune_stale_tool_outputs(&mut msgs);
        assert!(reclaimed >= PRUNE_MINIMUM_BYTES);
        // Oldest massive read was pruned
        match &msgs[1] {
            ChatMessage::Tool { content, .. } => {
                assert!(content.starts_with("[Pruned older tool output"));
            }
            _ => panic!("expected tool"),
        }
        // Most recent tool output stayed completely intact
        match &msgs[3] {
            ChatMessage::Tool { content, .. } => {
                assert!(content.starts_with("recent output"));
            }
            _ => panic!("expected tool"),
        }
    }
}
