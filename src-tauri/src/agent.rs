//! Agentic execution engine: streaming multi-step tool loop, Chat Queue & Steer,
//! Bot/Group direct-interrupt & multi-bot turns, Subagent runner, and Compaction.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{anyhow, Result};
use chrono::Local;
use tokio::sync::watch;

use crate::{
    cli_agents::AgentTurn,
    mcp,
    protocol::{
        AppSettings, BackendEvent, BootstrapState, BotDto, EntryDto, EntryKindDto, FactDto,
        ReactionDto, StepDto, SubagentDto, UsageStats, WorkDto,
    },
    providers::{self, ChatMessage, StreamDelta},
    scheduler,
    state::{expand_tilde, AppState, BackgroundJob, BackgroundJobKind},
    tools::{self, EnabledSkills, ToolContext},
};

/// Coalesces fast token/thinking chunks into ~60 Hz IPC batches so high-speed
/// models don't saturate the WebView bridge with hundreds of micro-events/sec.
const STREAM_FLUSH_INTERVAL: Duration = Duration::from_millis(16);
const STREAM_FLUSH_BYTES: usize = 256;

/// One stretch of a model's stream: all thinking, or all words.
struct Part {
    id: u32,
    thought: bool,
    text: String,
    started: Instant,
}

/// What the stream asks to have done, in order.
enum Out {
    Save(EntryDto),
    Send(BackendEvent),
}

/// Cuts a model's stream into entries, a new one each time it goes from
/// thinking to words or back, so the chat keeps the order they came in.
/// Claude Code and Codex use their tools within one stream, so one stream can
/// hold several of each.
struct StreamBatch {
    session_id: u32,
    bot_id: Option<u32>,
    stream_replies: bool,
    open: Option<Part>,
    /// The words of the last part saved before the stream ended.
    said: Option<String>,
    /// Text of the open part that has not been sent yet.
    pending: String,
    last_flush: Instant,
    out: Vec<Out>,
}

impl StreamBatch {
    fn new(session_id: u32, bot_id: Option<u32>, stream_replies: bool) -> Self {
        Self {
            session_id,
            bot_id,
            stream_replies,
            open: None,
            said: None,
            pending: String::new(),
            last_flush: Instant::now() - STREAM_FLUSH_INTERVAL,
            out: Vec::new(),
        }
    }

    fn push(&mut self, delta: StreamDelta, next_id: impl FnOnce() -> u32) {
        let (thought, mut chunk) = match delta {
            StreamDelta::Thinking(chunk) => (true, chunk),
            StreamDelta::Text(chunk) => (false, chunk),
        };
        if self.open.as_ref().is_none_or(|part| part.thought != thought) {
            // Blank space alone never starts a part
            if chunk.trim().is_empty() {
                return;
            }
            self.close();
            chunk = chunk.trim_start_matches(['\r', '\n']).to_string();
            self.open = Some(Part {
                id: next_id(),
                thought,
                text: String::new(),
                started: Instant::now(),
            });
        }
        if let Some(part) = &mut self.open {
            part.text.push_str(&chunk);
        }
        if thought || self.stream_replies {
            self.pending.push_str(&chunk);
            if self.last_flush.elapsed() >= STREAM_FLUSH_INTERVAL
                || self.pending.len() >= STREAM_FLUSH_BYTES
            {
                self.flush();
            }
        }
    }

    fn flush(&mut self) {
        let Some(part) = &self.open else {
            return;
        };
        if self.pending.is_empty() {
            return;
        }
        let (session_id, entry_id, bot_id) = (self.session_id, part.id, self.bot_id);
        let chunk = std::mem::take(&mut self.pending);
        self.last_flush = Instant::now();
        self.out.push(Out::Send(if part.thought {
            BackendEvent::ThinkingChunk {
                session_id,
                entry_id,
                chunk,
                bot_id,
            }
        } else {
            BackendEvent::TokenChunk {
                session_id,
                entry_id,
                chunk,
                bot_id,
            }
        }));
    }

    /// Finishes and saves the open part, because something else follows it.
    fn close(&mut self) {
        self.flush();
        let Some(part) = self.open.take() else {
            return;
        };
        if !part.thought {
            self.save_reply(part.id, part.text);
            return;
        }
        let elapsed_ms = Some(part.started.elapsed().as_millis() as u64);
        self.out.push(Out::Send(BackendEvent::ThinkingCompleted {
            session_id: self.session_id,
            entry_id: part.id,
            elapsed_ms,
        }));
        self.out.push(Out::Save(self.entry(
            part.id,
            EntryKindDto::Thinking {
                text: part.text,
                elapsed_ms,
            },
        )));
    }

    /// Saves words that are not the end of the turn.
    fn save_reply(&mut self, id: u32, text: String) {
        self.said = Some(text.clone());
        self.out.push(Out::Save(
            self.entry(id, EntryKindDto::Reply { text: text.clone() }),
        ));
        self.out.push(Out::Send(BackendEvent::ReplyCompleted {
            session_id: self.session_id,
            entry_id: id,
            text,
            bot_id: self.bot_id,
            usage: None,
            interim: true,
        }));
    }

    /// Ends the stream. If it ended in words, they are given back unsaved, with
    /// their entry id. `whole` is the reply as the provider put it together,
    /// which stands for those words when nothing cut them.
    fn end(&mut self, whole: &str) -> Option<(u32, String)> {
        self.flush();
        if self.open.as_ref().is_none_or(|part| part.thought) {
            self.close();
            return None;
        }
        let part = self.open.take()?;
        let text = if self.said.is_none() {
            whole.to_string()
        } else {
            part.text
        };
        Some((part.id, text))
    }

    fn entry(&self, id: u32, body: EntryKindDto) -> EntryDto {
        EntryDto {
            id,
            body,
            at: None,
            read: true,
            from: self.bot_id,
            reactions: Vec::new(),
            reply_to: None,
            edited: false,
        }
    }

    fn deliver(&mut self, state: &AppState) {
        for out in self.out.drain(..) {
            match out {
                Out::Save(entry) => state.record_entry(self.session_id, entry),
                Out::Send(event) => state.emit(event),
            }
        }
    }
}

/// Read-only / independent tools that can safely run concurrently within a single batch.
fn is_parallel_safe_tool(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "list_files"
            | "search_files"
            | "web_search"
            | "fetch_url"
            | "browse_page"
            | "spawn_subagent"
            | "search_history"
            | "read_history"
    )
}

/// Dispatches a lower-priority background job (scheduled routine or bot-to-bot handoff)
/// onto `session_id`: starts immediately if idle, or queues politely behind any active
/// user conversation (matching xAI's Grok Bot model). Returns `true` if queued.
pub fn dispatch_background_job(state: Arc<AppState>, session_id: u32, job: BackgroundJob) -> bool {
    if state.is_session_running(session_id) {
        state.enqueue_background(session_id, job, false);
        true
    } else if start_background_job(state, session_id, job, false) {
        false
    } else {
        true
    }
}

/// Begins executing a concrete background job (routine or handoff) on `session_id`.
///
/// Returns false when a scheduled routine was deferred because the global
/// concurrency limit is full. Handoffs are not scheduled runs and are not capped.
/// `from_queue` says the job was just taken from the front of its session's
/// queue, so a deferred job goes back to the front and keeps its place; a new
/// job joins the back, behind routines that were deferred earlier.
fn start_background_job(
    state: Arc<AppState>,
    session_id: u32,
    job: BackgroundJob,
    from_queue: bool,
) -> bool {
    if matches!(job.kind, BackgroundJobKind::Routine { .. }) {
        let max = state.settings().schedules.max_concurrent.max(1) as usize;
        if !state.try_acquire_scheduled(max) {
            // No routine state is touched until the job actually starts.
            if !from_queue {
                state.log(
                    crate::protocol::LogLevel::Info,
                    "scheduler",
                    &format!(
                        "'{}' is waiting: {max} scheduled run(s) already in progress",
                        job.label
                    ),
                );
            }
            state.enqueue_background(session_id, job, from_queue);
            return false;
        }
    }
    match job.kind.clone() {
        BackgroundJobKind::Routine {
            routine_id,
            bot_id,
            name,
            about,
            cron,
        } => {
            let now = Local::now();
            let last_run = now.format("Today %H:%M").to_string();
            let next = scheduler::describe_next_run(&cron, now);
            let note_id = state.next_id();
            let prompt_id = state.next_id();
            {
                let mut guard = state.data.lock().expect("state mutex poisoned");
                if let Some(r) = guard
                    .bootstrap
                    .routines
                    .iter_mut()
                    .find(|r| r.id == routine_id)
                {
                    r.ran_in = Some(session_id);
                    r.last_run = Some(last_run.clone());
                    r.last_error = None;
                    r.next = next.clone();
                }
                if let Some(s) = guard
                    .bootstrap
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == session_id)
                {
                    s.entries.push(Arc::new(EntryDto {
                        id: note_id,
                        body: EntryKindDto::Routine { name: name.clone() },
                        at: Some("Now".into()),
                        read: true,
                        from: Some(bot_id),
                        reactions: Vec::new(),
                        reply_to: None,
                        edited: false,
                    }));
                    s.entries.push(Arc::new(EntryDto {
                        id: prompt_id,
                        body: EntryKindDto::Said {
                            text: format!("[Scheduled run · {name}]: {about}"),
                            files: Vec::new(),
                        },
                        at: None,
                        read: true,
                        from: Some(bot_id),
                        reactions: Vec::new(),
                        reply_to: None,
                        edited: false,
                    }));
                }
            }
            state.save();
            state.emit(BackendEvent::ScheduleStatus {
                routine_id,
                last_run,
                last_error: None,
                next,
            });
            spawn_session_turn(state, session_id, vec![Some(bot_id)], None, Some(job), 0);
        }
        BackgroundJobKind::Handoff {
            from_bot,
            target_bot,
            message,
        } => {
            let handoff_id = state.next_id();
            let msg_id = state.next_id();
            let sender_name = {
                let guard = state.data.lock().expect("state mutex poisoned");
                guard
                    .bootstrap
                    .bots
                    .iter()
                    .find(|b| b.id == from_bot)
                    .map(|b| b.name.clone())
                    .unwrap_or_else(|| "Teammate".into())
            };
            {
                let mut guard = state.data.lock().expect("state mutex poisoned");
                if let Some(s) = guard
                    .bootstrap
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == session_id)
                {
                    s.entries.push(Arc::new(EntryDto {
                        id: handoff_id,
                        body: EntryKindDto::Handoff { from: from_bot },
                        at: Some("Now".into()),
                        read: true,
                        from: Some(target_bot),
                        reactions: Vec::new(),
                        reply_to: None,
                        edited: false,
                    }));
                    s.entries.push(Arc::new(EntryDto {
                        id: msg_id,
                        body: EntryKindDto::Said {
                            text: format!("[Handoff from {sender_name}]: {message}"),
                            files: Vec::new(),
                        },
                        at: None,
                        read: true,
                        from: Some(target_bot),
                        reactions: Vec::new(),
                        reply_to: None,
                        edited: false,
                    }));
                }
            }
            state.save();
            state.emit(BackendEvent::HandoffReceived {
                session_id,
                from_bot,
                to_bot: target_bot,
                message,
            });
            spawn_session_turn(
                state,
                session_id,
                vec![Some(target_bot)],
                None,
                Some(job),
                0,
            );
        }
    }
    true
}

/// Starts any deferred background jobs whose sessions are now idle, while
/// respecting the global scheduled-run limit. Called after every turn ends, so
/// queued work cannot stall indefinitely. `skip` leaves one session alone, used
/// when the user just stopped that session's run. Once the schedule slots are
/// full, sessions whose next job is a routine are passed over, so handoffs in
/// other sessions still start.
pub fn pump_background_queues(state: &Arc<AppState>, skip: Option<u32>) {
    let mut slots_full = false;
    loop {
        let next = {
            let mut queues = state.bg_queues.lock().expect("bg_queues mutex poisoned");
            let session = queues
                .iter()
                .find(|(session_id, list)| {
                    Some(**session_id) != skip
                        && list.first().is_some_and(|job| {
                            !(slots_full && matches!(job.kind, BackgroundJobKind::Routine { .. }))
                        })
                        && !state.is_session_running(**session_id)
                })
                .map(|(session_id, _)| *session_id);
            session.and_then(|session_id| {
                let list = queues.get_mut(&session_id)?;
                if list.is_empty() {
                    return None;
                }
                let job = list.remove(0);
                let snapshot = list.iter().map(BackgroundJob::to_dto).collect::<Vec<_>>();
                Some((session_id, job, snapshot))
            })
        };
        let Some((session_id, job, snapshot)) = next else {
            break;
        };
        state.emit(BackendEvent::BackgroundQueueUpdated {
            session_id,
            tasks: snapshot,
        });
        if !start_background_job(state.clone(), session_id, job, true) {
            // The routine went back to the front of its queue; keep looking for
            // jobs that do not need a slot.
            slots_full = true;
        }
    }
}

/// Spawns a full turn on `session_id` for either a Chat, Bot, or Group.
/// - `coalesce_ms`: brief debounce for rapid consecutive direct bot messages so bursts
///   batch into one turn instead of aborting multiple API requests.
/// - Displaced background jobs are re-queued at the front and resumed automatically
///   once the direct user turn finishes.
pub fn spawn_session_turn(
    state: Arc<AppState>,
    session_id: u32,
    targets: Vec<Option<u32>>,
    model_override: Option<String>,
    active_bg: Option<BackgroundJob>,
    coalesce_ms: u64,
) {
    let is_direct = active_bg.is_none();
    // A routine reaches here only after `start_background_job` reserved a slot.
    // The guard hands it back when the task ends, even if the task panics.
    let slot = active_bg
        .as_ref()
        .is_some_and(|job| matches!(job.kind, BackgroundJobKind::Routine { .. }))
        .then(|| state.adopt_scheduled_slot());
    let (generation, mut cancel, displaced) = state.start_run(session_id, active_bg);
    if is_direct {
        if let Some(bg_job) = displaced {
            let paused_label = bg_job.label.clone();
            state.enqueue_background(session_id, bg_job, true);
            state.emit(BackendEvent::BotInterrupted {
                session_id,
                paused_task: Some(paused_label),
            });
        }
    }

    tauri::async_runtime::spawn(async move {
        let slot = slot;
        // Coalesce rapid consecutive direct bot messages before starting the LLM call
        if coalesce_ms > 0 {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(coalesce_ms)) => {}
                _ = cancel.changed() => {
                    state.finish_run(session_id, generation);
                    return;
                }
            }
        }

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

        let cancelled = *cancel.borrow();
        state.finish_run(session_id, generation);
        drop(slot);

        // Resume queued background work across every session once this turn is
        // done. `pump_background_queues` enforces the scheduled-run limit. A run
        // that was cancelled (Stop, halt, delete, or displaced by the user) does
        // not restart this session's queue: that waits for its next finished turn.
        pump_background_queues(&state, cancelled.then_some(session_id));
    });
}

async fn run_single_turn(
    state: Arc<AppState>,
    session_id: u32,
    bot_id: Option<u32>,
    model_override: Option<String>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<()> {
    // Mark pending user messages as Read right as the bot/agent picks up the turn!
    let newly_read_ids: Vec<u32> = {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let mut marked = Vec::new();
        if let Some(session) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            for e in &mut session.entries {
                if matches!(e.body, EntryKindDto::Said { .. }) && !e.read {
                    Arc::make_mut(e).read = true;
                    marked.push(e.id);
                }
            }
        }
        marked
    };
    if !newly_read_ids.is_empty() {
        state.save();
        for entry_id in newly_read_ids {
            state.emit(BackendEvent::MessageUpdated {
                session_id,
                entry_id,
                read: Some(true),
                add_reaction: None,
            });
        }
    }

    let (
        settings,
        workspace_str,
        model_id,
        bot_snap,
        prompt,
        is_group,
        entries_snap,
        needs_title,
        is_persistent,
    ) = {
        let guard = state.data.lock().expect("state mutex poisoned");
        let settings = guard.bootstrap.settings.clone();
        let session = guard
            .bootstrap
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .ok_or_else(|| anyhow!("Session {session_id} not found"))?;
        let is_persistent = session.bot.is_some() || session.group_name.is_some();
        let is_group = session.group_name.is_some();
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
        let entries_snap = replay_snapshot(&session.entries);
        let prompt = prompt_snapshot(&guard.bootstrap, &settings, bot.as_ref(), is_group);
        let needs_title =
            !is_persistent && (session.title == "New chat" || session.title.trim().is_empty());
        (
            settings,
            workspace_str,
            model_id,
            bot,
            prompt,
            is_group,
            entries_snap,
            needs_title,
            is_persistent,
        )
    };

    // Assemble turn messages (including disk attachment reads & base64 encoding) off-lock on blocking pool
    let mut messages = {
        let settings = settings.clone();
        let workspace_str = workspace_str.clone();
        tokio::task::spawn_blocking(move || {
            assemble_turn_messages(
                &settings,
                bot_snap.as_ref(),
                &prompt.bots,
                is_group,
                &workspace_str,
                entries_snap,
                &prompt.facts,
                &prompt.log,
            )
        })
        .await
        .map_err(|e| anyhow!("Failed to assemble turn messages: {e}"))?
    };

    // Auto-title new chats: the first words of the first message right away, then a
    // proper title written by a model once the first reply is in (see the end of
    // this function), so short openers like "hey" still end up with a real name.
    let mut title_job: Option<(String, String)> = None;
    if needs_title {
        if let Some(ChatMessage::User(first_prompt, _)) =
            messages.iter().find(|m| matches!(m, ChatMessage::User(..)))
        {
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
                title: Some(title.clone()),
                workspace: None,
                usage: None,
            });
            title_job = Some((title, first_prompt.clone()));
        }
    }

    // Auto-compact cleanly when context approaches 80% of window limit, then re-assemble
    // from the new checkpoint so this turn immediately uses the compacted window.
    let auto_compact_threshold = ((settings.context_window(&model_id) as u64 * 80) / 100) as u32;
    if providers::estimate_messages_tokens(&messages) >= auto_compact_threshold
        && compact_session(state.clone(), session_id).await.is_ok()
    {
        let reassemble_data = {
            let guard = state.data.lock().expect("state mutex poisoned");
            guard
                .bootstrap
                .sessions
                .iter()
                .find(|s| s.id == session_id)
                .map(|session| {
                    let bot = bot_id
                        .or(session.bot)
                        .and_then(|bid| guard.bootstrap.bots.iter().find(|b| b.id == bid).cloned());
                    let is_group = session.group_name.is_some();
                    let prompt = prompt_snapshot(&guard.bootstrap, &settings, bot.as_ref(), is_group);
                    (bot, prompt, is_group, replay_snapshot(&session.entries))
                })
        };
        if let Some((bot, prompt, is_group, entries_snap)) = reassemble_data {
            let settings_c = settings.clone();
            let ws_c = workspace_str.clone();
            if let Ok(rebuilt) = tokio::task::spawn_blocking(move || {
                assemble_turn_messages(
                    &settings_c,
                    bot.as_ref(),
                    &prompt.bots,
                    is_group,
                    &ws_c,
                    entries_snap,
                    &prompt.facts,
                    &prompt.log,
                )
            })
            .await
            {
                messages = rebuilt;
            }
        }
    }

    let workspace = expand_tilde(&workspace_str);
    let route = providers::resolve_route(&settings, &model_id)?;
    let (tool_defs, mcp_tools) = if route.kind.is_program() {
        // The official programs use their own tools. Nil's schema list is
        // never sent to them; unrelated MCP discovery should not delay them.
        (Vec::new(), Vec::new())
    } else {
        let skills = EnabledSkills::for_session(&state, bot_id);
        let remote = mcp::discover_enabled_tools_cached(&state, &settings.mcp_servers).await;
        let mut defs = tools::builtin_tool_definitions(&settings, &skills, true, is_persistent);
        defs.extend(remote.iter().map(|tool| tool.definition.clone()));
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        (defs, remote)
    };

    // Claude Code and Codex run the turn themselves, under the same permissions
    let (edit, run, web, _) = tools::session_permissions(&state, bot_id, true);
    let agent_turn =
        AgentTurn::new(workspace.clone(), (edit, run, web), &settings.permissions);
    let tool_ctx = ToolContext {
        state: state.clone(),
        session_id,
        bot_id,
        workspace,
        allow_subagents: true,
        inherit_permissions: true,
        mcp_tools,
    };

    let cache_key = format!("nil-agent-s{session_id}");
    let max_steps = settings
        .permissions
        .max_steps_per_turn
        .clamp(crate::protocol::STEP_LIMITS.0, crate::protocol::STEP_LIMITS.1) as usize;
    let mut final_reply_text = String::new();
    let mut final_usage = UsageStats::default();
    // The entry for the words that end the turn, once there is one
    let mut reply_entry_id = None;
    // Set when those words are already saved, because thinking came after them
    let mut reply_saved = false;
    let mut last_tool_sig = String::new();
    let mut repeat_count = 0u8;

    for _step_idx in 0..max_steps {
        if *cancel.borrow() {
            return Err(anyhow!("Cancelled"));
        }

        // Model-free stale tool output pruning (OpenCode PRUNE_PROTECT / PRUNE_MINIMUM)
        // only fires once significant bloat has accumulated, keeping prefix cache warm.
        prune_stale_tool_outputs(&mut messages);

        // The callback is FnMut and never outlives this await.
        let mut batch = StreamBatch::new(session_id, bot_id, settings.stream_replies);

        let response = providers::complete_resolved(
            state.http(),
            &settings,
            &model_id,
            &route,
            &messages,
            &tool_defs,
            Some(&cache_key),
            Some(&agent_turn),
            cancel,
            |delta| {
                batch.push(delta, || state.next_id());
                batch.deliver(&state);
            },
        )
        .await?;

        let unsaved = batch.end(&response.text);
        batch.deliver(&state);
        let said = batch.said.take();

        final_usage = response.usage;

        if response.tool_calls.is_empty() {
            match (unsaved, said) {
                (Some((id, text)), _) => {
                    reply_entry_id = Some(id);
                    final_reply_text = text;
                }
                (None, Some(text)) => {
                    reply_saved = true;
                    final_reply_text = text;
                }
                (None, None) => final_reply_text = response.text,
            }
            break;
        }

        // Persist assistant tool-request message in context, preserving active-turn
        // `reasoning_content` for DeepSeek reasoning KV-cache continuity.
        messages.push(ChatMessage::Assistant {
            text: response.text,
            reasoning: (!response.thinking.is_empty()).then_some(response.thinking),
            tool_calls: response.tool_calls.clone(),
        });

        // Words written before the tools are finished; what follows gets its own entry
        if let Some((id, text)) = unsaved {
            batch.save_reply(id, text);
            batch.deliver(&state);
        }

        // Images and PDFs the tools opened, shown to the model after the results
        let mut seen_paths: Vec<String> = Vec::new();
        let all_parallel_safe = response.tool_calls.len() > 1
            && response
                .tool_calls
                .iter()
                .all(|tc| is_parallel_safe_tool(&tc.name));

        if all_parallel_safe {
            if *cancel.borrow() {
                return Err(anyhow!("Cancelled"));
            }
            let mut batch_futs = Vec::with_capacity(response.tool_calls.len());
            for tc in &response.tool_calls {
                let sig = format!("{}:{}", tc.name, tc.arguments);
                if sig == last_tool_sig {
                    repeat_count = repeat_count.saturating_add(1);
                } else {
                    last_tool_sig = sig;
                    repeat_count = 1;
                }
                let duplicate = repeat_count >= 3;
                let mut rx = cancel.clone();
                let ctx_ref = &tool_ctx;
                batch_futs.push(async move {
                    if duplicate {
                        return (
                            tc,
                            "Duplicate tool call detected (identical arguments 3 times in a row). Use the previous output or try a different approach.".to_string(),
                        );
                    }
                    let out = tools::execute_tool(ctx_ref, &tc.name, &tc.arguments, &mut rx).await;
                    (tc, out)
                });
            }
            let results = futures::future::join_all(batch_futs).await;
            for (tc, result_text) in results {
                if let Some(path) = result_text.lines().find_map(|l| l.strip_prefix(tools::SHOWN)) {
                    seen_paths.push(path.trim().to_string());
                }
                messages.push(ChatMessage::Tool {
                    tool_call_id: tc.id.clone(),
                    name: tc.name.clone(),
                    content: result_text,
                });
            }
        } else {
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
                if let Some(path) = result_text.lines().find_map(|l| l.strip_prefix(tools::SHOWN)) {
                    seen_paths.push(path.trim().to_string());
                }
                messages.push(ChatMessage::Tool {
                    tool_call_id: tc.id.clone(),
                    name: tc.name.clone(),
                    content: result_text,
                });
            }
        }
        if !seen_paths.is_empty() {
            let seen = tokio::task::spawn_blocking(move || crate::attachments::gather(&seen_paths).1)
                .await
                .unwrap_or_default();
            if !seen.is_empty() {
                messages.push(ChatMessage::User("[What read_file opened]".into(), seen));
            }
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
            messages.push(ChatMessage::user(format!(
                "[User steering update]: {}",
                steered.text
            )));
        }
    }

    let reply_entry_id = reply_entry_id.unwrap_or_else(|| state.next_id());

    // Mark prior user messages as read and persist the final reply
    let mut reaction_target = None;
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(session) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            // A bot may acknowledge the message it is answering with an emoji
            // reaction. Only when that message is the user's own: if the newest
            // message is a scheduled-run or handoff prompt, nothing is reacted to,
            // rather than reaching back to an older user message.
            reaction_target = session
                .entries
                .iter()
                .rev()
                .find(|e| matches!(e.body, EntryKindDto::Said { .. }))
                .and_then(|e| match &e.body {
                    EntryKindDto::Said { text, .. }
                        if e.from.is_none()
                            && !text.trim().is_empty()
                            && !text.trim_start().starts_with('[') =>
                    {
                        Some((e.id, text.clone()))
                    }
                    _ => None,
                });
            for e in &mut session.entries {
                if matches!(e.body, EntryKindDto::Said { .. }) && !e.read {
                    Arc::make_mut(e).read = true;
                }
            }
            session.fault = None;
            session.usage = Some(final_usage.clone());
            if !reply_saved {
                session.entries.push(Arc::new(EntryDto {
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
                }));
            }
        }
    }
    state.save();

    if let Some(bot) = bot_id {
        if let Some((entry_id, user_text)) = reaction_target {
            if let Some(emoji) = bot_reaction_for(&user_text, &final_reply_text) {
                let added = {
                    let mut guard = state.data.lock().expect("state mutex poisoned");
                    guard
                        .bootstrap
                        .sessions
                        .iter_mut()
                        .find(|s| s.id == session_id)
                        .and_then(|s| s.entries.iter_mut().find(|e| e.id == entry_id))
                        .is_some_and(|entry| {
                            if entry.reactions.iter().any(|r| r.by == Some(bot)) {
                                false
                            } else {
                                Arc::make_mut(entry).reactions.push(ReactionDto {
                                    emoji: emoji.to_string(),
                                    by: Some(bot),
                                });
                                true
                            }
                        })
                };
                if added {
                    state.save();
                    state.emit(BackendEvent::MessageUpdated {
                        session_id,
                        entry_id,
                        read: None,
                        add_reaction: Some(ReactionDto {
                            emoji: emoji.to_string(),
                            by: Some(bot),
                        }),
                    });
                }
            }
        }
        let preview = tools::truncate_str(&final_reply_text.replace('\n', " "), 80);
        state.record_work_log(bot_id, preview);
    }

    if let Some((placeholder, prompt)) = title_job {
        spawn_chat_title(
            state.clone(),
            settings.clone(),
            model_id.clone(),
            session_id,
            placeholder,
            prompt,
            final_reply_text.clone(),
        );
    }

    state.emit(BackendEvent::ReplyCompleted {
        session_id,
        entry_id: reply_entry_id,
        // Nothing left to show if the words are already there; this ends the run
        text: if reply_saved {
            String::new()
        } else {
            final_reply_text
        },
        bot_id,
        usage: Some(final_usage),
        interim: false,
    });
    Ok(())
}

/// Names a new chat from its first exchange, in the background. It uses the
/// utility model when one is set, and otherwise the model the chat itself uses,
/// so every chat gets a title. The title is only replaced while it is still the
/// placeholder, so a name the person typed in the meantime is kept.
fn spawn_chat_title(
    state: Arc<AppState>,
    settings: AppSettings,
    chat_model: String,
    session_id: u32,
    placeholder: String,
    prompt: String,
    reply: String,
) {
    let model = if settings.utility_model.trim().is_empty() {
        chat_model
    } else {
        settings.utility_model.clone()
    };
    if model.trim().is_empty() {
        eprintln!("chat title: no model to write a title for session {session_id}");
        return;
    }
    tauri::async_runtime::spawn(async move {
        let exchange = format!(
            "User: {}

Assistant: {}",
            tools::truncate_str(&prompt, 600),
            tools::truncate_str(&reply, 900)
        );
        let req_msgs = vec![
            ChatMessage::System(
                "Write a concise 3-6 word title for this conversation, naming its topic.                  Output ONLY the plain title, with no quotes, emoji or trailing punctuation."
                    .into(),
            ),
            ChatMessage::user(exchange),
        ];
        let (_tx, mut rx) = watch::channel(false);
        let resp = match providers::complete_streaming(
            state.http(),
            &settings,
            &model,
            &req_msgs,
            &[],
            None,
            None,
            &mut rx,
            |_| {},
        )
        .await
        {
            Ok(resp) => resp,
            Err(err) => {
                eprintln!("chat title: model {model} failed for session {session_id}: {err}");
                return;
            }
        };
        let Some(title) = clean_title(&resp.text) else {
            eprintln!(
                "chat title: model {model} gave no usable title for session {session_id}: {:?}",
                tools::truncate_str(&resp.text, 200)
            );
            return;
        };
        let changed = {
            let mut guard = state.data.lock().expect("state mutex poisoned");
            guard
                .bootstrap
                .sessions
                .iter_mut()
                .find(|s| s.id == session_id && s.title == placeholder)
                .map(|s| s.title = title.clone())
                .is_some()
        };
        if changed {
            state.save();
            state.emit(BackendEvent::SessionUpdated {
                session_id,
                title: Some(title),
                workspace: None,
                usage: None,
            });
        }
    });
}

/// The first non-empty line of a model's answer, without quotes, a leading
/// "Title:" or trailing punctuation. None if nothing sensible is left.
fn clean_title(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line
        .strip_prefix("Title:")
        .or_else(|| line.strip_prefix("title:"))
        .unwrap_or(line)
        .trim()
        .trim_start_matches(|c: char| matches!(c, '"' | '\'' | '*' | '#' | '`'))
        .trim_end_matches(|c: char| matches!(c, '"' | '\'' | '*' | '`' | '.' | '!' | ':'))
        .trim();
    (!line.is_empty() && line.chars().count() <= 64).then(|| line.to_string())
}

/// A small, deterministic reaction policy for persistent bots. It is intentionally
/// conservative: bots acknowledge gratitude, apologies/limitations and completed
/// work, and never react to scheduled/handoff prompts or their own replies.
/// Phrases are matched as whole words and skipped when negated ("no thanks",
/// "not fixed", "isn't finished").
fn bot_reaction_for(user_text: &str, reply: &str) -> Option<&'static str> {
    const GRATITUDE: [&str; 9] = [
        "thank",
        "thanks",
        "thx",
        "appreciate",
        "cheers",
        "nice work",
        "well done",
        "great job",
        "love it",
    ];
    const APOLOGY: [&str; 5] = [
        "i'm sorry",
        "i am sorry",
        "i can't",
        "i cannot",
        "unable to",
    ];
    const DONE: [&str; 5] = ["all done", "completed", "finished", "fixed", "all set"];
    const QUESTION: [&str; 3] = ["would you like", "should i", "shall i"];

    let any = |text: &str, needles: &[&str]| needles.iter().any(|n| mentions(text, n));
    let user = user_text.to_lowercase();
    if any(&user, &GRATITUDE) {
        return Some("❤️");
    }
    let reply = reply.to_lowercase();
    if APOLOGY.iter().any(|n| contains_phrase(&reply, n)) {
        return Some("🙏");
    }
    if any(&reply, &DONE) {
        return Some("👍");
    }
    if any(&reply, &QUESTION) {
        return Some("🤔");
    }
    None
}

/// True when `needle` occurs in `text` as a whole phrase (a prefix is enough at
/// the end, so "thank" matches "thanks") and is not directly negated.
fn mentions(text: &str, needle: &str) -> bool {
    const NEGATIONS: [&str; 7] = ["no", "not", "never", "isn't", "wasn't", "aren't", "hasn't"];
    phrase_positions(text, needle).any(|at| {
        let before = text[..at].trim_end();
        let prev = before
            .rsplit(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("")
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'');
        !NEGATIONS.contains(&prev) && !prev.ends_with("n't")
    })
}

fn contains_phrase(text: &str, needle: &str) -> bool {
    phrase_positions(text, needle).next().is_some()
}

/// Start offsets where `needle` begins at a word boundary.
fn phrase_positions<'a>(text: &'a str, needle: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(needle).filter_map(move |(at, _)| {
        let starts_word = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        starts_word.then_some(at)
    })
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
    // Subagents do not recursively spawn sub-subagents or need bot archive recall
    let tool_defs = tools::builtin_tool_definitions(&settings, &skills_on, false, false);
    let (edit, run, web, _) = tools::session_permissions(
        &state,
        bot_id,
        settings.subagents.inherit_permissions,
    );
    let agent_turn =
        AgentTurn::new(workspace.clone(), (edit, run, web), &settings.permissions);
    let tool_ctx = ToolContext {
        state: state.clone(),
        session_id,
        bot_id,
        workspace,
        allow_subagents: false,
        inherit_permissions: settings.subagents.inherit_permissions,
        mcp_tools: Vec::new(),
    };

    let mut messages = vec![
        ChatMessage::System(subagent_system_prompt(&settings, &role, &workspace_str)),
        ChatMessage::user(prompt),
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
            messages.push(ChatMessage::user(format!(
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

        let sub_cache_key = format!("nil-agent-sub-{sub_id}");
        let response = tokio::select! {
            res = providers::complete_streaming(
                state.http(),
                &settings,
                &model_id,
                &messages,
                &tool_defs,
                Some(&sub_cache_key),
                Some(&agent_turn),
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
                tool: tc.name.clone(),
            };
            state.emit(BackendEvent::SubagentUpdated {
                session_id,
                subagent_id: sub_id.clone(),
                state: "working".into(),
                detail: step.title.clone(),
                step: Some(step),
            });

            let out =
                tools::execute_tool(&tool_ctx, &tc.name, &tc.arguments, &mut sub_cancel).await;
            let done_step = StepDto {
                title: tc.name.clone(),
                detail: "done".into(),
                state: "idle".into(),
                input: tc.arguments.clone(),
                output: tools::truncate_str(&out, 1500),
                tool: tc.name.clone(),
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

/// The conversations being compacted right now. Each is let go when dropped.
struct Compacting(u32);

static COMPACTING: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

impl Compacting {
    /// None if this conversation is already being compacted.
    fn start(session_id: u32) -> Option<Self> {
        let mut running = COMPACTING.lock().unwrap_or_else(|p| p.into_inner());
        if running.contains(&session_id) {
            return None;
        }
        running.push(session_id);
        Some(Self(session_id))
    }
}

impl Drop for Compacting {
    fn drop(&mut self) {
        let mut running = COMPACTING.lock().unwrap_or_else(|p| p.into_inner());
        running.retain(|&id| id != self.0);
    }
}

/// Whether anything has been said, since the last summary, that is old enough to
/// be summarized. The latest four entries are always kept as they are.
fn has_something_to_compact(entries: &[Arc<EntryDto>]) -> bool {
    let from = entries
        .iter()
        .rposition(|e| matches!(&e.body, EntryKindDto::Note { text } if text.starts_with("Compacted summary:")))
        .unwrap_or(0);
    entries
        .get(from..entries.len().saturating_sub(4))
        .is_some_and(|older| {
            older.iter().any(|e| {
                matches!(
                    e.body,
                    EntryKindDto::Said { .. } | EntryKindDto::Reply { .. }
                )
            })
        })
}

/// Compacts older turns using OpenCode's "summarize by appending" strategy:
/// - **Normal chats**: condenses older turns into a task-focused handoff summary.
/// - **Persistent bots & groups**: **non-destructive checkpoint compaction** — keeps
///   100% of visible scrollback intact so the user never loses history and the bot can
///   pull archived turns on demand via `search_history` / `read_history`, while rolling
///   durable facts into Memory and a concise note into the bot's Work log.
pub async fn compact_session(state: Arc<AppState>, session_id: u32) -> Result<()> {
    // Asked again while still at it, as by pressing twice: one run is enough
    let Some(_running) = Compacting::start(session_id) else {
        state.emit(BackendEvent::Notice {
            message: "Already compacting this conversation.".into(),
            fault: false,
        });
        return Ok(());
    };
    let (settings, model_id, mut append_messages, fallback_len, is_persistent, bot_id, split_at) = {
        let guard = state.data.lock().expect("state mutex poisoned");
        let settings = guard.bootstrap.settings.clone();
        let session = guard
            .bootstrap
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .ok_or_else(|| anyhow!("Session {session_id} not found"))?;
        let is_persistent = session.bot.is_some() || session.group_name.is_some();
        let prev_checkpoint = session
            .entries
            .iter()
            .rposition(|e| matches!(&e.body, EntryKindDto::Note { text } if text.starts_with("Compacted summary:")))
            .unwrap_or(0);
        if !has_something_to_compact(&session.entries) {
            state.emit(BackendEvent::Notice {
                message: "Active context is already compact — nothing to compact.".into(),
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
            &guard.bootstrap.bots,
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
        for e in &session.entries[prev_checkpoint..split_at] {
            match &e.body {
                EntryKindDto::Said { text, .. } if !text.trim().is_empty() => {
                    char_len += text.len();
                    msgs.push(ChatMessage::user(text.clone()));
                }
                EntryKindDto::Reply { text } if !text.trim().is_empty() => {
                    char_len += text.len();
                    msgs.push(ChatMessage::Assistant {
                        text: text.clone(),
                        reasoning: None,
                        tool_calls: Vec::new(),
                    });
                }
                EntryKindDto::Note { text } if text.starts_with("Compacted summary:") => {
                    msgs.push(ChatMessage::user(format!(
                        "[Previous conversation summary]\n{}",
                        text.trim_start_matches("Compacted summary:").trim()
                    )));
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
            is_persistent,
            session.bot,
            split_at,
        )
    };

    let should_extract_memories = if is_persistent {
        settings.memory.auto_remember_bots
    } else {
        settings.memory.global_memory_enabled && settings.memory.auto_remember_chats
    };

    let instruction = if is_persistent {
        "Create a concise continuity checkpoint of our recent conversation in bullet points \
         (key decisions, ongoing projects, exact file paths, and open commitments). \
         If you noticed any durable user preferences or long-term facts worth keeping permanently, \
         add up to 3 lines at the end prefixed with `MEMORY: `, only for things not already in \
         your memory, even in other words. Omit small talk."
    } else if should_extract_memories {
        "Create a concise handoff summary of our conversation so far in bullet points. \
         Preserve key decisions, exact file paths, symbol names, completed changes, and open tasks. \
         If you noticed any durable user preferences or project facts worth remembering across chats, \
         add up to 3 lines at the end prefixed with `MEMORY: `, only for things not already in \
         your memory, even in other words. Omit small talk and redundant logs."
    } else {
        "Create a concise handoff summary of our conversation so far in bullet points. \
         Preserve key decisions, exact file paths, symbol names, completed changes, and open tasks. \
         Omit small talk and redundant logs."
    };
    append_messages.push(ChatMessage::user(instruction.into()));

    let (_tx, mut rx) = watch::channel(false);
    let cache_key = format!("nil-agent-s{session_id}");
    let raw_summary = match providers::complete_streaming(
        state.http(),
        &settings,
        &model_id,
        &append_messages,
        &[],
        Some(&cache_key),
        None,
        &mut rx,
        |_| {},
    )
    .await
    {
        Ok(resp) if !resp.text.trim().is_empty() => resp.text,
        _ => format!("Earlier turns summarized ({fallback_len} chars condensed)."),
    };

    let (summary_text, extracted_facts) = if should_extract_memories {
        let (summary, model_facts) = split_summary_and_memories(&raw_summary);
        // The utility model is the documented home for small memory chores. If it
        // is configured, use it to turn the checkpoint into durable facts; if the
        // call fails, keep the facts the main model already marked.
        let target_bot = if is_persistent { bot_id } else { None };
        let known: Vec<String> = {
            let guard = state.data.lock().expect("state mutex poisoned");
            guard
                .bootstrap
                .facts
                .iter()
                .filter(|f| f.bot.is_none() || f.bot == target_bot)
                .map(|f| f.text.clone())
                .collect()
        };
        let facts = extract_memory_facts_with_utility(&state, &settings, &summary, &known)
            .await
            .unwrap_or(model_facts);
        (summary, facts)
    } else {
        (raw_summary, Vec::new())
    };

    // Roll durable facts into bot memory (or global memory for normal chats) and log compaction
    if should_extract_memories {
        let target_bot = if is_persistent { bot_id } else { None };
        let source = if is_persistent {
            "Compaction".to_string()
        } else {
            "Chat".to_string()
        };
        for fact_text in extracted_facts.into_iter().take(3) {
            let Some(fact) = state.add_fact(target_bot, fact_text, source.clone()) else {
                continue;
            };
            state.emit(BackendEvent::FactRemembered {
                session_id,
                bot_id: target_bot,
                text: fact.text,
                source: fact.source,
            });
        }
    }
    if is_persistent {
        let log_preview = tools::truncate_str(&summary_text.replace('\n', " "), 110);
        state.record_work_log(bot_id, format!("Compacted context · {log_preview}"));
    }
    state.log(
        crate::protocol::LogLevel::Info,
        "compaction",
        &format!(
            "Compacted session {session_id} (persistent={is_persistent}, {} chars)",
            summary_text.len()
        ),
    );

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
            apply_compaction_checkpoint(
                &mut session.entries,
                note_id,
                summary_text.clone(),
                split_at,
                is_persistent,
            );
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
        message: if is_persistent {
            "Context compacted · earlier history stays searchable."
        } else {
            "Conversation compacted."
        }
        .into(),
        fault: false,
    });
    Ok(())
}

/// Inserts a non-destructive checkpoint for persistent bots/groups (preserving all
/// visible scrollback and on-demand history recall), or folds older turns for chats.
pub fn apply_compaction_checkpoint(
    entries: &mut Vec<Arc<EntryDto>>,
    note_id: u32,
    summary_text: String,
    split_at: usize,
    non_destructive: bool,
) {
    let checkpoint = Arc::new(EntryDto {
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
    });
    let pos = split_at.min(entries.len());
    if non_destructive {
        entries.insert(pos, checkpoint);
    } else {
        entries.splice(..pos, [checkpoint]);
    }
}

fn split_summary_and_memories(raw: &str) -> (String, Vec<String>) {
    let mut summary_lines = Vec::new();
    let mut facts = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(fact) = trimmed
            .strip_prefix("MEMORY:")
            .or_else(|| trimmed.strip_prefix("- MEMORY:"))
        {
            let clean = fact.trim();
            if !clean.is_empty() {
                facts.push(clean.to_string());
            }
        } else {
            summary_lines.push(line);
        }
    }
    (summary_lines.join("\n").trim().to_string(), facts)
}

/// Asks the configured utility model for up to three durable facts from a
/// checkpoint that are not among those `known`. None if there is no such model
/// or it fails, so callers can fall back to the main model's `MEMORY:` lines.
async fn extract_memory_facts_with_utility(
    state: &Arc<AppState>,
    settings: &AppSettings,
    summary: &str,
    known: &[String],
) -> Option<Vec<String>> {
    let model = settings.utility_model.trim();
    if model.is_empty() || summary.trim().is_empty() {
        return None;
    }
    let mut ask = "Extract up to 3 durable user preferences or project facts worth keeping across \
                   conversations. Return one plain fact per line with no bullets, numbering, \
                   quotes or commentary. If nothing is worth keeping, return nothing."
        .to_string();
    if !known.is_empty() {
        ask.push_str("\n\nThese are already remembered. Do not repeat any, even in other words:\n");
        ask.push_str(&tools::truncate_str(&known.join("\n"), 6_000));
    }
    let messages = vec![
        ChatMessage::System(ask),
        ChatMessage::user(tools::truncate_str(summary, 12_000)),
    ];
    let (_tx, mut rx) = watch::channel(false);
    match providers::complete_streaming(
        state.http(),
        settings,
        model,
        &messages,
        &[],
        None,
        None,
        &mut rx,
        |_| {},
    )
    .await
    {
        Ok(response) => Some(parse_utility_facts(&response.text)),
        Err(_) => None,
    }
}

fn parse_utility_facts(raw: &str) -> Vec<String> {
    let mut facts = Vec::new();
    for line in raw.lines() {
        let clean = line
            .trim()
            .trim_start_matches(|c: char| matches!(c, '-' | '*' | '•' | ' '))
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ')')
            .trim()
            .trim_matches(|c: char| c == '"' || c == '\'')
            .trim();
        if clean.len() < 5 || clean.len() > 240 {
            continue;
        }
        if facts
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(clean))
        {
            continue;
        }
        facts.push(clean.to_string());
        if facts.len() == 3 {
            break;
        }
    }
    facts
}

/// A message that opens with a Markdown quote and a blank line answers those
/// words, picked out of an earlier reply. The agent is told so, as it would not
/// otherwise know that the quote is not the person's own writing.
fn frame_quote(text: String) -> String {
    if !text.starts_with('>') {
        return text;
    }
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        if !line.trim_end().starts_with('>') {
            break;
        }
        end += line.len();
    }
    let (quote, rest) = text.split_at(end);
    if rest.is_empty() || !rest.starts_with(['\n', '\r']) {
        return text;
    }
    format!(
        "The person is replying to this passage from one of your earlier messages:\n\n{}\n\n{}",
        quote.trim_end(),
        rest.trim_start_matches(['\r', '\n'])
    )
}

fn prompt_facts(facts: &[FactDto], bot: Option<u32>) -> impl Iterator<Item = &FactDto> {
    facts.iter().filter(move |f| f.bot == bot).take(40)
}

fn prompt_work(log: &[WorkDto], bot: u32) -> impl Iterator<Item = &WorkDto> {
    log.iter().filter(move |w| w.bot == bot).take(12)
}

#[derive(Default)]
struct PromptSnapshot {
    bots: Vec<BotDto>,
    facts: Vec<FactDto>,
    log: Vec<WorkDto>,
}

// Copy only what build_system_prompts and group speaker attribution can use.
// Keep the same effective settings when a turn rebuilds after compaction.
fn prompt_snapshot(
    state: &BootstrapState,
    settings: &AppSettings,
    bot: Option<&BotDto>,
    is_group: bool,
) -> PromptSnapshot {
    let mut prompt = PromptSnapshot::default();
    if bot.is_some() || is_group {
        prompt.bots = state.bots.clone();
    }
    if settings.memory.global_memory_enabled {
        prompt.facts.extend(prompt_facts(&state.facts, None).cloned());
    }
    if let Some(b) = bot {
        prompt.facts.extend(prompt_facts(&state.facts, Some(b.id)).cloned());
        prompt.log.extend(prompt_work(&state.log, b.id).cloned());
    }
    prompt
}

/// Only these fields participate in model replay. Tool output, diffs, thinking,
/// reactions and other UI history stay in the session and off the turn's hot path.
enum ReplayEntry {
    Said { text: String, files: Vec<String> },
    Reply { text: String, from: Option<u32> },
    Summary(String),
}

// Copy under the state lock; keep attachment I/O and prompt formatting off-lock.
fn replay_snapshot(entries: &[Arc<EntryDto>]) -> Vec<ReplayEntry> {
    let start = entries
        .iter()
        .rposition(|e| matches!(&e.body, EntryKindDto::Note { text } if text.starts_with("Compacted summary:")))
        .unwrap_or(0);
    entries[start..]
        .iter()
        .filter_map(|entry| match &entry.body {
            EntryKindDto::Said { text, files } => Some(ReplayEntry::Said {
                text: text.clone(),
                files: files.clone(),
            }),
            EntryKindDto::Reply { text } => Some(ReplayEntry::Reply {
                text: text.clone(),
                from: entry.from,
            }),
            EntryKindDto::Note { text } if text.starts_with("Compacted summary:") => {
                Some(ReplayEntry::Summary(text.clone()))
            }
            _ => None,
        })
        .collect()
}

fn assemble_turn_messages(
    settings: &AppSettings,
    bot: Option<&BotDto>,
    all_bots: &[BotDto],
    is_group: bool,
    workspace_str: &str,
    entries: Vec<ReplayEntry>,
    facts: &[FactDto],
    log: &[WorkDto],
) -> Vec<ChatMessage> {
    let (static_prompt, memory_prompt) =
        build_system_prompts(settings, bot, all_bots, workspace_str, facts, log);
    let mut msgs = Vec::with_capacity(entries.len() + 2);
    msgs.push(ChatMessage::System(static_prompt));
    if let Some(mem) = memory_prompt {
        msgs.push(ChatMessage::System(mem));
    }
    let my_bot_id = bot.map(|b| b.id);
    for entry in entries {
        match entry {
            ReplayEntry::Said { text, files } => {
                let mut body = frame_quote(text);
                let (note, media) = crate::attachments::gather(&files);
                if !note.is_empty() {
                    if !body.is_empty() {
                        body.push_str("\n\n");
                    }
                    body.push_str(&note);
                }
                if !body.trim().is_empty() || !media.is_empty() {
                    msgs.push(ChatMessage::User(body, media));
                }
            }
            ReplayEntry::Reply { text, from } => {
                if !text.trim().is_empty() {
                    // In multi-bot groups, attribute teammate replies so each bot knows
                    // which words were its own vs. another bot's!
                    if is_group && from.is_some() && from != my_bot_id {
                        let speaker = from
                            .and_then(|bid| all_bots.iter().find(|b| b.id == bid))
                            .map(|b| b.name.as_str())
                            .unwrap_or("Teammate");
                        msgs.push(ChatMessage::user(format!("[{speaker}]: {text}")));
                    } else {
                        msgs.push(ChatMessage::Assistant {
                            text,
                            // Cleared across completed turns to avoid chain-of-thought bloat
                            reasoning: None,
                            tool_calls: Vec::new(),
                        });
                    }
                }
            }
            ReplayEntry::Summary(text) => {
                msgs.push(ChatMessage::user(format!(
                    "[Previous conversation summary]\n{}",
                    text.trim_start_matches("Compacted summary:").trim()
                )));
            }
        }
    }
    msgs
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
            let placeholder =
                format!("[Pruned older tool output from {name} ({len} bytes) — re-run if needed]");
            reclaimed += len.saturating_sub(placeholder.len());
            *content = placeholder;
        }
    }
    reclaimed
}

// ---------- Cache-Stable Prompt Assembly Helpers ----------

/// Who the person is and how they want things done, from Settings →
/// Personalization. Every chat, bot, group and subagent works under it.
fn personalization(settings: &AppSettings) -> Vec<String> {
    let mut parts = Vec::new();
    if !settings.user_name.trim().is_empty() {
        parts.push(format!("User: {}", settings.user_name.trim()));
    }
    if !settings.global_instructions.trim().is_empty() {
        parts.push(format!(
            "Global instructions:\n{}",
            settings.global_instructions.trim()
        ));
    }
    parts
}

/// A subagent's brief: its role and workspace, under the same personalization
/// as the chat that started it.
fn subagent_system_prompt(settings: &AppSettings, role: &str, workspace: &str) -> String {
    let mut parts = vec![format!(
        "You are a focused subagent with role '{role}' working in workspace '{workspace}'. \
         Complete the delegated task accurately using tools when needed, then return a concise, factual summary."
    )];
    parts.extend(personalization(settings));
    parts.join("\n\n")
}

/// How the agent shows the person images and files: its replies are drawn as
/// Markdown, and local paths there become pictures and links that open.
const SHOWING: &str = "Your replies are shown as Markdown. To show the user an image, write ![what it shows](path) with an absolute file path or an https address; it is drawn in the conversation. To point them at a file, write [name](absolute path); they can open it from there. read_file can open images and PDFs for you to look at.";

/// Splits system context into two cache-friendly layers:
/// 1. Static prefix (identity, instructions, workspace, date-only — stable all day)
/// 2. Semi-static memory & work-log layer (only changes when facts/work log update)
fn build_system_prompts(
    settings: &AppSettings,
    bot: Option<&BotDto>,
    all_bots: &[BotDto],
    workspace: &str,
    facts: &[FactDto],
    log: &[WorkDto],
) -> (String, Option<String>) {
    let mut static_parts = Vec::new();
    // Date-only (YYYY-MM-DD): never put HH:MM timestamps in the cached system prefix!
    let today = Local::now().format("%Y-%m-%d");

    if let Some(b) = bot {
        static_parts.push(format!(
            "You are {}, a persistent AI teammate in Nil Agent.\nJob: {}\nOlder messages before compaction checkpoints stay searchable via search_history and read_history only when needed.",
            b.name, b.job
        ));
        if !b.instructions.trim().is_empty() {
            static_parts.push(format!("Bot instructions:\n{}", b.instructions.trim()));
        }
    } else {
        static_parts.push(
            "You are Nil Agent, a calm, capable desktop AI assistant with local workspace tools."
                .into(),
        );
    }

    static_parts.extend(personalization(settings));
    static_parts.push(SHOWING.into());
    static_parts.push(format!("Date: {today}\nWorkspace: {workspace}"));

    // Layer 2: Semi-static durable memory & bot work log
    let mut mem_sections = Vec::new();
    let mut mem_lines = Vec::new();
    if settings.memory.global_memory_enabled {
        for f in prompt_facts(facts, None) {
            mem_lines.push(format!("- [Global] {}", f.text));
        }
    }
    if let Some(b) = bot {
        for f in prompt_facts(facts, Some(b.id)) {
            mem_lines.push(format!("- [{}] {}", b.name, f.text));
        }
    }
    if !mem_lines.is_empty() {
        mem_sections.push(format!("Remembered facts:\n{}", mem_lines.join("\n")));
    }

    if let Some(b) = bot {
        let teammates: Vec<String> = all_bots
            .iter()
            .filter(|other| other.id != b.id)
            .map(|other| format!("- {}: {}", other.name, tools::truncate_str(&other.job, 90)))
            .collect();
        if !teammates.is_empty() {
            mem_sections.push(format!(
                "Teammate bots (use handoff_to_bot when another bot should own a task):\n{}",
                teammates.join("\n")
            ));
        }

        let recent_work: Vec<String> = prompt_work(log, b.id)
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
    #[test]
    fn compacting_twice_in_a_row_does_nothing_the_second_time() {
        use super::{apply_compaction_checkpoint, has_something_to_compact, EntryDto, EntryKindDto};

        let said = |id: u32| Arc::new(EntryDto {
            id,
            body: EntryKindDto::Said {
                text: "hi".into(),
                files: Vec::new(),
            },
            at: None,
            read: true,
            from: None,
            reactions: Vec::new(),
            reply_to: None,
            edited: false,
        });
        for keeps_history in [true, false] {
            let mut entries: Vec<_> = (1..=8).map(said).collect();
            assert!(has_something_to_compact(&entries));
            apply_compaction_checkpoint(&mut entries, 9, "summary".into(), 4, keeps_history);
            assert!(!has_something_to_compact(&entries));
            // Once there is more to fold away, it can be done again
            entries.push(said(10));
            assert!(has_something_to_compact(&entries));
        }
    }

    #[test]
    fn a_stream_is_saved_in_the_order_it_came() {
        use super::{EntryKindDto, Out, StreamBatch, StreamDelta};

        let mut batch = StreamBatch::new(1, None, true);
        let mut id = 0;
        for delta in [
            StreamDelta::Text("I'll look.".into()),
            StreamDelta::Thinking("Searched the web\n".into()),
            // The break before the next words does not end the thought by itself
            StreamDelta::Text("\n\n".into()),
            StreamDelta::Thinking("Read a page\n".into()),
            StreamDelta::Text("\n\n".into()),
            StreamDelta::Text("Yes, they have.".into()),
        ] {
            batch.push(delta, || {
                id += 1;
                id
            });
        }
        let unsaved = batch.end("I'll look.\n\nYes, they have.");
        assert_eq!(unsaved, Some((3, "Yes, they have.".to_string())));

        let saved: Vec<(u32, String)> = batch
            .out
            .iter()
            .filter_map(|out| match out {
                Out::Save(entry) => match &entry.body {
                    EntryKindDto::Reply { text } => Some((entry.id, text.clone())),
                    EntryKindDto::Thinking { text, .. } => Some((entry.id, text.clone())),
                    _ => None,
                },
                Out::Send(_) => None,
            })
            .collect();
        assert_eq!(
            saved,
            [
                (1, "I'll look.".to_string()),
                (2, "Searched the web\nRead a page\n".to_string()),
            ]
        );
    }

    use super::*;

    #[test]
    fn subagents_work_under_the_same_personalization() {
        let mut settings = AppSettings::default();
        let bare = subagent_system_prompt(&settings, "Test Runner", "/repo");
        assert!(!bare.contains("Global instructions"));

        settings.user_name = "Sam".into();
        settings.global_instructions = "Never edit files under vendor/.".into();
        let prompt = subagent_system_prompt(&settings, "Test Runner", "/repo");
        assert!(prompt.contains("role 'Test Runner'"));
        assert!(prompt.contains("User: Sam"));
        assert!(prompt.contains("Never edit files under vendor/."));

        let (chat, _) = build_system_prompts(&settings, None, &[], "/repo", &[], &[]);
        assert!(chat.contains("User: Sam") && chat.contains("Never edit files under vendor/."));
    }

    #[test]
    fn narrow_snapshots_preserve_memory_limits_scope_and_speakers() {
        let mut state = crate::state::PersistedState::default().bootstrap;
        let mut second = state.bots[0].clone();
        second.id = 2;
        second.name = "Ada".into();
        state.bots.push(second);
        for id in 0..150 {
            state.facts.push(FactDto {
                id,
                text: format!("fact {id}"),
                bot: [None, Some(1), Some(2)][id as usize % 3],
                source: "test".into(),
            });
            state.log.push(WorkDto {
                bot: id % 2 + 1,
                day: "Wed".into(),
                at: "noon".into(),
                what: format!("work {id}"),
            });
        }
        let mut settings = state.settings.clone();
        for enabled in [false, true] {
            settings.memory.global_memory_enabled = enabled;
            for (bot, group) in [
                (None, false),
                (None, true),
                (state.bots.first(), false),
                (state.bots.first(), true),
            ] {
                let snap = prompt_snapshot(&state, &settings, bot, group);
                assert_eq!(snap.bots.len(), if group || bot.is_some() { 2 } else { 0 });
                assert_eq!(snap.log.len(), if bot.is_some() { 12 } else { 0 });
                assert_eq!(snap.facts.len(), (enabled as usize + bot.is_some() as usize) * 40);
                let expected = build_system_prompts(
                    &settings, bot, &state.bots, "/repo", &state.facts, &state.log,
                );
                assert_eq!(
                    build_system_prompts(&settings, bot, &snap.bots, "/repo", &snap.facts, &snap.log),
                    expected
                );
            }
        }
    }

    #[test]
    fn system_prompt_omits_volatile_minute_timestamp() {
        let settings = AppSettings::default();
        let (static_sys, _) = build_system_prompts(&settings, None, &[], "/repo", &[], &[]);
        assert!(static_sys.contains("Date: "));
        assert!(!static_sys.contains("Current local time:"));
    }

    #[test]
    fn pruner_protects_recent_tool_outputs_and_prunes_stale_bloat() {
        let mut msgs = vec![
            ChatMessage::user("inspect repo".into()),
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

    #[test]
    fn non_destructive_bot_checkpoint_preserves_scrollback_and_advances_replay() {
        let mk = |id: u32, text: &str| Arc::new(EntryDto {
            id,
            body: EntryKindDto::Said {
                text: text.into(),
                files: vec![],
            },
            at: None,
            read: true,
            from: None,
            reactions: vec![],
            reply_to: None,
            edited: false,
        });
        let mut entries = vec![
            mk(1, "old message 1"),
            mk(2, "old message 2"),
            mk(3, "recent message 3"),
            mk(4, "recent message 4"),
        ];
        apply_compaction_checkpoint(&mut entries, 99, "- Kept decision X".into(), 2, true);
        // Full scrollback is preserved (4 original + 1 checkpoint = 5)
        assert_eq!(entries.len(), 5);
        let settings = AppSettings::default();
        let active = assemble_turn_messages(
            &settings, None, &[], false, "/repo", replay_snapshot(&entries), &[], &[],
        );
        // Active LLM context starts at the checkpoint and does NOT include old messages 1 & 2
        let joined: String = active
            .iter()
            .filter_map(|m| match m {
                ChatMessage::User(s, _) => Some(s.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("Kept decision X"));
        assert!(joined.contains("recent message 3"));
        assert!(!joined.contains("old message 1"));
    }

    #[test]
    fn extracts_memory_lines_from_bot_compaction() {
        let raw = "- Decided on SQLite\n- Fixed auth retry\nMEMORY: User prefers snake_case config keys\n- MEMORY: Default deploy target is fly.io";
        let (summary, facts) = split_summary_and_memories(raw);
        assert!(summary.contains("Decided on SQLite"));
        assert!(!summary.contains("MEMORY:"));
        assert_eq!(
            facts,
            vec![
                "User prefers snake_case config keys",
                "Default deploy target is fly.io"
            ]
        );
    }

    #[test]
    fn group_history_attributes_teammate_replies_separately_from_self() {
        let mk_bot = |id: u32, name: &str| BotDto {
            id,
            name: name.into(),
            job: "dev".into(),
            instructions: String::new(),
            workspace: String::new(),
            color: None,
            session: id + 10,
            model: "qwen4-35b".into(),
            edit_freely: false,
            run_freely: false,
            web_freely: true,
            skill_enabled: vec![],
        };
        let bots = vec![mk_bot(1, "Atlas"), mk_bot(2, "Forge")];
        let entries = vec![
            EntryDto {
                id: 1,
                body: EntryKindDto::Said {
                    text: "@all review this".into(),
                    files: vec![],
                },
                at: None,
                read: true,
                from: None,
                reactions: vec![],
                reply_to: None,
                edited: false,
            },
            EntryDto {
                id: 2,
                body: EntryKindDto::Reply {
                    text: "Atlas here: tests look clean.".into(),
                },
                at: None,
                read: true,
                from: Some(1),
                reactions: vec![],
                reply_to: None,
                edited: false,
            },
            EntryDto {
                id: 3,
                body: EntryKindDto::Reply {
                    text: "Forge here: build script needs work.".into(),
                },
                at: None,
                read: true,
                from: Some(2),
                reactions: vec![],
                reply_to: None,
                edited: false,
            },
        ]
        .into_iter()
        .map(Arc::new)
        .collect::<Vec<_>>();

        // From Forge's perspective (bot 2), Atlas's reply is attributed as `[Atlas]: ...` (User role),
        // while Forge's own reply stays Assistant role.
        let settings = AppSettings::default();
        let msgs = assemble_turn_messages(
            &settings,
            Some(&bots[1]),
            &bots,
            true,
            "/repo",
            replay_snapshot(&entries),
            &[],
            &[],
        );
        assert!(msgs.iter().any(
            |m| matches!(m, ChatMessage::User(s, _) if s == "[Atlas]: Atlas here: tests look clean.")
        ));
        assert!(msgs
            .iter()
            .any(|m| matches!(m, ChatMessage::Assistant { text, .. } if text == "Forge here: build script needs work.")));
    }

    #[test]
    fn replay_keeps_only_visible_turns_after_the_latest_checkpoint() {
        let note = |s: &str| EntryKindDto::Note { text: s.into() };
        let entries: Vec<_> = [
            note("Compacted summary: stale"),
            EntryKindDto::Reply { text: "old".into() },
            note("Compacted summary: current"),
            EntryKindDto::Thinking { text: "private".repeat(8_192), elapsed_ms: None },
            EntryKindDto::Said { text: "你好".into(), files: vec!["a.png".into()] },
            note("status"),
            EntryKindDto::Steps { steps: vec![] },
            EntryKindDto::Reply { text: "reply".into() },
        ]
        .into_iter()
        .enumerate()
        .map(|(id, body)| EntryDto {
            id: id as u32,
            body,
            at: None,
            read: true,
            from: Some(2),
            reactions: vec![],
            reply_to: None,
            edited: false,
        })
        .map(Arc::new)
        .collect();
        let snapshot = replay_snapshot(&entries);
        assert!(matches!(
            snapshot.as_slice(),
            [
                ReplayEntry::Summary(summary),
                ReplayEntry::Said { text, files },
                ReplayEntry::Reply { text: reply, from: Some(2) },
            ] if summary == "Compacted summary: current" && text == "你好"
                && files == &["a.png"] && reply == "reply"
        ));
        assert_eq!(entries.len(), 8);
    }

    #[test]
    fn a_reply_to_picked_words_tells_the_agent_which_words() {
        assert_eq!(
            frame_quote("> the plan\n> in two parts\n\nWhy two?".into()),
            "The person is replying to this passage from one of your earlier messages:\n\n> the plan\n> in two parts\n\nWhy two?"
        );
        for text in ["hello", "> only a quote", "> a\nb", ""] {
            assert_eq!(frame_quote(text.into()), text);
        }
    }

    #[test]
    fn chat_titles_are_cleaned_of_quotes_labels_and_punctuation() {
        assert_eq!(
            clean_title("\"Grok 4.8 Release News\".").as_deref(),
            Some("Grok 4.8 Release News")
        );
        assert_eq!(
            clean_title(
                "

Title: **Rust build fixes**
extra"
            )
            .as_deref(),
            Some("Rust build fixes")
        );
        assert_eq!(clean_title("   "), None);
        assert_eq!(clean_title(&"word ".repeat(40)), None);
    }

    #[test]
    fn bot_reactions_acknowledge_gratitude_and_completion() {
        assert_eq!(
            bot_reaction_for("Thanks, that worked!", "Done."),
            Some("❤️")
        );
        assert_eq!(
            bot_reaction_for(
                "Please fix the build.",
                "The build is fixed and all tests pass."
            ),
            Some("👍")
        );
        assert_eq!(
            bot_reaction_for(
                "Can you reach the server?",
                "I am sorry, I cannot reach it."
            ),
            Some("🙏")
        );
        assert_eq!(
            bot_reaction_for("Deploy it.", "Would you like me to deploy now?"),
            Some("🤔")
        );
        assert_eq!(bot_reaction_for("List the files.", "src/README.md"), None);
        // Negations and partial words do not count.
        assert_eq!(bot_reaction_for("No thanks, leave it.", "Okay."), None);
        assert_eq!(
            bot_reaction_for("Fix the build.", "The build is not fixed yet."),
            None
        );
        assert_eq!(bot_reaction_for("Check it.", "It isn't finished."), None);
        assert_eq!(
            bot_reaction_for("Check it.", "Unfinished work remains."),
            None
        );
    }

    #[test]
    fn utility_fact_parser_strips_bullets_and_caps_at_three() {
        let raw = "1. Prefers British spelling.\n- Uses Rust 2021.\n* Runs tests before finishing.\n4. Extra fact must be dropped.";
        let facts = parse_utility_facts(raw);
        assert_eq!(facts.len(), 3);
        assert_eq!(facts[0], "Prefers British spelling.");
        assert_eq!(facts[1], "Uses Rust 2021.");
        assert_eq!(facts[2], "Runs tests before finishing.");
    }
}
