//! Reactive application store: conversations, bots, groups, schedules, skills,
//! memory, and persisted settings.
//!
//! When running inside Tauri with the backend connected, actions forward over
//! IPC (`backend.rs`) and live backend events flow into `apply_backend_event`.
//! When running standalone in a browser preview (`trunk serve`), sample data
//! and local timers keep every state interactive.

mod messaging;
pub use messaging::GROUP_SIZE;

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use leptos::{
    ev,
    leptos_dom::helpers::set_timeout_with_handle,
    prelude::*,
};

use super::models;
use crate::{
    backend::{
        self, commands, AppSettings, BackendEvent, BootstrapState, BusySendMode, ConnectionCheck,
        EntryKindDto, NamedModel, ReasoningEffort, UsageStats, CODEX_ID, OPENCODE_GO_ID,
    },
    components::{
        Act, LivePlan, Look, Model, ModelChoice, PlanStep, Progress, State, Step, Submission,
        TextStream, ThinkingStream,
    },
};

/// A lasting teammate: a name, a job, one conversation, and what it is allowed
/// to do.
#[derive(Clone)]
pub struct Bot {
    pub id: u32,
    pub name: RwSignal<String>,
    pub job: RwSignal<String>,
    /// Extra behavioral or formatting instructions appended to this bot's prompt.
    pub instructions: RwSignal<String>,
    /// Optional workspace folder override. Empty inherits the default workspace.
    pub workspace: RwSignal<String>,
    /// Its pixel mark and color.
    pub look: RwSignal<Look>,
    /// Its one conversation, in `Store::sessions`.
    pub session: u32,
    pub access: Access,
    /// One switch for each built-in skill, in the order of `Store::skills`.
    pub uses: Vec<RwSignal<bool>>,
}

/// Which model answers, and what may be done without asking.
#[derive(Clone, Copy)]
pub struct Access {
    pub model: RwSignal<String>,
    pub edit_freely: RwSignal<bool>,
    pub run_freely: RwSignal<bool>,
    pub web_freely: RwSignal<bool>,
}

impl Access {
    fn new(model: impl Into<String>, edit_freely: bool, run_freely: bool, web_freely: bool) -> Self {
        Self {
            model: RwSignal::new(model.into()),
            edit_freely: RwSignal::new(edit_freely),
            run_freely: RwSignal::new(run_freely),
            web_freely: RwSignal::new(web_freely),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Allowed,
    Always,
    Declined,
}

/// One preview action that happens once a sample request is allowed.
#[derive(Clone, Copy)]
pub struct Action {
    running: &'static str,
    done: &'static str,
    doing: &'static str,
    result: &'static str,
    output: &'static str,
}

/// The agent asking before it does something.
#[derive(Clone)]
pub struct Request {
    /// Backend correlation ID for matching an answer to a pending tool call.
    pub id: String,
    pub question: String,
    /// Optional exact shell command or target path being approved.
    pub command: Option<String>,
    /// A change to files is allowed only where the change can be seen.
    pub edits: bool,
    pub runs: bool,
    pub web: bool,
    pub external: bool,
    pub answer: Option<Answer>,
    then: &'static [Action],
    outcome: String,
    refused: String,
}

#[derive(Clone)]
pub enum Kind {
    Said {
        text: String,
        files: Vec<String>,
    },
    Reply(String),
    /// Collapsible model reasoning trace emitted during extended thinking.
    Thinking(ThinkingStream),
    /// A chat reply streaming in from the model. Bots send instant replies instead.
    Streaming(TextStream),
    /// A live-updating step-by-step checklist generated for a non-simple chat task.
    Plan(LivePlan),
    Steps(Vec<Step>),
    Change {
        file: String,
        removed: Vec<String>,
        added: Vec<String>,
        reverted: bool,
    },
    /// Inline pointer to a task-scoped subagent spawned by this run.
    Subagent {
        id: String,
        role: String,
    },
    Ask(Request),
    /// Another bot passed this on.
    Handoff {
        from: u32,
    },
    /// A schedule started here.
    Routine(String),
    /// A quiet centred status line (e.g. steering or interrupt notice).
    Note(String),
    /// The bot kept something: the fact, in `Store::facts`.
    Remembered(u32),
}

/// One message exchanged directly with a task-scoped subagent.
#[derive(Clone, PartialEq, Eq)]
pub struct SubagentNote {
    pub from_user: bool,
    pub text: String,
}

/// An ephemeral worker spawned inside a chat or bot run (e.g. Codebase Researcher, Test Runner).
#[derive(Clone, PartialEq, Eq)]
pub struct Subagent {
    pub id: String,
    pub role: String,
    pub prompt: String,
    pub model: String,
    pub state: State,
    pub detail: String,
    pub steps: Vec<Step>,
    pub messages: Vec<SubagentNote>,
    pub summary: Option<String>,
}

/// A message sent in a chat while the agent is still working.
#[derive(Clone, PartialEq, Eq)]
pub struct QueuedMessage {
    pub id: u32,
    pub text: String,
    pub files: Vec<String>,
    pub reply_to: Option<u32>,
    pub mode: BusySendMode,
}

/// A lower-priority automated or scheduled task waiting behind direct user messages in a bot.
#[derive(Clone, PartialEq, Eq)]
pub struct BackgroundTask {
    pub id: u32,
    pub routine_id: Option<u32>,
    pub label: String,
}

#[derive(Clone)]
pub struct Entry {
    pub id: u32,
    /// Raised whenever the entry changes, so that it is drawn again.
    pub revision: u32,
    pub kind: Kind,
    /// When a stretch of messaging began, where one begins here.
    pub at: Option<String>,
    /// Whether a bot has taken in what you said.
    pub read: bool,
    /// The bot that said or did it, or that you said it to. None in a chat.
    pub from: Option<u32>,
    pub reactions: Vec<Pinned>,
    /// The message this one answers.
    pub reply_to: Option<u32>,
    pub edited: bool,
}

/// An emoji put on a message, by a bot or, as None, by you.
#[derive(Clone)]
pub struct Pinned {
    pub emoji: String,
    pub by: Option<u32>,
}

/// What makes a conversation a group: its name and who is in it.
#[derive(Clone, Copy)]
pub struct Group {
    pub name: RwSignal<String>,
    pub members: RwSignal<Vec<u32>>,
}

/// The three kinds of conversation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Talk {
    Chat,
    Bot(u32),
    Group,
}

impl Entry {
    fn new(id: u32, kind: Kind) -> Self {
        Self {
            id,
            revision: 0,
            kind,
            at: None,
            read: false,
            from: None,
            reactions: Vec::new(),
            reply_to: None,
            edited: false,
        }
    }

    fn is_today(&self) -> bool {
        self.at
            .as_deref()
            .is_some_and(|at| at == "Now" || at.starts_with("Today"))
    }
}

/// One conversation and the work done in it.
#[derive(Clone)]
pub struct Session {
    pub id: u32,
    /// The bot whose conversation this is, where it is one bot's.
    pub bot: Option<u32>,
    pub group: Option<Group>,
    /// Which bot is writing, while one is.
    pub typing: Option<u32>,
    /// What a chat is about. A bot's conversation goes by the bot's name.
    pub title: String,
    pub workspace: String,
    pub when: String,
    /// Unix epoch seconds of the most recent activity in this session.
    pub updated_at: Option<i64>,
    pub files: Vec<String>,
    pub entries: Vec<Entry>,
    pub plan: Vec<PlanStep>,
    /// Ephemeral subagents spawned during this session.
    pub subagents: Vec<Subagent>,
    /// Follow-up or steering messages waiting while this chat is working.
    pub queue: Vec<QueuedMessage>,
    /// Lower-priority background/scheduled tasks waiting behind direct messages in a bot.
    pub background_queue: Vec<BackgroundTask>,
    /// Active scheduled task running in this bot, if any.
    pub active_routine: Option<(u32, String)>,
    busy: bool,
    /// What went wrong, and what to do about it.
    pub fault: Option<String>,
    /// Latest token & latency usage for this conversation.
    pub usage: Option<UsageStats>,
    /// Pinned chats stay at the top of the sidebar.
    pub pinned: bool,
    /// Optional user-assigned category / folder for organizing chats.
    pub category: Option<String>,
    /// Counts runs, so that a stopped run cannot report back later.
    run: u32,
}

impl Session {
    pub fn talk(&self) -> Talk {
        match (self.bot, self.group) {
            (Some(bot), _) => Talk::Bot(bot),
            (None, Some(_)) => Talk::Group,
            (None, None) => Talk::Chat,
        }
    }

    pub fn is_chat(&self) -> bool {
        self.talk() == Talk::Chat
    }

    pub fn entry(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub fn state(&self) -> State {
        if self.busy {
            State::Working
        } else if self.fault.is_some() {
            State::Fault
        } else if self.has_pending_request() {
            State::Waiting
        } else {
            State::Idle
        }
    }

    /// Zero-allocation check for whether any permission request is waiting.
    pub fn has_pending_request(&self) -> bool {
        self.entries
            .iter()
            .rev()
            .any(|entry| matches!(&entry.kind, Kind::Ask(r) if r.answer.is_none()))
    }

    /// The request still waiting for an answer, with the entry it is in.
    pub fn request(&self) -> Option<(u32, Request)> {
        self.entries.iter().find_map(|entry| match &entry.kind {
            Kind::Ask(request) if request.answer.is_none() => Some((entry.id, request.clone())),
            _ => None,
        })
    }

    /// The folder the work is carried out in, without the path to it.
    pub fn place(&self) -> &str {
        self.workspace
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.workspace)
    }

    pub fn changes(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e.kind, Kind::Change { .. }))
            .count()
    }

    /// Zero-allocation check for whether any step printed command output.
    pub fn has_outputs(&self) -> bool {
        self.entries.iter().any(|entry| match &entry.kind {
            Kind::Steps(steps) => steps
                .iter()
                .any(|step| step.prints() && !step.output.is_empty()),
            _ => false,
        })
    }

    /// Everything that printed something, with what it printed.
    pub fn outputs(&self) -> Vec<(String, String)> {
        self.entries
            .iter()
            .filter_map(|entry| match &entry.kind {
                Kind::Steps(steps) => Some(steps),
                _ => None,
            })
            .flatten()
            .filter(|step| step.prints() && !step.output.is_empty())
            .map(|step| (step.title.clone(), step.output.clone()))
            .collect()
    }

    /// Whether there is anything to show beside the conversation.
    pub fn has_work(&self) -> bool {
        !self.plan.is_empty()
            || !self.files.is_empty()
            || !self.subagents.is_empty()
            || self.changes() > 0
            || self.has_pending_request()
            || self.has_outputs()
    }

    /// One line saying where things stand.
    pub fn standing(&self) -> String {
        let newest = || self.entries.iter().rev().map(|e| &e.kind);
        let said = || {
            newest()
                .find_map(|kind| match kind {
                    Kind::Reply(text) => Some(text.clone()),
                    Kind::Streaming(stream) => Some(stream.text()),
                    _ => None,
                })
                .unwrap_or_default()
        };
        match self.state() {
            State::Waiting => self
                .request()
                .map(|(_, request)| request.question)
                .unwrap_or_default(),
            State::Working => newest()
                .find_map(|kind| match kind {
                    Kind::Steps(steps) => steps
                        .iter()
                        .find(|step| step.state == State::Working)
                        .map(|step| match step.detail.as_str() {
                            "" => step.title.clone(),
                            detail => format!("{} · {detail}", step.title),
                        }),
                    Kind::Plan(plan) => plan.active_title(),
                    _ => None,
                })
                .unwrap_or_else(|| "Working on it".into()),
            State::Fault => self.fault.clone().unwrap_or_default(),
            State::Idle => said(),
        }
    }
}

/// Work a bot starts on its own, at times you set.
#[derive(Clone)]
pub struct Routine {
    pub id: u32,
    pub bot: u32,
    pub name: String,
    /// Human-readable cadence summary (e.g. "Every day at 8:00").
    pub when: String,
    /// Standard 5-field cron expression for the backend scheduler.
    pub cron: String,
    pub about: String,
    pub next: String,
    pub on: RwSignal<bool>,
    /// The conversation its last run is reported in, once it has run.
    pub ran_in: Option<u32>,
    /// Timestamp or summary of the last completed run.
    pub last_run: Option<String>,
    /// Error from the last failed run, if any.
    pub last_error: Option<String>,
}

/// An explicit scope keeps Global distinct from All across the JSON boundary.
/// The filtered memory page always sends the exact IDs it showed.
#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MemorySelection {
    All,
    Global,
    Ids(HashSet<u32>),
}

#[derive(Clone)]
pub struct Fact {
    pub id: u32,
    pub text: String,
    pub source: String,
    /// The bot that remembers it. None is shared by all of them.
    pub bot: Option<u32>,
}

/// A line in a bot's work log: what it carries forward, so that its
/// conversation can go on for good without being read from the start.
#[derive(Clone)]
pub struct Work {
    pub bot: u32,
    pub day: String,
    pub at: String,
    pub what: String,
}

#[derive(Clone)]
pub struct Skill {
    #[allow(dead_code)]
    pub id: String,
    pub name: String,
    pub about: String,
    pub on: RwSignal<bool>,
}

/// Connection test status for a provider, local server, or MCP server.
#[derive(Clone, PartialEq, Eq)]
pub struct CheckStatus {
    pub key: String,
    pub state: State,
    pub message: String,
}

/// A transient status or error notification displayed over the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub id: u32,
    pub message: String,
    pub fault: bool,
}

#[derive(Clone, Copy)]
pub struct Store {
    pub bots: RwSignal<Vec<Bot>>,
    /// Every conversation: the chats, and one for each bot.
    pub sessions: RwSignal<Vec<Session>>,
    pub routines: RwSignal<Vec<Routine>>,
    pub facts: RwSignal<Vec<Fact>>,
    /// Every bot's work log, newest first.
    pub log: RwSignal<Vec<Work>>,
    pub skills: RwSignal<Vec<Skill>>,
    /// Complete persisted application settings.
    pub settings: RwSignal<AppSettings>,
    /// Live connection test states keyed by provider ID, "local", or "mcp:<id>".
    pub checks: RwSignal<Vec<CheckStatus>>,
    /// One generation per connection. Only the latest check can publish results.
    check_versions: StoredValue<HashMap<String, u64>>,
    /// Models discovered at runtime from the local model server.
    pub discovered_local_models: RwSignal<Vec<String>>,
    /// Chat models listed by OpenCode Go, loaded by its connection test.
    pub go_models: RwSignal<Vec<NamedModel>>,
    /// The models Codex lists for the signed-in plan, once it has been asked.
    pub codex_models: RwSignal<Vec<NamedModel>>,
    /// Whether the desktop Tauri shell is attached.
    pub backend_connected: RwSignal<bool>,
    /// Whether the real Rust agent backend answered `bootstrap` and owns live runs.
    pub backend_ready: RwSignal<bool>,
    /// Keep the shell behind a non-interactive first frame until the desktop
    /// has returned the user's real sessions and onboarding preference.
    pub starting: RwSignal<bool>,
    /// Whether the welcome shows in place of the app, until a first model is
    /// connected or it is skipped.
    pub welcoming: RwSignal<bool>,
    /// Transient global notifications (IPC errors, confirmations).
    pub toasts: RwSignal<Vec<Toast>>,
    /// What chats use, and what a new bot starts with.
    pub chat_access: Access,
    /// The models kept to hand, in the order they were kept.
    pub favorites: RwSignal<Vec<String>>,
    /// Provider names in the order the model picker's rail shows them.
    pub provider_order: RwSignal<Vec<String>>,
    /// The bot that is the main point of contact, if one is.
    pub primary: RwSignal<Option<u32>>,
    pub current_chat: RwSignal<u32>,
    pub current_bot: RwSignal<u32>,
    pub current_group: RwSignal<u32>,
    /// Pre-selected bot when jumping from Bot Details to Schedules -> New schedule.
    pub schedule_draft_bot: RwSignal<Option<u32>>,
    /// Signals made later belong to the app, not to whatever screen asked.
    owner: StoredValue<Owner>,
    ids: StoredValue<u32>,
    /// Per-session reactive version counters so `store.read(id, ...)` only
    /// invalidates subscribers of session `id` instead of every session in the app.
    session_ticks: StoredValue<HashMap<u32, RwSignal<u32>>>,
    /// Shared memoized model catalog rebuilt only when discovered/Go/Codex/custom models change.
    catalog_memo: Memo<Vec<Model>>,
    /// True while hydrating backend bootstrap state so settings aren't written right back to disk.
    hydrating: StoredValue<bool>,
    /// Current wall-clock epoch seconds, updated every minute so relative timestamps age live.
    clock: RwSignal<i64>,
}

/// The sample bots, and the conversation of each.
const CHIEF: u32 = 1;
const ENGINEER: u32 = 2;
const ARCHIVIST: u32 = 3;
const WATCH: u32 = 4;
const CHIEF_SESSION: u32 = 11;
const ENGINEER_SESSION: u32 = 12;
const ARCHIVIST_SESSION: u32 = 13;
/// Where the nightly report failed.
const WATCH_SESSION: u32 = 14;
/// A sample group of bots.
const RELEASE_GROUP: u32 = 15;

const UNREACHED: &str =
    "Nothing answered at localhost:11434. Check that your model server is running.";

impl Store {
    pub fn new() -> Self {
        let in_tauri = backend::is_tauri();
        let initial_settings = backend::load_local_settings();
        // The desktop app decides once its settings have loaded
        let welcome_now = !in_tauri && needs_welcome(&initial_settings);
        let default_workspace = initial_settings.default_workspace.clone();
        let chat_access = Access::new(
            initial_settings.default_model.clone(),
            initial_settings.permissions.edit_freely,
            initial_settings.permissions.run_freely,
            initial_settings.permissions.web_freely,
        );
        let favorites = RwSignal::new(initial_settings.favorites.clone());
        let provider_order = RwSignal::new(initial_settings.provider_order.clone());
        let settings = RwSignal::new(initial_settings);

        let discovered_local_models = RwSignal::new(Vec::<String>::new());
        let go_models = RwSignal::new(Vec::<NamedModel>::new());
        let codex_models = RwSignal::new(Vec::<NamedModel>::new());
        let custom_models_memo = Memo::new(move |_| settings.with(|s| s.custom_models.clone()));
        let catalog_memo = Memo::new(move |_| {
            discovered_local_models.with(|local| {
                go_models.with(|go| {
                    codex_models.with(|codex| {
                        custom_models_memo
                            .with(|custom| models::catalog(local, go, codex, custom))
                    })
                })
            })
        });

        let skill = |id: &str, name: &str, about: &str, on| Skill {
            id: id.into(),
            name: name.into(),
            about: about.into(),
            on: RwSignal::new(on),
        };
        // In Tauri desktop mode, skip allocating/mounting sample preview data and leaked
        // watch_* Effects that would be thrown away milliseconds later when `bootstrap` resolves.
        let initial_sessions = if in_tauri {
            Vec::new()
        } else {
            sample_sessions(&default_workspace)
        };
        let initial_facts = if in_tauri {
            Vec::new()
        } else {
            sample_facts()
        };
        let initial_log = if in_tauri {
            Vec::new()
        } else {
            sample_log()
        };
        let initial_skills = if in_tauri {
            Vec::new()
        } else {
            vec![
                skill(
                    "files",
                    "Files",
                    "Read, search and edit files in the workspace.",
                    true,
                ),
                skill(
                    "terminal",
                    "Terminal",
                    "Run commands and read what they print.",
                    true,
                ),
                skill(
                    "web_search",
                    "Web search",
                    "Look things up and cite where they came from.",
                    true,
                ),
                skill("browser", "Browser", "Open pages and fill in forms.", false),
                skill(
                    "messages",
                    "Messages",
                    "Send you updates in a chat app.",
                    false,
                ),
                skill(
                    "schedules",
                    "Schedules",
                    "Start work at times you set.",
                    true,
                ),
            ]
        };
        let hydrating = StoredValue::new(false);
        let clock = RwSignal::new(now_unix_secs());
        #[cfg(target_arch = "wasm32")]
        {
            leptos::leptos_dom::helpers::set_interval(
                move || {
                    let _ = clock.try_set(now_unix_secs());
                },
                Duration::from_secs(60),
            );
        }
        let store = Self {
            bots: RwSignal::new(Vec::new()),
            sessions: RwSignal::new(initial_sessions),
            routines: RwSignal::new(Vec::new()),
            facts: RwSignal::new(initial_facts),
            log: RwSignal::new(initial_log),
            skills: RwSignal::new(initial_skills),
            settings,
            checks: RwSignal::new(Vec::new()),
            check_versions: StoredValue::new(HashMap::new()),
            discovered_local_models,
            go_models,
            codex_models,
            backend_connected: RwSignal::new(in_tauri),
            backend_ready: RwSignal::new(false),
            starting: RwSignal::new(in_tauri),
            welcoming: RwSignal::new(welcome_now),
            toasts: RwSignal::new(Vec::new()),
            chat_access,
            favorites,
            provider_order,
            primary: RwSignal::new(if in_tauri { None } else { Some(CHIEF) }),
            current_chat: RwSignal::new(1),
            current_bot: RwSignal::new(CHIEF),
            current_group: RwSignal::new(RELEASE_GROUP),
            schedule_draft_bot: RwSignal::new(None),
            owner: StoredValue::new(Owner::current().expect("a store is made inside the app")),
            ids: StoredValue::new(1000),
            session_ticks: StoredValue::new(HashMap::new()),
            catalog_memo,
            hydrating,
            clock,
        };

        // Debounced settings persistence: skips initial mount & hydrate() so boot fires
        // zero redundant SAVE_SETTINGS IPCs, and coalesces rapid keystrokes in Settings.
        let pending_save = StoredValue::new(None::<TimeoutHandle>);
        let save_dirty = StoredValue::new(false);
        let flush_settings = move || {
            if let Some(handle) = pending_save.try_update_value(Option::take).flatten() {
                handle.clear();
            }
            if save_dirty.try_get_value() == Some(true) {
                let _ = save_dirty.try_set_value(false);
                if let Some(snapshot) = settings.try_get_untracked() {
                    backend::save_local_settings(&snapshot);
                }
            }
        };
        let _flush_unload = window_event_listener(ev::beforeunload, move |_| flush_settings());
        let _flush_hide = window_event_listener(ev::pagehide, move |_| flush_settings());
        Effect::new(move |prev: Option<()>| {
            settings.track();
            if prev.is_none() || hydrating.get_value() {
                return;
            }
            if in_tauri && !store.backend_ready.get_untracked() {
                return;
            }
            let _ = save_dirty.try_set_value(true);
            if let Some(handle) = pending_save.try_update_value(Option::take).flatten() {
                handle.clear();
            }
            if let Ok(handle) = set_timeout_with_handle(
                move || flush_settings(),
                Duration::from_millis(250),
            ) {
                let _ = pending_save.try_set_value(Some(handle));
            }
        });

        // Keep chat_access & favorites synchronized into persisted settings (only mutate when different!)
        Effect::new(move |prev: Option<()>| {
            let model = chat_access.model.get();
            let edit = chat_access.edit_freely.get();
            let run = chat_access.run_freely.get();
            let web = chat_access.web_freely.get();
            let favs = favorites.get();
            let order = provider_order.get();
            if prev.is_none() || hydrating.get_value() {
                return;
            }
            let needs_update = settings.with_untracked(|s| {
                s.default_model != model
                    || s.permissions.edit_freely != edit
                    || s.permissions.run_freely != run
                    || s.permissions.web_freely != web
                    || s.favorites != favs
                    || s.provider_order != order
            });
            if needs_update {
                settings.update(|s| {
                    s.default_model = model;
                    s.permissions.edit_freely = edit;
                    s.permissions.run_freely = run;
                    s.permissions.web_freely = web;
                    s.favorites = favs;
                    s.provider_order = order;
                });
            }
        });

        // Sync primary bot changes to backend
        let store_for_primary = store;
        Effect::new(move |prev: Option<Option<u32>>| {
            let now = store_for_primary.primary.get();
            if prev.is_some() && prev != Some(now) && !hydrating.get_value() {
                store_for_primary.dispatch(
                    commands::SET_PRIMARY_BOT,
                    serde_json::json!({ "bot_id": now }),
                );
            }
            now
        });

        // Subscribe to real Tauri backend events and hydrate saved state when running in desktop shell
        if in_tauri {
            let store_for_events = store;
            backend::listen(commands::BACKEND_EVENT_CHANNEL, move |event| {
                store_for_events.apply_backend_event(event);
            });
            backend::forward_file_drops();
            let store_for_boot = store;
            wasm_bindgen_futures::spawn_local(async move {
                match backend::invoke::<_, BootstrapState>(
                    commands::BOOTSTRAP,
                    &serde_json::json!({}),
                )
                .await
                {
                    Ok(state) => store_for_boot.hydrate(state),
                    Err(_) => {
                        // Fall back to loading settings alone while backend bootstrap is not yet built
                        if let Ok(loaded) = backend::invoke::<_, AppSettings>(
                            commands::LOAD_SETTINGS,
                            &serde_json::json!({}),
                        )
                        .await
                        {
                            store_for_boot.apply_settings(loaded);
                        }
                    }
                }
                store_for_boot.starting.set(false);
            });
            return store;
        }

        // Browser preview only: sync built-in skill toggles & populate sample team/routines
        for skill in store.skills.get_untracked() {
            store.watch_skill(skill.id, skill.on);
        }

        let team = vec![
            store.make_bot(
                CHIEF,
                CHIEF_SESSION,
                "Chief",
                "Your main point of contact. Keeps track of everything, and hands work to the bot best placed to do it.",
                "",
                models::SONNET,
                &[0, 1, 2, 5],
            ),
            store.make_bot(
                ENGINEER,
                ENGINEER_SESSION,
                "Engineer",
                "Looks after the code in your workspace and keeps its tests honest.",
                &default_workspace,
                models::ASTRA,
                &[0, 1],
            ),
            store.make_bot(
                ARCHIVIST,
                ARCHIVIST_SESSION,
                "Archivist",
                "Reads, files and indexes your notes and documents.",
                "~/notes",
                models::NEON,
                &[0],
            ),
            store.make_bot(
                WATCH,
                WATCH_SESSION,
                "Watch",
                "Keeps an eye on dependencies and nightly checks, and reports what changed.",
                "",
                models::QWEN,
                &[1, 2, 5],
            ),
        ];
        // Colors that tell the sample bots apart at a glance
        for (bot, color) in team
            .iter()
            .zip(["#7fafd4", "#4fd992", "#b197fc", "#f472b6"])
        {
            if let Some(look) = bot.look.get_untracked().colored(color) {
                bot.look.set(look);
            }
        }
        store.bots.set(team);
        store.routines.set(vec![
            store.make_routine(
                1,
                CHIEF,
                ["Morning summary", "Every day at 8:00", "tomorrow 8:00"],
                "0 8 * * *",
                "Sum up what changed in your projects overnight.",
                true,
                Some(CHIEF_SESSION),
                Some("Today 8:00"),
                None,
            ),
            store.make_routine(
                2,
                WATCH,
                ["Dependency check", "Mondays at 9:00", "Monday 9:00"],
                "0 9 * * 1",
                "Look for newer versions and say which are safe to take.",
                false,
                None,
                None,
                None,
            ),
            store.make_routine(
                3,
                WATCH,
                ["Nightly report", "Every day at 23:00", "tonight 23:00"],
                "0 23 * * *",
                "Report dependency updates and failing checks.",
                true,
                Some(WATCH_SESSION),
                Some("Yesterday 23:00"),
                Some("Didn’t run last night: the model server did not answer."),
            ),
        ]);
        store
    }

    #[allow(clippy::too_many_arguments)]
    fn make_bot(
        &self,
        id: u32,
        session: u32,
        name: &str,
        job: &str,
        workspace: &str,
        model: &str,
        uses: &[usize],
    ) -> Bot {
        let count = self.skills.with_untracked(Vec::len);
        let (edit, run, web) = untrack(|| {
            let chat = self.chat_access;
            (
                chat.edit_freely.get(),
                chat.run_freely.get(),
                chat.web_freely.get(),
            )
        });
        self.owner.get_value().with(|| {
            let bot = Bot {
                id,
                name: RwSignal::new(name.into()),
                job: RwSignal::new(job.into()),
                instructions: RwSignal::new(String::new()),
                workspace: RwSignal::new(workspace.into()),
                look: RwSignal::new(Look::suggested(name)),
                session,
                access: Access::new(model, edit, run, web),
                uses: (0..count)
                    .map(|i| RwSignal::new(uses.contains(&i)))
                    .collect(),
            };
            self.watch_bot(&bot);
            bot
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn make_routine(
        &self,
        id: u32,
        bot: u32,
        [name, when, next]: [&str; 3],
        cron: &str,
        about: &str,
        on: bool,
        ran_in: Option<u32>,
        last_run: Option<&str>,
        last_error: Option<&str>,
    ) -> Routine {
        self.owner.get_value().with(|| {
            let on = RwSignal::new(on);
            self.watch_routine(id, on);
            Routine {
                id,
                bot,
                name: name.into(),
                when: when.into(),
                cron: cron.into(),
                about: about.into(),
                next: next.into(),
                on,
                ran_in,
                last_run: last_run.map(str::to_string),
                last_error: last_error.map(str::to_string),
            }
        })
    }

    /// A new id. The interface's ids are odd and the backend's even, so that
    /// the two, counting at the same time, never hand out the same one.
    fn next_id(&self) -> u32 {
        self.ids.update_value(|id| *id = next_odd(*id));
        self.ids.get_value()
    }

    /// Shows a transient notification toast that auto-dismisses after a few seconds.
    pub fn toast(&self, message: impl Into<String>, fault: bool) {
        let id = self.next_id();
        let message = message.into();
        if message.trim().is_empty() {
            return;
        }
        self.toasts.update(|all| {
            all.push(Toast { id, message, fault });
            if all.len() > 4 {
                all.remove(0);
            }
        });
        let store = *self;
        set_timeout(
            move || store.dismiss_toast(id),
            Duration::from_millis(if fault { 6000 } else { 3200 }),
        );
    }

    pub fn dismiss_toast(&self, id: u32) {
        self.toasts.update(|all| all.retain(|t| t.id != id));
    }

    /// Fires a typed Tauri command once the real backend has hydrated.
    pub(super) fn dispatch(&self, command: &'static str, payload: serde_json::Value) {
        if !self.backend_ready.get_untracked() {
            return;
        }
        let store = *self;
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(err) = backend::invoke::<_, serde_json::Value>(command, &payload).await {
                store.toast(format!("{command}: {err}"), true);
            }
        });
    }

    /// Watches a bot's editable signals and syncs edits to the backend (debounced).
    fn watch_bot(&self, bot: &Bot) {
        let store = *self;
        let id = bot.id;
        let name = bot.name;
        let job = bot.job;
        let instructions = bot.instructions;
        let workspace = bot.workspace;
        let look = bot.look;
        let access = bot.access;
        let uses = bot.uses.clone();
        let pending = StoredValue::new(None::<TimeoutHandle>);
        Effect::new(move |prev: Option<()>| {
            let payload = serde_json::json!({
                "id": id,
                "name": name.get(),
                "job": job.get(),
                "instructions": instructions.get(),
                "workspace": workspace.get(),
                "color": look.get().hex(),
                "model": access.model.get(),
                "edit_freely": access.edit_freely.get(),
                "run_freely": access.run_freely.get(),
                "web_freely": access.web_freely.get(),
                "skill_enabled": uses.iter().map(|s| s.get()).collect::<Vec<_>>(),
            });
            if prev.is_some() {
                if let Some(handle) = pending.try_update_value(Option::take).flatten() {
                    handle.clear();
                }
                if let Ok(handle) = set_timeout_with_handle(
                    move || store.dispatch(commands::UPDATE_BOT, payload),
                    Duration::from_millis(250),
                ) {
                    let _ = pending.try_set_value(Some(handle));
                }
            }
        });
    }

    pub(super) fn watch_group(&self, id: u32, group: Group) {
        let store = *self;
        let pending = StoredValue::new(None::<TimeoutHandle>);
        Effect::new(move |prev: Option<()>| {
            let payload = serde_json::json!({
                "id": id,
                "name": group.name.get(),
                "members": group.members.get(),
            });
            if prev.is_some() {
                if let Some(handle) = pending.try_update_value(Option::take).flatten() {
                    handle.clear();
                }
                if let Ok(handle) = set_timeout_with_handle(
                    move || store.dispatch(commands::UPDATE_GROUP, payload),
                    Duration::from_millis(250),
                ) {
                    let _ = pending.try_set_value(Some(handle));
                }
            }
        });
    }

    fn watch_routine(&self, id: u32, on: RwSignal<bool>) {
        let store = *self;
        Effect::new(move |prev: Option<bool>| {
            let now = on.get();
            if prev.is_some() && prev != Some(now) {
                store.dispatch(
                    commands::TOGGLE_SCHEDULE,
                    serde_json::json!({ "id": id, "on": now }),
                );
            }
            now
        });
    }

    fn watch_skill(&self, id: String, on: RwSignal<bool>) {
        let store = *self;
        Effect::new(move |prev: Option<bool>| {
            let now = on.get();
            if prev.is_some() && prev != Some(now) {
                store.dispatch(
                    commands::TOGGLE_SKILL,
                    serde_json::json!({ "id": id, "on": now }),
                );
            }
            now
        });
    }

    /// Opens a workspace file in the OS editor when running inside Tauri.
    pub fn open_file(&self, workspace: String, file: String) {
        if !backend::is_tauri() {
            return;
        }
        wasm_bindgen_futures::spawn_local(async move {
            let _ = backend::invoke::<_, serde_json::Value>(
                commands::OPEN_FILE,
                &serde_json::json!({ "workspace": workspace, "file": file }),
            )
            .await;
        });
    }

    /// Replaces local preview data with live state loaded from the Rust backend.
    pub fn hydrate(&self, state: BootstrapState) {
        self.hydrating.set_value(true);
        // New ids start above every one already in use, so that nothing new
        // takes the place of something kept, as a new chat once took an old one's
        let highest = highest_id(&state);
        self.ids.update_value(|id| *id = (*id).max(highest));
        let owner = self.owner.get_value();
        self.welcoming.set(needs_welcome(&state.settings));
        self.apply_settings(state.settings);
        let skills: Vec<Skill> = owner.with(|| {
            state
                .skills
                .into_iter()
                .map(|sk| {
                    let on = RwSignal::new(sk.on);
                    self.watch_skill(sk.id.clone(), on);
                    Skill {
                        id: sk.id,
                        name: sk.name,
                        about: sk.about,
                        on,
                    }
                })
                .collect()
        });
        if !skills.is_empty() {
            self.skills.set(skills);
        }
        let bots: Vec<Bot> = owner.with(|| {
            state
                .bots
                .into_iter()
                .map(|b| {
                    let mut look = Look::suggested(&b.name);
                    if let Some(hex) = b.color.as_deref() {
                        if let Some(colored) = look.colored(hex) {
                            look = colored;
                        }
                    }
                    let bot = Bot {
                        id: b.id,
                        name: RwSignal::new(b.name),
                        job: RwSignal::new(b.job),
                        instructions: RwSignal::new(b.instructions),
                        workspace: RwSignal::new(b.workspace),
                        look: RwSignal::new(look),
                        session: b.session,
                        access: Access::new(b.model, b.edit_freely, b.run_freely, b.web_freely),
                        uses: b.skill_enabled.into_iter().map(RwSignal::new).collect(),
                    };
                    self.watch_bot(&bot);
                    bot
                })
                .collect()
        });
        let active_sessions: HashSet<u32> = state.active_sessions.into_iter().collect();
        let sessions: Vec<Session> = owner.with(|| {
            state
                .sessions
                .into_iter()
                .map(|s| {
                    let group = (!s.group_members.is_empty()).then(|| {
                        let g = Group {
                            name: RwSignal::new(s.group_name.unwrap_or_default()),
                            members: RwSignal::new(s.group_members),
                        };
                        self.watch_group(s.id, g);
                        g
                    });
                    let entries = s
                        .entries
                        .into_iter()
                        .map(|e| {
                            let kind = match e.body {
                                EntryKindDto::Said { text, files } => Kind::Said { text, files },
                                EntryKindDto::Reply { text } => Kind::Reply(text),
                                EntryKindDto::Thinking { text, elapsed_ms } => {
                                    let block = ThinkingStream::new();
                                    block.push(text);
                                    block.finish(elapsed_ms);
                                    Kind::Thinking(block)
                                }
                                EntryKindDto::Steps { steps } => Kind::Steps(
                                    steps
                                        .into_iter()
                                        .map(|st| Step {
                                            title: st.title,
                                            detail: st.detail,
                                            state: match st.state.as_str() {
                                                "working" => State::Working,
                                                "waiting" => State::Waiting,
                                                "fault" => State::Fault,
                                                _ => State::Idle,
                                            },
                                            input: st.input,
                                            output: st.output,
                                            tool: st.tool,
                                        })
                                        .collect(),
                                ),
                                EntryKindDto::Change {
                                    file,
                                    removed,
                                    added,
                                    reverted,
                                } => Kind::Change {
                                    file,
                                    removed,
                                    added,
                                    reverted,
                                },
                                EntryKindDto::Subagent { subagent_id, role } => Kind::Subagent {
                                    id: subagent_id,
                                    role,
                                },
                                EntryKindDto::Ask {
                                    request_id,
                                    question,
                                    command,
                                    edits,
                                    runs,
                                    web,
                                    answer,
                                } => Kind::Ask(Request {
                                    id: request_id,
                                    question,
                                    command,
                                    edits,
                                    runs,
                                    web,
                                    external: false,
                                    answer: answer.as_deref().and_then(|a| match a {
                                        "allow_once" => Some(Answer::Allowed),
                                        "always_allow" => Some(Answer::Always),
                                        "decline" => Some(Answer::Declined),
                                        _ => None,
                                    }),
                                    then: &[],
                                    outcome: String::new(),
                                    refused: String::new(),
                                }),
                                EntryKindDto::Handoff { from } => Kind::Handoff { from },
                                EntryKindDto::Routine { name } => Kind::Routine(name),
                                EntryKindDto::Note { text } => Kind::Note(text),
                                EntryKindDto::Remembered { fact_id } => Kind::Remembered(fact_id),
                            };
                            Entry {
                                id: e.id,
                                revision: 0,
                                kind,
                                at: e.at,
                                read: e.read,
                                from: e.from,
                                reactions: e
                                    .reactions
                                    .into_iter()
                                    .map(|r| Pinned {
                                        emoji: r.emoji,
                                        by: r.by,
                                    })
                                    .collect(),
                                reply_to: e.reply_to,
                                edited: e.edited,
                            }
                        })
                        .collect();
                    let plan = s
                        .plan
                        .into_iter()
                        .map(|p| PlanStep {
                            title: p.title,
                            progress: match p.state.as_str() {
                                "done" => Progress::Done,
                                "now" => Progress::Now,
                                _ => Progress::Next,
                            },
                        })
                        .collect();
                    let subagents = s
                        .subagents
                        .into_iter()
                        .map(|sa| Subagent {
                            id: sa.id,
                            role: sa.role,
                            prompt: sa.prompt,
                            model: sa.model,
                            state: parse_state(&sa.state),
                            detail: sa.detail,
                            steps: sa
                                .steps
                                .into_iter()
                                .map(|st| Step {
                                    title: st.title,
                                    detail: st.detail,
                                    state: parse_state(&st.state),
                                    input: st.input,
                                    output: st.output,
                                    tool: st.tool,
                                })
                                .collect(),
                            messages: sa
                                .messages
                                .into_iter()
                                .map(|m| SubagentNote {
                                    from_user: m.from_user,
                                    text: m.text,
                                })
                                .collect(),
                            summary: sa.summary,
                        })
                        .collect();
                    Session {
                        id: s.id,
                        bot: s.bot,
                        group,
                        typing: None,
                        title: s.title,
                        workspace: s.workspace,
                        when: s.when,
                        updated_at: s.updated_at,
                        files: s.files,
                        entries,
                        plan,
                        subagents,
                        queue: Vec::new(),
                        background_queue: Vec::new(),
                        active_routine: None,
                        busy: active_sessions.contains(&s.id),
                        fault: s.fault,
                        usage: s.usage,
                        pinned: s.pinned,
                        category: s.category,
                        run: 0,
                    }
                })
                .collect()
        });
        let routines: Vec<Routine> = owner.with(|| {
            state
                .routines
                .into_iter()
                .map(|r| {
                    let on = RwSignal::new(r.on);
                    self.watch_routine(r.id, on);
                    Routine {
                        id: r.id,
                        bot: r.bot,
                        name: r.name,
                        when: r.when,
                        cron: r.cron,
                        about: r.about,
                        next: r.next,
                        on,
                        ran_in: r.ran_in,
                        last_run: r.last_run,
                        last_error: r.last_error,
                    }
                })
                .collect()
        });
        let facts: Vec<Fact> = state
            .facts
            .into_iter()
            .map(|f| Fact {
                id: f.id,
                text: f.text,
                source: f.source,
                bot: f.bot,
            })
            .collect();
        let log: Vec<Work> = state
            .log
            .into_iter()
            .map(|w| Work {
                bot: w.bot,
                day: w.day,
                at: w.at,
                what: w.what,
            })
            .collect();

        self.bots.set(bots);
        self.sessions.set(sessions);
        // Wake any view already subscribed to a per-session tick
        self.bump_all_session_ticks();
        self.routines.set(routines);
        self.facts.set(facts);
        self.log.set(log);
        self.primary.set(state.primary_bot);
        self.hydrating.set_value(false);
        self.backend_ready.set(true);
        if self
            .settings
            .with_untracked(|s| s.local_server.auto_discover)
        {
            self.auto_discover_local_models();
        }
        self.auto_load_go_models();
    }

    /// Keeps the context windows a provider reported for its models, so each
    /// chat's meter and compaction measure against its own model's window.
    fn learn_windows(&self, windows: std::collections::BTreeMap<String, u32>) {
        let new = self.settings.with_untracked(|s| {
            windows
                .iter()
                .any(|(model, tokens)| s.model_windows.get(model) != Some(tokens))
        });
        if new {
            self.settings.update(|s| s.model_windows.extend(windows));
        }
    }

    /// How many tokens `model` can hold: what its provider reported, or the
    /// fallback from Settings.
    pub fn context_window(&self, model: &str) -> u32 {
        self.settings.with(|s| s.context_window(model))
    }

    /// Quietly loads the model lists of OpenCode Go and Codex on startup, when
    /// each is set up, so the picker shows what each actually offers.
    fn auto_load_go_models(&self) {
        if !backend::is_tauri() {
            return;
        }
        let listed = self.settings.with_untracked(|s| {
            s.providers
                .iter()
                .filter(|p| {
                    (p.id == OPENCODE_GO_ID || p.id == CODEX_ID) && p.is_configured()
                })
                .cloned()
                .collect::<Vec<_>>()
        });
        for provider in listed {
            let store = *self;
            let version = self.next_check(&provider.id);
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(res) = backend::invoke::<_, ConnectionCheck>(
                    commands::TEST_PROVIDER,
                    &serde_json::json!({ "provider": provider }),
                )
                .await
                {
                    if res.ok && store.current_check(&provider.id, version) {
                        if provider.id == CODEX_ID {
                            store.codex_models.set(res.named_models);
                        } else {
                            store.go_models.set(res.named_models);
                        }
                        store.learn_windows(res.windows);
                        store.set_check(&provider.id, State::Idle, res.message);
                    }
                }
            });
        }
    }

    /// Quietly probes the local model server on startup when `auto_discover` is enabled.
    /// Looks at the local models again, quietly, so that their windows follow
    /// a change to the local context length.
    pub fn refresh_local_windows(&self) {
        self.auto_discover_local_models();
    }

    fn auto_discover_local_models(&self) {
        if !backend::is_tauri() {
            return;
        }
        let local_cfg = self.settings.with_untracked(|s| s.local_server.clone());
        if local_cfg.base_url.trim().is_empty() {
            return;
        }
        if self.checks.with_untracked(|all| all.iter().any(|c| c.key == "local" && c.state == State::Working)) {
            return;
        }
        let store = *self;
        let version = self.next_check("local");
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(res) = backend::invoke::<_, ConnectionCheck>(
                commands::DISCOVER_LOCAL_MODELS,
                &serde_json::json!({ "config": local_cfg }),
            )
            .await
            {
                if res.ok && store.current_check("local", version) {
                    let count = res.models.len();
                    store.discovered_local_models.set(res.models);
                    store.learn_windows(res.windows);
                    let msg = if count > 0 {
                        format!("Connected · {count} {} available", if count == 1 { "model" } else { "models" })
                    } else {
                        res.message
                    };
                    store.set_check("local", State::Idle, msg);
                }
            }
        });
    }

    // ---------- Settings & Models ----------

    pub fn default_workspace(&self) -> String {
        self.settings.with(|s| s.default_workspace.clone())
    }

    pub fn send_on_enter(&self) -> Signal<bool> {
        let settings = self.settings;
        Signal::derive(move || settings.with(|s| s.send_on_enter))
    }

    pub fn busy_chat_mode(&self) -> Signal<BusySendMode> {
        let settings = self.settings;
        Signal::derive(move || settings.with(|s| s.busy_chat_mode))
    }

    pub fn all_models(&self) -> Signal<Vec<Model>> {
        self.catalog_memo.into()
    }

    pub fn model_name(&self, id: &str) -> String {
        self.catalog_memo.with(|catalog| models::name_in(catalog, id))
    }

    pub fn is_local_model(&self, id: &str) -> bool {
        self.catalog_memo
            .with(|catalog| models::is_local_in(catalog, id))
    }

    /// If `model_id` uses a provider that is switched off or has no key yet, says
    /// which, so the UI can guide the user to Settings.
    pub fn missing_provider_for(&self, model_id: &str) -> Option<String> {
        let provider_id = self
            .catalog_memo
            .with(|catalog| models::provider_id_for(catalog, model_id))?;
        self.settings.with(|s| {
            let provider = s.providers.iter().find(|p| p.id == provider_id)?;
            if provider.is_configured() {
                None
            } else if !provider.enabled {
                Some(format!("{} is switched off.", provider.name))
            } else {
                Some(format!("{} has no API key saved yet.", provider.name))
            }
        })
    }

    pub fn apply_settings(&self, next: AppSettings) {
        self.chat_access.model.set(next.default_model.clone());
        self.chat_access
            .edit_freely
            .set(next.permissions.edit_freely);
        self.chat_access
            .run_freely
            .set(next.permissions.run_freely);
        self.chat_access
            .web_freely
            .set(next.permissions.web_freely);
        self.favorites.set(next.favorites.clone());
        self.provider_order.set(next.provider_order.clone());
        self.settings.set(next);
    }

    pub fn reset_settings(&self) {
        self.check_versions.update_value(|versions| {
            for version in versions.values_mut() {
                *version = version.wrapping_add(1);
            }
        });
        self.go_models.set(Vec::new());
        self.codex_models.set(Vec::new());
        self.discovered_local_models.set(Vec::new());
        self.apply_settings(AppSettings::default());
        self.checks.set(Vec::new());
    }

    fn next_check(&self, key: &str) -> u64 {
        self.check_versions.try_update_value(|versions| {
            let version = versions.entry(key.to_string()).or_default();
            *version = version.wrapping_add(1);
            *version
        }).unwrap_or_default()
    }

    fn current_check(&self, key: &str, version: u64) -> bool {
        self.check_versions.with_value(|versions| versions.get(key) == Some(&version))
    }

    /// A saved check and its model list describe a specific key or server.
    /// Retire in-flight requests too, even if the old value is pasted back.
    pub fn invalidate_check(&self, key: &str) {
        self.next_check(key);
        self.checks.update(|all| all.retain(|check| check.key != key));
        match key {
            OPENCODE_GO_ID => self.go_models.set(Vec::new()),
            CODEX_ID => self.codex_models.set(Vec::new()),
            "local" => self.discovered_local_models.set(Vec::new()),
            _ => {}
        }
    }

    pub fn check_status(&self, key: &str) -> Option<CheckStatus> {
        self.checks
            .with(|all| all.iter().find(|c| c.key == key).cloned())
    }

    fn set_check(&self, key: &str, state: State, message: impl Into<String>) {
        let key = key.to_string();
        let message = message.into();
        self.checks.update(|all| {
            if let Some(existing) = all.iter_mut().find(|c| c.key == key) {
                existing.state = state;
                existing.message = message;
            } else {
                all.push(CheckStatus {
                    key,
                    state,
                    message,
                });
            }
        });
    }

    /// Tests connectivity to a configured cloud provider.
    pub fn test_provider(&self, provider_id: String) {
        let provider = self.settings.with_untracked(|s| {
            s.providers
                .iter()
                .find(|p| p.id == provider_id)
                .cloned()
        });
        let Some(provider) = provider else { return };
        if !provider.kind.is_program() && provider.api_key.trim().is_empty() {
            self.set_check(&provider_id, State::Fault, "Enter an API key first");
            return;
        }
        let store = *self;
        let version = self.next_check(&provider_id);
        self.set_check(&provider_id, State::Working, "Testing connection…");
        if backend::is_tauri() {
            wasm_bindgen_futures::spawn_local(async move {
                let result = backend::invoke::<_, ConnectionCheck>(
                    commands::TEST_PROVIDER,
                    &serde_json::json!({ "provider": provider }),
                )
                .await;
                if !store.current_check(&provider_id, version) {
                    return;
                }
                match result {
                    Ok(res) if res.ok => {
                        if provider_id == OPENCODE_GO_ID {
                            store.go_models.set(res.named_models);
                        } else if provider_id == CODEX_ID {
                            store.codex_models.set(res.named_models);
                        }
                        store.learn_windows(res.windows);
                        let detail = res
                            .latency_ms
                            .map(|ms| format!("{} · {ms} ms", res.message))
                            .unwrap_or(res.message);
                        store.set_check(&provider_id, State::Idle, detail);
                    }
                    Ok(res) => store.set_check(&provider_id, State::Fault, res.message),
                    Err(err) => store.set_check(&provider_id, State::Fault, err),
                }
            });
        } else {
            set_timeout(
                move || {
                    if !store.current_check(&provider_id, version) {
                        return;
                    }
                    let note = if provider.kind.is_program() {
                        "Checked by the desktop app"
                    } else {
                        "Key saved · ready for backend check"
                    };
                    store.set_check(&provider_id, State::Idle, note);
                },
                Duration::from_millis(450),
            );
        }
    }

    /// Tests connectivity to the local model server and discovers available models.
    pub fn test_local_server(&self) {
        let local_cfg = self.settings.with_untracked(|s| s.local_server.clone());
        if local_cfg.base_url.trim().is_empty() {
            self.set_check("local", State::Fault, "Enter a server address first");
            return;
        }
        let store = *self;
        let version = self.next_check("local");
        self.set_check("local", State::Working, "Checking server…");
        if backend::is_tauri() {
            wasm_bindgen_futures::spawn_local(async move {
                let result = backend::invoke::<_, ConnectionCheck>(
                    commands::DISCOVER_LOCAL_MODELS,
                    &serde_json::json!({ "config": local_cfg }),
                )
                .await;
                if !store.current_check("local", version) {
                    return;
                }
                match result {
                    Ok(res) if res.ok => {
                        let count = res.models.len();
                        store.discovered_local_models.set(res.models);
                        store.learn_windows(res.windows);
                        let msg = if count > 0 {
                            format!("Connected · {count} {} available", if count == 1 { "model" } else { "models" })
                        } else {
                            res.message
                        };
                        store.set_check("local", State::Idle, msg);
                        store.edit(WATCH_SESSION, |s| s.fault = None);
                    }
                    Ok(res) => store.set_check("local", State::Fault, res.message),
                    Err(err) => store.set_check("local", State::Fault, err),
                }
            });
        } else {
            set_timeout(
                move || {
                    if !store.current_check("local", version) {
                        return;
                    }
                    store.set_check(
                        "local",
                        State::Idle,
                        "Address saved · will probe when desktop backend runs",
                    );
                },
                Duration::from_millis(450),
            );
        }
    }

    /// Tests an MCP server configuration.
    pub fn test_mcp_server(&self, server_id: String) {
        let key = format!("mcp:{server_id}");
        let server = self.settings.with_untracked(|s| {
            s.mcp_servers
                .iter()
                .find(|m| m.id == server_id)
                .cloned()
        });
        let Some(server) = server else { return };
        let store = *self;
        self.set_check(&key, State::Working, "Connecting…");
        if backend::is_tauri() {
            wasm_bindgen_futures::spawn_local(async move {
                match backend::invoke::<_, ConnectionCheck>(
                    commands::TEST_MCP_SERVER,
                    &serde_json::json!({ "server": server }),
                )
                .await
                {
                    Ok(res) if res.ok => store.set_check(&key, State::Idle, res.message),
                    Ok(res) => store.set_check(&key, State::Fault, res.message),
                    Err(err) => store.set_check(&key, State::Fault, err),
                }
            });
        } else {
            set_timeout(
                move || {
                    store.set_check(&key, State::Idle, "Saved · ready for desktop backend");
                },
                Duration::from_millis(450),
            );
        }
    }

    /// Tests the configured messaging channel (Desktop, Slack, Discord, Telegram, or Webhook).
    pub fn test_messaging(&self) {
        let cfg = self.settings.with_untracked(|s| s.messaging.clone());
        let store = *self;
        self.set_check("messaging", State::Working, "Sending test…");
        if backend::is_tauri() {
            wasm_bindgen_futures::spawn_local(async move {
                match backend::invoke::<_, ConnectionCheck>(
                    commands::TEST_MESSAGING,
                    &serde_json::json!({ "config": cfg }),
                )
                .await
                {
                    Ok(res) if res.ok => store.set_check("messaging", State::Idle, res.message),
                    Ok(res) => store.set_check("messaging", State::Fault, res.message),
                    Err(err) => store.set_check("messaging", State::Fault, err),
                }
            });
        } else {
            set_timeout(
                move || {
                    store.set_check(
                        "messaging",
                        State::Idle,
                        "Saved · ready for desktop backend",
                    );
                },
                Duration::from_millis(450),
            );
        }
    }

    /// Opens the OS folder picker through Tauri if available, writing the chosen path into `target`.
    pub fn pick_folder_into(&self, target: Callback<String>) {
        if !backend::is_tauri() {
            return;
        }
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(Some(path)) =
                backend::invoke::<_, Option<String>>(commands::PICK_FOLDER, &serde_json::json!({}))
                    .await
            {
                if !path.trim().is_empty() {
                    target.run(path);
                }
            }
        });
    }

    // ---------- Reading ----------

    fn session_tick(&self, id: u32) -> RwSignal<u32> {
        if let Some(sig) = self
            .session_ticks
            .with_value(|map| map.get(&id).copied())
        {
            return sig;
        }
        let sig = self.owner.get_value().with(|| RwSignal::new(0u32));
        self.session_ticks.update_value(|map| {
            map.insert(id, sig);
        });
        sig
    }

    fn bump_all_session_ticks(&self) {
        let ticks: Vec<RwSignal<u32>> = self
            .session_ticks
            .with_value(|map| map.values().copied().collect());
        for sig in ticks {
            sig.update(|n| *n = n.wrapping_add(1));
        }
    }

    /// Reads one session while subscribing ONLY to that session's change counter
    /// (zero wakeups when other sessions update!).
    pub fn read<T: Default>(&self, id: u32, f: impl FnOnce(&Session) -> T) -> T {
        self.session_tick(id).track();
        self.sessions
            .with_untracked(|all| all.iter().find(|s| s.id == id).map(f).unwrap_or_default())
    }

    pub fn session_exists(&self, id: u32) -> bool {
        self.sessions.with(|all| all.iter().any(|s| s.id == id))
    }

    fn with_bot<T>(&self, id: u32, f: impl FnOnce(&Bot) -> T) -> Option<T> {
        self.bots.with(|all| all.iter().find(|b| b.id == id).map(f))
    }

    pub fn bot(&self, id: u32) -> Option<Bot> {
        self.bots
            .with(|all| all.iter().find(|b| b.id == id).cloned())
    }

    pub fn bot_name(&self, id: u32) -> String {
        match self.with_bot(id, |bot| bot.name) {
            Some(name_sig) => {
                let name = name_sig.get();
                if name.trim().is_empty() {
                    "Unnamed bot".into()
                } else {
                    name
                }
            }
            None => "A deleted bot".into(),
        }
    }

    /// A bot's mark and color, kept up as they are changed.
    pub fn look(&self, id: u32) -> Look {
        self.with_bot(id, |bot| bot.look)
            .map_or_else(|| Look::suggested(""), |look| look.get())
    }

    /// "Primary bot" or "Bot".
    pub fn bot_kind(&self, id: u32) -> &'static str {
        if self.primary.get() == Some(id) {
            "Primary bot"
        } else {
            "Bot"
        }
    }

    pub fn bot_state(&self, id: u32) -> State {
        self.with_bot(id, |bot| bot.session)
            .map_or(State::Idle, |session| self.read(session, Session::state))
    }

    /// What a bot is up to, in a line.
    pub fn bot_doing(&self, id: u32) -> String {
        let Some(session) = self.with_bot(id, |bot| bot.session) else {
            return "Ready".into();
        };
        self.read(session, |s| {
            if s.state() != State::Idle {
                s.standing()
            } else {
                "Ready".into()
            }
        })
    }

    /// A bot's access, or that of chats.
    pub fn access(&self, bot: Option<u32>) -> Access {
        bot.and_then(|id| self.with_bot(id, |b| b.access))
            .unwrap_or(self.chat_access)
    }

    /// The display name of a bot's own model.
    pub fn bot_model_name(&self, id: u32) -> String {
        let model = self.access(Some(id)).model.get();
        self.model_name(&model)
    }

    /// The model a bot uses, or that chats do, and what else it could be.
    pub fn model_choice(&self, bot: Option<u32>) -> ModelChoice {
        self.choice_of(self.all_models(), self.access(bot).model)
    }

    /// A picker over `models`, choosing into `chosen`, with the kept models,
    /// the rail's order and how hard models think.
    pub fn choice_of(&self, models: Signal<Vec<Model>>, chosen: RwSignal<String>) -> ModelChoice {
        let settings = self.settings;
        ModelChoice {
            models,
            chosen,
            favorites: self.favorites,
            provider_order: self.provider_order,
            effort: Signal::derive(move || settings.with(|s| s.reasoning)),
            set_effort: Callback::new(move |effort| {
                if settings.with_untracked(|s| s.reasoning) != effort {
                    settings.update(|s| s.reasoning = effort);
                }
            }),
        }
    }

    /// How many chats, or bots and groups, are waiting on the person.
    pub fn needs_you(&self, bots: bool) -> usize {
        self.sessions.with(|all| {
            all.iter()
                .filter(|s| s.is_chat() != bots)
                .filter(|s| matches!(s.state(), State::Waiting | State::Fault))
                .count()
        })
    }

    pub fn routine_failed(&self, routine: &Routine) -> bool {
        routine.last_error.is_some()
            || routine
                .ran_in
                .is_some_and(|session| self.read(session, |s| s.state() == State::Fault))
    }

    /// Whether the last attempt to reach the local model server failed.
    pub fn server_unreached(&self) -> bool {
        if let Some(check) = self.check_status("local") {
            return check.state == State::Fault;
        }
        self.read(WATCH_SESSION, |s| s.fault.is_some())
    }

    // ---------- Bots ----------

    pub fn create_bot(
        &self,
        name: String,
        job: String,
        instructions: String,
        workspace: String,
        look: Look,
        model: String,
    ) -> u32 {
        let id = self.next_id();
        let session = self.next_id();
        let ws = if workspace.trim().is_empty() {
            self.default_workspace()
        } else {
            workspace.trim().to_string()
        };
        let bot = self.make_bot(id, session, &name, &job, workspace.trim(), &model, &[0, 1]);
        bot.instructions.set(instructions.clone());
        bot.look.set(look);
        self.sessions
            .update(|all| all.push(blank(session, Some(id), &ws)));
        self.bots.update(|all| all.push(bot));
        if self.primary.get_untracked().is_none() {
            self.primary.set(Some(id));
        }
        self.dispatch(
            commands::CREATE_BOT,
            serde_json::json!({
                "id": id,
                "session": session,
                "name": name,
                "job": job,
                "instructions": instructions,
                "workspace": workspace,
                "model": model,
            }),
        );
        id
    }

    /// Takes a bot away, with its conversation, its schedules and what only it
    /// remembered.
    pub fn delete_bot(&self, id: u32) {
        self.dispatch(commands::DELETE_BOT, serde_json::json!({ "id": id }));
        if self.primary.get_untracked() == Some(id) {
            self.primary.set(None);
        }
        self.routines.update(|all| all.retain(|r| r.bot != id));
        self.facts
            .update(|all| all.retain(|fact| fact.bot != Some(id)));
        self.log.update(|all| all.retain(|work| work.bot != id));
        for group in untrack(|| self.groups()) {
            if let Some(group) = untrack(|| self.read(group, |s| s.group)) {
                group
                    .members
                    .update(|all| all.retain(|&member| member != id));
            }
        }
        // A group with nobody left in it goes too
        self.sessions.update(|all| {
            all.retain(|s| {
                s.bot != Some(id)
                    && s.group
                        .is_none_or(|g| !g.members.with_untracked(Vec::is_empty))
            })
        });
        self.bots.update(|all| all.retain(|bot| bot.id != id));
    }

    // ---------- Schedules and memory ----------

    pub fn add_routine(&self, bot: u32, name: &str, cron: &str, when: &str, about: &str) {
        let id = self.next_id();
        let routine = self.make_routine(
            id,
            bot,
            [name, when, "at its next time"],
            cron,
            about,
            true,
            None,
            None,
            None,
        );
        self.routines.update(|all| all.push(routine));
        self.dispatch(
            commands::CREATE_SCHEDULE,
            serde_json::json!({
                "id": id,
                "bot": bot,
                "name": name,
                "cron": cron,
                "when": when,
                "about": about,
            }),
        );
    }

    pub fn update_routine(
        &self,
        id: u32,
        bot: u32,
        name: &str,
        cron: &str,
        when: &str,
        about: &str,
    ) {
        self.routines.update(|all| {
            if let Some(r) = all.iter_mut().find(|r| r.id == id) {
                r.bot = bot;
                r.name = name.into();
                r.cron = cron.into();
                r.when = when.into();
                r.about = about.into();
            }
        });
        self.dispatch(
            commands::UPDATE_SCHEDULE,
            serde_json::json!({
                "id": id,
                "bot": bot,
                "name": name,
                "cron": cron,
                "when": when,
                "about": about,
            }),
        );
    }

    pub fn remove_routine(&self, id: u32) {
        self.routines.update(|all| all.retain(|r| r.id != id));
        self.dispatch(commands::DELETE_SCHEDULE, serde_json::json!({ "id": id }));
    }

    /// Runs a schedule now, in its bot's conversation, and returns the bot.
    pub fn run_routine(&self, id: u32) -> Option<u32> {
        let routine = self
            .routines
            .with_untracked(|all| all.iter().find(|r| r.id == id).cloned())?;
        let session = untrack(|| self.bot(routine.bot))?.session;
        if self.backend_ready.get_untracked() {
            self.begin(session, |s| {
                self.push(s, Kind::Routine(routine.name.clone()));
            });
            self.dispatch(
                commands::RUN_SCHEDULE,
                serde_json::json!({ "id": id, "session_id": session, "bot_id": routine.bot }),
            );
            return Some(routine.bot);
        }
        if untrack(|| self.routine_failed(&routine)) {
            self.routines.update(|all| {
                if let Some(r) = all.iter_mut().find(|r| r.id == id) {
                    r.last_error = None;
                    r.last_run = Some("Just now".into());
                }
            });
            self.retry(session);
        } else if untrack(|| self.read(session, |s| s.state())) != State::Working {
            let store = *self;
            let name = routine.name.clone();
            let active_name = routine.name.clone();
            let run = self.begin(session, |s| {
                s.active_routine = Some((id, active_name));
                store.push(s, Kind::Routine(name));
            });
            let ran = format!("Ran the schedule “{}”", routine.name);
            self.later(session, run, 1800, move |store, s| {
                s.busy = false;
                s.active_routine = None;
                store.record(s.bot, ran);
                store.push(
                    s,
                    Kind::Reply(
                        "Preview mode: no live model backend is connected yet, so the schedule did nothing."
                            .into(),
                    ),
                );
            });
            self.routines.update(|all| {
                if let Some(r) = all.iter_mut().find(|r| r.id == id) {
                    r.ran_in = Some(session);
                    r.last_run = Some("Just now".into());
                    r.last_error = None;
                }
            });
        }
        Some(routine.bot)
    }

    /// Keeps something you wrote down yourself.
    pub fn remember(&self, bot: Option<u32>, text: String) {
        let id = self.keep(bot, text.clone(), "what you wrote");
        self.dispatch(
            commands::REMEMBER_FACT,
            serde_json::json!({ "id": id, "bot": bot, "text": text }),
        );
    }

    fn keep(&self, bot: Option<u32>, text: String, source: &str) -> u32 {
        let id = self.next_id();
        self.facts.update(|all| {
            all.insert(
                0,
                Fact {
                    id,
                    text,
                    source: source.into(),
                    bot,
                },
            )
        });
        id
    }

    pub fn fact(&self, id: u32) -> Option<Fact> {
        self.facts
            .with(|all| all.iter().find(|f| f.id == id).cloned())
    }

    pub fn correct(&self, id: u32, text: String) {
        self.facts.update(|all| {
            if let Some(fact) = all.iter_mut().find(|f| f.id == id) {
                if fact.text != text {
                    fact.text = text.clone();
                    fact.source = "your correction".into();
                }
            }
        });
        self.dispatch(
            commands::CORRECT_FACT,
            serde_json::json!({ "id": id, "text": text }),
        );
    }

    /// Moves a remembered fact between Global (`None`) and a specific bot (`Some(bot_id)`).
    pub fn set_fact_scope(&self, id: u32, bot: Option<u32>) {
        self.facts.update(|all| {
            if let Some(fact) = all.iter_mut().find(|f| f.id == id) {
                fact.bot = bot;
            }
        });
        self.dispatch(
            commands::SET_FACT_SCOPE,
            serde_json::json!({ "id": id, "bot": bot }),
        );
    }

    pub fn global_fact_count(&self) -> usize {
        self.facts
            .with(|all| all.iter().filter(|f| f.bot.is_none()).count())
    }

    pub fn forget(&self, id: u32) {
        self.facts.update(|all| all.retain(|f| f.id != id));
        self.dispatch(commands::FORGET_FACT, serde_json::json!({ "id": id }));
    }

    pub(super) fn clear_facts(&self, scope: MemorySelection) {
        if !backend::is_tauri() {
            self.facts.update(|all| match scope {
                MemorySelection::All => all.clear(),
                MemorySelection::Global => all.retain(|f| f.bot.is_some()),
                MemorySelection::Ids(ids) => all.retain(|f| !ids.contains(&f.id)),
            });
            return;
        }
        if !self.backend_ready.get_untracked() {
            self.toast("Memory isn’t ready yet. Try again in a moment.", true);
            return;
        }
        // Keep the list intact on failure. A bot may add new memories while
        // the native save is in flight; only remove the IDs it confirms.
        let store = *self;
        wasm_bindgen_futures::spawn_local(async move {
            let payload = serde_json::json!({ "scope": scope });
            match backend::invoke::<_, Vec<u32>>(commands::CLEAR_FACTS, &payload).await {
                Ok(removed) => {
                    let ids: HashSet<_> = removed.into_iter().collect();
                    store.facts.update(|all| all.retain(|f| !ids.contains(&f.id)));
                }
                Err(_) => store.toast("Couldn’t save the change to memory. Please try again.", true),
            }
        });
    }

    pub fn export_facts_json(&self, shown: &[u32]) -> String {
        let ids: HashSet<_> = shown.iter().copied().collect();
        let items: Vec<serde_json::Value> = self.facts.with_untracked(|all| {
            all.iter()
                .filter(|f| ids.contains(&f.id))
                .map(|f| {
                    let owner = f
                        .bot
                        .map_or_else(|| "Global".to_string(), |b| untrack(|| self.bot_name(b)));
                    serde_json::json!({
                        "scope": owner,
                        "text": f.text,
                        "source": f.source,
                    })
                })
                .collect()
        });
        serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".into())
    }

    /// Adds to a bot's work log. Chats keep none.
    fn record(&self, bot: Option<u32>, what: impl Into<String>) {
        let Some(bot) = bot else { return };
        let what = what.into();
        self.log.update(|all| {
            all.insert(
                0,
                Work {
                    bot,
                    day: "Today".into(),
                    at: "Now".into(),
                    what,
                },
            )
        });
    }

    /// Does what was asked of a bot's memory. Returns anything newly kept, and
    /// what the bot says about it.
    fn mind(&self, bot: u32, asked: Asked) -> (Option<u32>, String) {
        let known = untrack(|| self.facts.get());
        let use_global = self.settings.with_untracked(|s| s.memory.global_memory_enabled);
        let reach = |fact: &&Fact| (use_global && fact.bot.is_none()) || fact.bot == Some(bot);
        match asked {
            Asked::Keep(text) => {
                if known
                    .iter()
                    .filter(reach)
                    .any(|f| f.text.eq_ignore_ascii_case(&text))
                {
                    (None, "I already have that.".into())
                } else {
                    let id = self.keep(Some(bot), text, "its conversation");
                    (Some(id), "Got it. I’ll keep that in mind.".into())
                }
            }
            Asked::Recall => {
                let list = known
                    .iter()
                    .filter(reach)
                    .map(|f| format!("• {}", f.text))
                    .collect::<Vec<_>>();
                if list.is_empty() {
                    (None, "Nothing yet. Tell me something to remember.".into())
                } else {
                    (
                        None,
                        format!("Here’s what I remember:\n{}", list.join("\n")),
                    )
                }
            }
            Asked::Drop(about) => {
                let found = closest(known.iter().filter(reach), &about);
                let reply = match found {
                    Some(fact) if fact.bot.is_none() => {
                        "That one is in Global memory (shared by chats and bots). You can forget it under Memory."
                    }
                    Some(fact) => {
                        self.forget(fact.id);
                        "Done, that’s forgotten."
                    }
                    None => "I don’t have anything like that saved. Ask “what do you remember?” to see what I do.",
                };
                (None, reply.into())
            }
        }
    }

    // ---------- Conversations ----------

    /// Looks at one entry without telling anything that watches the sessions.
    /// Scans from the tail because live streaming entries sit at the end.
    fn find_entry<T>(&self, session: u32, entry: u32, pick: impl FnOnce(&Kind) -> Option<T>) -> Option<T> {
        self.sessions.with_untracked(|all| {
            all.iter()
                .find(|s| s.id == session)?
                .entries
                .iter()
                .rev()
                .find(|e| e.id == entry)
                .and_then(|e| pick(&e.kind))
        })
    }

    /// Mutates one session and notifies ONLY its own subscribers (`session_tick(id)`),
    /// notifying the global `sessions` list signal only when list-visible metadata changes.
    fn edit(&self, id: u32, f: impl FnOnce(&mut Session)) {
        let mut found = false;
        let mut list_changed = false;
        self.sessions.update_untracked(|all| {
            if let Some(session) = all.iter_mut().find(|s| s.id == id) {
                found = true;
                let before_state = session.state();
                let before_pinned = session.pinned;
                let before_cat = session.category.clone();
                let before_title = session.title.clone();
                let before_ws = session.workspace.clone();
                f(session);
                list_changed = session.state() != before_state
                    || session.pinned != before_pinned
                    || session.category != before_cat
                    || session.title != before_title
                    || session.workspace != before_ws;
            }
        });
        if found {
            self.session_tick(id).update(|n| *n = n.wrapping_add(1));
            if list_changed {
                self.sessions.notify();
            }
        }
    }

    fn push(&self, session: &mut Session, kind: Kind) -> u32 {
        let id = self.next_id();
        let mut entry = Entry::new(id, kind);
        entry.from = session.bot;
        // The first thing to happen with a bot today breaks the day
        if !session.is_chat() && !session.entries.iter().any(Entry::is_today) {
            entry.at = Some("Now".into());
        }
        session.updated_at = Some(now_unix_secs());
        session.when = "Just now".into();
        session.entries.push(entry);
        id
    }

    /// Formats a session's last-activity timestamp relative to the live clock.
    pub fn session_when(&self, id: u32) -> String {
        let now = self.clock.get();
        self.read(id, |s| match s.updated_at {
            Some(ts) => format_when_relative(ts, now, &s.when),
            None => s.when.clone(),
        })
    }

    /// Adds something a particular bot said or did.
    fn push_from(&self, session: &mut Session, bot: Option<u32>, kind: Kind) -> u32 {
        let id = self.push(session, kind);
        if let Some(entry) = session.entries.last_mut() {
            entry.from = bot;
        }
        id
    }

    /// Does something later, unless the run it belongs to has ended.
    fn later(&self, id: u32, run: u32, millis: u64, f: impl FnOnce(Store, &mut Session) + 'static) {
        let store = *self;
        set_timeout(
            move || {
                store.edit(id, |t| {
                    if t.run == run {
                        f(store, t);
                    }
                })
            },
            Duration::from_millis(millis),
        );
    }

    /// Starts a new run and returns its number.
    fn begin(&self, id: u32, f: impl FnOnce(&mut Session)) -> u32 {
        let mut run = 0;
        self.edit(id, |t| {
            t.run += 1;
            t.busy = true;
            f(t);
            run = t.run;
        });
        run
    }

    /// Starts a new chat in a specific workspace (or default if None), and returns it.
    pub fn start_in(&self, submission: Submission, workspace: Option<String>) -> u32 {
        let id = self.next_id();
        let ws = workspace
            .filter(|w| !w.trim().is_empty())
            .unwrap_or_else(|| self.default_workspace());
        self.sessions
            .update(|all| all.insert(0, blank(id, None, &ws)));
        self.dispatch(
            commands::CREATE_CHAT,
            serde_json::json!({ "id": id, "workspace": ws }),
        );
        self.send(id, submission, None);
        id
    }

    /// Starts a chat holding a copy of another up to and including one
    /// message, so the conversation can go another way from there, and
    /// returns it.
    pub fn branch(&self, id: u32, entry_id: u32) -> Option<u32> {
        let from = untrack(|| self.sessions.with(|all| all.iter().find(|s| s.id == id).cloned()))?;
        if !from.is_chat() {
            return None;
        }
        let upto = from.entries.iter().position(|e| e.id == entry_id)?;
        let branch_id = self.next_id();
        let title = format!("{} (branch)", from.title);
        let mut branch = blank(branch_id, None, &from.workspace);
        branch.title = title.clone();
        branch.updated_at = Some(now_unix_secs());
        branch.when = "Just now".into();
        branch.files = from.files.clone();
        branch.category = from.category.clone();
        branch.entries = from.entries[..=upto].to_vec();
        self.sessions.update(|all| all.insert(0, branch));
        self.dispatch(
            commands::BRANCH_CHAT,
            serde_json::json!({
                "session_id": id,
                "entry_id": entry_id,
                "id": branch_id,
                "title": title,
            }),
        );
        Some(branch_id)
    }

    pub fn rename_chat(&self, id: u32, title: String) {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return;
        }
        self.edit(id, |s| {
            if s.is_chat() {
                s.title = trimmed.to_string();
            }
        });
        self.dispatch(
            commands::RENAME_CHAT,
            serde_json::json!({ "id": id, "title": trimmed }),
        );
    }

    pub fn set_chat_workspace(&self, id: u32, workspace: String) {
        let trimmed = workspace.trim();
        if trimmed.is_empty() {
            return;
        }
        self.edit(id, |s| {
            if s.is_chat() {
                s.workspace = trimmed.to_string();
            }
        });
        self.dispatch(
            commands::SET_CHAT_WORKSPACE,
            serde_json::json!({ "id": id, "workspace": trimmed }),
        );
    }

    pub fn pin_chat(&self, id: u32, pinned: bool) {
        self.edit(id, |s| {
            if s.is_chat() {
                s.pinned = pinned;
            }
        });
        self.dispatch(
            commands::PIN_CHAT,
            serde_json::json!({ "id": id, "pinned": pinned }),
        );
    }

    pub fn set_chat_category(&self, id: u32, category: Option<String>) {
        let cleaned = category
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
        let wire = cleaned.clone();
        self.edit(id, |s| {
            if s.is_chat() {
                s.category = cleaned;
            }
        });
        self.dispatch(
            commands::SET_CHAT_CATEGORY,
            serde_json::json!({ "id": id, "category": wire }),
        );
    }

    /// Sorted unique categories currently assigned across chats.
    pub fn chat_categories(&self) -> Vec<String> {
        self.sessions.with(|all| {
            let mut cats: Vec<String> = all
                .iter()
                .filter(|s| s.is_chat())
                .filter_map(|s| s.category.clone())
                .filter(|c| !c.trim().is_empty())
                .collect();
            cats.sort_by_key(|a| a.to_ascii_lowercase());
            cats.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            cats
        })
    }

    /// Enables or pauses every configured schedule at once.
    pub fn set_all_routines_enabled(&self, enabled: bool) {
        self.routines.with_untracked(|all| {
            for r in all {
                if r.on.get_untracked() != enabled {
                    r.on.set(enabled);
                }
            }
        });
    }

    pub fn delete_chat(&self, id: u32) {
        self.sessions
            .update(|all| all.retain(|s| !(s.id == id && s.is_chat())));
        self.dispatch(commands::DELETE_CHAT, serde_json::json!({ "id": id }));
    }

    pub fn clear_chats(&self) {
        self.sessions.update(|all| all.retain(|s| !s.is_chat()));
        self.dispatch(commands::CLEAR_CHATS, serde_json::json!({}));
    }

    pub fn export_chat_markdown(&self, id: u32) -> String {
        untrack(|| {
            self.read(id, |s| {
                let mut out = format!("# {}\n\nWorkspace: `{}`\n\n", s.title, s.workspace);
                for entry in &s.entries {
                    match &entry.kind {
                        Kind::Said { text, files } => {
                            out.push_str("## You\n\n");
                            if !files.is_empty() {
                                out.push_str(&format!("Files: {}\n\n", files.join(", ")));
                            }
                            out.push_str(text);
                            out.push_str("\n\n");
                        }
                        Kind::Reply(text) => {
                            out.push_str("## Nil Agent\n\n");
                            out.push_str(text);
                            out.push_str("\n\n");
                        }
                        Kind::Streaming(stream) => {
                            out.push_str("## Nil Agent\n\n");
                            out.push_str(&stream.text());
                            out.push_str("\n\n");
                        }
                        _ => {}
                    }
                }
                out
            })
        })
    }

    /// Queues or schedules a steering message while a chat is busy (or sends immediately if idle).
    pub fn queue_message(
        &self,
        id: u32,
        submission: Submission,
        reply_to: Option<u32>,
        mode: BusySendMode,
    ) {
        let should_queue = untrack(|| self.read(id, |s| s.busy || !s.queue.is_empty()));
        if !should_queue {
            self.start_chat_turn(id, submission, reply_to, false);
            return;
        }
        let queue_id = self.next_id();
        let queued = QueuedMessage {
            id: queue_id,
            text: submission.text.clone(),
            files: submission.files.clone(),
            reply_to,
            mode,
        };
        self.edit(id, |s| {
            insert_queued(&mut s.queue, queued);
        });
        self.dispatch(
            commands::QUEUE_MESSAGE,
            serde_json::json!({
                "session_id": id,
                "queue_id": queue_id,
                "text": submission.text,
                "files": submission.files,
                "reply_to": reply_to,
                "mode": mode,
            }),
        );
    }

    /// Switches a queued chat message between waiting for the next turn (`Queue`)
    /// and steering (`Steer`), re-ordering the queue so Steer items always stay ahead of Queue items.
    pub fn set_queued_mode(&self, session_id: u32, queue_id: u32, mode: BusySendMode) {
        self.edit(session_id, |s| {
            reprioritize_queued(&mut s.queue, queue_id, mode);
        });
        self.dispatch(
            commands::STEER_MESSAGE,
            serde_json::json!({
                "session_id": session_id,
                "queue_id": queue_id,
                "mode": mode,
            }),
        );
    }

    /// Sends a specific queued item immediately when the chat is idle (e.g. after pressing Stop).
    pub fn send_queued_now(&self, session_id: u32, queue_id: u32) {
        if untrack(|| self.read(session_id, |s| s.busy)) {
            return;
        }
        if let Some(item) = self.cancel_queued(session_id, queue_id) {
            self.start_chat_turn(
                session_id,
                Submission {
                    text: item.text,
                    files: item.files,
                },
                item.reply_to,
                item.mode == BusySendMode::Steer,
            );
        }
    }

    /// Removes a queued chat message, returning it so the caller can put it back in the draft if editing.
    pub fn cancel_queued(&self, session_id: u32, queue_id: u32) -> Option<QueuedMessage> {
        let mut removed = None;
        self.edit(session_id, |s| {
            if let Some(pos) = s.queue.iter().position(|q| q.id == queue_id) {
                removed = Some(s.queue.remove(pos));
            }
        });
        if removed.is_some() {
            self.dispatch(
                commands::CANCEL_QUEUED_MESSAGE,
                serde_json::json!({
                    "session_id": session_id,
                    "queue_id": queue_id,
                }),
            );
        }
        removed
    }

    /// Sends a direct message or steering note to an individual subagent.
    pub fn message_subagent(&self, session_id: u32, subagent_id: String, text: String) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let msg = trimmed.to_string();
        let store = *self;
        let mut role_name = String::new();
        self.edit(session_id, |s| {
            if let Some(sa) = s.subagents.iter_mut().find(|a| a.id == subagent_id) {
                role_name = sa.role.clone();
                sa.messages.push(SubagentNote {
                    from_user: true,
                    text: msg.clone(),
                });
                sa.state = State::Working;
                sa.detail = "Responding to your note…".into();
            }
        });
        if self.backend_ready.get_untracked() {
            self.dispatch(
                commands::MESSAGE_SUBAGENT,
                serde_json::json!({
                    "session_id": session_id,
                    "subagent_id": subagent_id,
                    "text": msg,
                }),
            );
            return;
        }
        let sid = subagent_id.clone();
        set_timeout(
            move || {
                store.edit(session_id, |s| {
                    if let Some(sa) = s.subagents.iter_mut().find(|a| a.id == sid) {
                        sa.state = State::Idle;
                        sa.detail = "Updated".into();
                        sa.messages.push(SubagentNote {
                            from_user: false,
                            text: format!(
                                "Got your instruction as {role_name}. Once the live backend is connected, this updates the worker’s active task directly."
                            ),
                        });
                    }
                });
            },
            Duration::from_millis(650),
        );
    }

    /// Stops an individual running subagent without cancelling the parent conversation.
    pub fn stop_subagent(&self, session_id: u32, subagent_id: String) {
        self.edit(session_id, |s| {
            if let Some(sa) = s.subagents.iter_mut().find(|a| a.id == subagent_id) {
                sa.state = State::Idle;
                sa.detail = "Stopped".into();
                for step in &mut sa.steps {
                    if step.state == State::Working {
                        step.state = State::Idle;
                        step.detail = "stopped".into();
                    }
                }
            }
        });
        self.dispatch(
            commands::STOP_SUBAGENT,
            serde_json::json!({
                "session_id": session_id,
                "subagent_id": subagent_id,
            }),
        );
    }

    /// Compacts older turns in a session to free context window space.
    pub fn compact_session(&self, session_id: u32) {
        if self.backend_ready.get_untracked() {
            self.dispatch(
                commands::COMPACT_SESSION,
                serde_json::json!({ "session_id": session_id }),
            );
            self.toast("Compacting conversation…", false);
            return;
        }
        let store = *self;
        self.edit(session_id, |s| {
            if let Some(usage) = &mut s.usage {
                usage.input_tokens = (usage.input_tokens / 3).max(400);
            }
            let msg = if s.is_chat() {
                "Earlier turns compacted".to_string()
            } else {
                "Earlier context compacted · full history searchable".to_string()
            };
            store.push(s, Kind::Note(msg));
        });
        self.toast("Conversation compacted", false);
    }

    /// Reverts a file change recorded in a session.
    pub fn revert_change(&self, session_id: u32, entry_id: u32) {
        let store = *self;
        let mut reverted_file = None;
        self.edit(session_id, |s| {
            if let Some(entry) = s.entries.iter_mut().find(|e| e.id == entry_id) {
                if let Kind::Change { file, reverted, .. } = &mut entry.kind {
                    if !*reverted {
                        *reverted = true;
                        reverted_file = Some(file.clone());
                        entry.revision += 1;
                    }
                }
            }
            if let Some(file) = &reverted_file {
                store.push(s, Kind::Note(format!("Reverted change to {file}")));
            }
        });
        if let Some(file) = reverted_file {
            self.toast(format!("Reverted {file}"), false);
            self.dispatch(
                commands::REVERT_CHANGE,
                serde_json::json!({
                    "session_id": session_id,
                    "entry_id": entry_id,
                    "file": file,
                }),
            );
        }
    }

    /// Dismisses a paused background task from a bot's queue.
    pub fn dismiss_background_task(&self, session_id: u32, task_id: u32) {
        self.edit(session_id, |s| {
            s.background_queue.retain(|t| t.id != task_id);
        });
        self.dispatch(
            commands::DISMISS_BACKGROUND_TASK,
            serde_json::json!({
                "session_id": session_id,
                "task_id": task_id,
            }),
        );
    }

    /// Pops the first message marked `Steer` so it can be injected at a step/thinking boundary.
    fn take_steer(&self, session_id: u32) -> Option<QueuedMessage> {
        let mut found = None;
        self.edit(session_id, |s| {
            if let Some(pos) = s
                .queue
                .iter()
                .position(|q| q.mode == BusySendMode::Steer)
            {
                found = Some(s.queue.remove(pos));
            }
        });
        found
    }

    /// Starts the next queued message in a chat synchronously (with zero idle gap!)
    /// once the active response completes. Steer items always go before regular Queued items.
    fn finish_turn_or_drain(&self, session_id: u32, run: u32) {
        if self.backend_ready.get_untracked() {
            self.edit(session_id, |t| {
                if t.run == run {
                    t.busy = false;
                }
            });
            return;
        }
        let mut next: Option<QueuedMessage> = None;
        self.edit(session_id, |t| {
            if t.run != run {
                return;
            }
            if t.is_chat() && !t.queue.is_empty() {
                // Keep `busy = true` across the handoff so fast typing never slips into a parallel run!
                next = pop_next_queued(&mut t.queue);
            } else {
                t.busy = false;
            }
        });
        if let Some(item) = next {
            self.start_chat_turn(
                session_id,
                Submission {
                    text: item.text,
                    files: item.files,
                },
                item.reply_to,
                item.mode == BusySendMode::Steer,
            );
        }
    }

    /// Injects a steering message at a step or reasoning boundary, returning the steered text if any.
    fn apply_steer_at_boundary(&self, session_id: u32, boundary: &str) -> Option<String> {
        let item = self.take_steer(session_id)?;
        let store = *self;
        let text = item.text.clone();
        self.edit(session_id, |s| {
            store.push(s, Kind::Note(format!("Steered after {boundary}")));
            for file in &item.files {
                if !s.files.contains(file) {
                    s.files.push(file.clone());
                }
            }
            store.push(
                s,
                Kind::Said {
                    text: item.text,
                    files: item.files,
                },
            );
            if let Some(entry) = s.entries.last_mut() {
                entry.reply_to = item.reply_to;
            }
        });
        Some(text)
    }

    /// Streams a reply smoothly into a chat, piece by piece, so new characters
    /// blur into focus. Bots and groups never stream — they reply instantly.
    fn stream_reply(&self, id: u32, run: u32, text: String) {
        let stream_enabled = self.settings.with_untracked(|s| s.stream_replies);
        if !stream_enabled {
            let store = *self;
            let mut matched = false;
            self.edit(id, |t| {
                if t.run == run {
                    store.push(t, Kind::Reply(text));
                    matched = true;
                }
            });
            if matched {
                self.finish_turn_or_drain(id, run);
            }
            return;
        }

        let stream = self.owner.get_value().with(TextStream::new);
        let store = *self;
        let mut active = false;
        self.edit(id, |t| {
            if t.run == run && t.is_chat() {
                store.push(t, Kind::Streaming(stream));
                active = true;
            }
        });
        if !active {
            return;
        }

        let pieces = TextStream::split_tokens(&text);
        let total = pieces.len();
        if total == 0 {
            stream.finish();
            self.finish_turn_or_drain(id, run);
            return;
        }

        let mut delay_ms: u64 = 0;
        for (index, piece) in pieces.into_iter().enumerate() {
            let pause = if piece.ends_with(['.', '!', '?', '\n']) {
                55
            } else if piece.ends_with([',', ';', ':']) {
                35
            } else {
                22
            };
            let is_last = index + 1 == total;
            let this_delay = delay_ms;
            delay_ms += pause;
            set_timeout(
                move || {
                    let still_running = untrack(|| store.read(id, |t| t.run == run));
                    if !still_running {
                        return;
                    }
                    stream.push(piece);
                    if is_last {
                        stream.finish();
                        store.finish_turn_or_drain(id, run);
                    }
                },
                Duration::from_millis(this_delay),
            );
        }
    }

    /// Sends a message in a chat — automatically queueing if a turn is already active
    /// or waiting, so fast typing can never race or overwrite an in-flight response.
    pub fn send(&self, id: u32, submission: Submission, reply_to: Option<u32>) {
        let should_queue = untrack(|| self.read(id, |s| s.busy || !s.queue.is_empty()));
        if should_queue {
            let mode = self.settings.with_untracked(|s| s.busy_chat_mode);
            self.queue_message(id, submission, reply_to, mode);
            return;
        }
        self.start_chat_turn(id, submission, reply_to, false);
    }

    fn start_chat_turn(
        &self,
        id: u32,
        submission: Submission,
        reply_to: Option<u32>,
        was_steered: bool,
    ) {
        let store = *self;
        let payload_text = submission.text.clone();
        let payload_files = submission.files.clone();
        let memory_ask = self.settings.with_untracked(|s| {
            (s.memory.global_memory_enabled && s.memory.auto_remember_chats)
                .then(|| asked_of_memory(&submission.text))
                .flatten()
        });
        let reasoning = self.settings.with_untracked(|s| s.reasoning);
        let plan_steps = plan_for_task(&submission.text, !submission.files.is_empty());
        let run = self.begin(id, |t| {
            t.fault = None;
            if was_steered {
                store.push(t, Kind::Note("Steered next".into()));
            }
            let Submission { text, files } = submission;
            if t.is_chat() && t.entries.is_empty() {
                let source = if text.is_empty() {
                    files.first().cloned().unwrap_or_default()
                } else {
                    text.clone()
                };
                t.title = shorten(&source, 40);
            }
            for file in &files {
                if !t.files.contains(file) {
                    t.files.push(file.clone());
                }
            }
            store.push(t, Kind::Said { text, files });
            if let Some(entry) = t.entries.last_mut() {
                entry.reply_to = reply_to;
            }
        });
        let model_id = untrack(|| self.chat_access.model.get());
        let workspace = untrack(|| self.read(id, |s| s.workspace.clone()));

        if self.backend_ready.get_untracked() {
            self.dispatch(
                commands::SEND_MESSAGE,
                serde_json::json!({
                    "session_id": id,
                    "text": payload_text,
                    "files": payload_files,
                    "reply_to": reply_to,
                    "model": model_id,
                    "workspace": workspace,
                }),
            );
            return;
        }

        let model = untrack(|| self.model_name(&model_id));
        let is_chat = untrack(|| self.read(id, |t| t.run == run && t.is_chat()));

        if is_chat {
            if let Some(Asked::Keep(text)) = memory_ask {
                let chat_title = untrack(|| self.read(id, |s| s.title.clone()));
                let already = self.facts.with_untracked(|all| {
                    all.iter()
                        .filter(|f| f.bot.is_none())
                        .any(|f| f.text.eq_ignore_ascii_case(&text))
                });
                let reply = if already {
                    "That’s already in Global memory.".to_string()
                } else {
                    let fact_id = self.keep(None, text, &chat_title);
                    self.edit(id, |t| {
                        store.push(t, Kind::Remembered(fact_id));
                    });
                    "Saved to Global memory. Every chat and bot will keep that in mind."
                        .to_string()
                };
                set_timeout(
                    move || store.stream_reply(id, run, reply),
                    Duration::from_millis(220),
                );
                return;
            }
            if let Some(titles) = plan_steps {
                let count = titles.len();
                let reply = format!(
                    "Walked through all {count} steps with **{model}**.\n\n- No live model backend is connected yet, so nothing ran on your machine.\n- Replies now render Markdown, inline `code`, and collapsible reasoning blocks.\n\n```rust\n// Ready for the Tauri backend\nlet model = \"{model_id}\";\n```"
                );
                if reasoning != ReasoningEffort::Off {
                    self.run_preview_thinking(id, run, format!("Breaking down the {count}-step task for {model} and checking workspace constraints."));
                }
                if self.settings.with_untracked(|s| s.subagents.enabled) {
                    let worker_model = self.settings.with_untracked(|s| {
                        if s.subagents.default_model.trim().is_empty() {
                            model.clone()
                        } else {
                            self.model_name(&s.subagents.default_model)
                        }
                    });
                    self.run_preview_subagent(id, run, "Codebase Researcher", &payload_text, worker_model);
                }
                self.run_chat_plan(id, run, titles, reply);
                return;
            }
        }

        let reply = format!(
            "Streaming with **{model}**. No live model backend is connected yet, so nothing ran on \
             your machine — your message is kept here so you can preview streaming and Markdown formatting."
        );
        set_timeout(
            move || {
                let active_chat = untrack(|| store.read(id, |t| t.run == run && t.is_chat()));
                if active_chat {
                    store.stream_reply(id, run, reply);
                } else {
                    store.edit(id, |t| {
                        if t.run == run {
                            t.busy = false;
                            store.push(t, Kind::Reply(reply));
                        }
                    });
                }
            },
            Duration::from_millis(260),
        );
    }

    /// Regenerates an assistant or bot reply using the active model for that session.
    pub fn regenerate(&self, id: u32, entry_id: u32) {
        let store = *self;
        let (is_chat, speaker) = untrack(|| {
            self.read(id, |s| {
                let speaker = s
                    .entry(entry_id)
                    .and_then(|e| e.from)
                    .or(s.bot)
                    .or_else(|| s.group.and_then(|g| g.members.get_untracked().first().copied()));
                (s.is_chat(), speaker)
            })
        });
        let model_id = untrack(|| self.access(speaker).model.get());
        let model = untrack(|| self.model_name(&model_id));
        let run = self.begin(id, |t| {
            t.fault = None;
            if !is_chat {
                t.typing = speaker;
            }
            drop_turn(&mut t.entries, entry_id);
        });
        if self.backend_ready.get_untracked() {
            self.dispatch(
                commands::REGENERATE_REPLY,
                serde_json::json!({
                    "session_id": id,
                    "entry_id": entry_id,
                    "bot_id": speaker,
                    "model": model_id,
                }),
            );
            return;
        }
        let reply = format!(
            "Regenerated with **{model}**. Once the live Rust backend is connected, this replays the turn against the active provider."
        );
        if is_chat {
            set_timeout(
                move || store.stream_reply(id, run, reply),
                Duration::from_millis(240),
            );
        } else {
            self.later(id, run, 900, move |store, s| {
                store.push_from(s, speaker, Kind::Reply(reply));
                s.typing = None;
                s.busy = false;
            });
        }
    }

    fn run_preview_subagent(
        &self,
        id: u32,
        run: u32,
        role: &str,
        prompt: &str,
        model: String,
    ) {
        let store = *self;
        let sub_id = format!("sub-{}", self.next_id());
        let role_name = role.to_string();
        let prompt_text = shorten(prompt, 120);
        let sub_for_entry = sub_id.clone();
        let role_for_entry = role_name.clone();
        self.edit(id, |t| {
            if t.run == run && t.is_chat() {
                t.subagents.push(Subagent {
                    id: sub_id.clone(),
                    role: role_name.clone(),
                    prompt: prompt_text,
                    model,
                    state: State::Working,
                    detail: "Scanning workspace…".into(),
                    steps: vec![step_with_input(
                        "Search relevant files",
                        "scanning…",
                        State::Working,
                        "rg --files src/",
                        "",
                    )],
                    messages: Vec::new(),
                    summary: None,
                });
                store.push(
                    t,
                    Kind::Subagent {
                        id: sub_for_entry,
                        role: role_for_entry,
                    },
                );
            }
        });
        let sid = sub_id;
        set_timeout(
            move || {
                store.edit(id, |t| {
                    if t.run != run {
                        return;
                    }
                    if let Some(sa) = t.subagents.iter_mut().find(|a| a.id == sid) {
                        if sa.state != State::Working {
                            return;
                        }
                        sa.state = State::Idle;
                        sa.detail = "Done".into();
                        if let Some(first) = sa.steps.first_mut() {
                            first.state = State::Idle;
                            first.detail = "4 files".into();
                            first.output = "src/main.rs\nsrc/config.rs\nsrc/client.rs\ntests/sync.rs".into();
                        }
                        sa.summary = Some(
                            "Located the relevant source files and passed context back to the main chat.".into(),
                        );
                    }
                });
            },
            Duration::from_millis(1450),
        );
    }

    fn run_preview_thinking(&self, id: u32, run: u32, thought: String) {
        let block = self.owner.get_value().with(ThinkingStream::new);
        let store = *self;
        self.edit(id, |t| {
            if t.run == run && t.is_chat() {
                store.push(t, Kind::Thinking(block));
            }
        });
        set_timeout(
            move || {
                if untrack(|| store.read(id, |t| t.run == run)) {
                    block.push(thought);
                    block.finish(Some(900));
                    let _ = store.apply_steer_at_boundary(id, "reasoning");
                } else {
                    block.stop();
                }
            },
            Duration::from_millis(520),
        );
    }

    /// Generates an inline step-by-step checklist in a chat, advances each step
    /// live as work progresses, and checks for steering messages at each step boundary.
    fn run_chat_plan(&self, id: u32, run: u32, titles: Vec<String>, reply: String) {
        let store = *self;
        let step_count = titles.len();
        // Kept by the store, not by whatever asked for the run, which may be
        // gone before the run ends, as a new chat page is once the chat opens
        let steered_note = store
            .owner
            .get_value()
            .with(|| StoredValue::new(None::<String>));
        set_timeout(
            move || {
                let plan = store.owner.get_value().with(|| LivePlan::new(titles));
                let mut inserted = false;
                store.edit(id, |t| {
                    if t.run == run && t.is_chat() {
                        store.push(t, Kind::Plan(plan));
                        inserted = true;
                    }
                });
                if !inserted {
                    return;
                }

                let mut elapsed_ms: u64 = 0;
                for index in 0..step_count {
                    elapsed_ms += 680 + (index as u64 % 2) * 140;
                    let is_last = index + 1 == step_count;
                    let reply = is_last.then(|| reply.clone());
                    set_timeout(
                        move || {
                            let still_running = untrack(|| store.read(id, |t| t.run == run));
                            if !still_running {
                                plan.stop();
                                return;
                            }
                            plan.advance();
                            if let Some(steered) = store.apply_steer_at_boundary(id, "step") {
                                steered_note.set_value(Some(steered));
                            }
                            if let Some(base_reply) = reply {
                                let final_reply = match steered_note.get_value() {
                                    Some(steered) => format!(
                                        "Adjusted mid-run after your steering note (“{steered}”).\n\n{base_reply}"
                                    ),
                                    None => base_reply,
                                };
                                store.stream_reply(id, run, final_reply);
                            }
                        },
                        Duration::from_millis(elapsed_ms),
                    );
                }
            },
            Duration::from_millis(160),
        );
    }

    /// Applies an event pushed from the Tauri desktop backend.
    pub fn apply_backend_event(&self, event: BackendEvent) {
        let store = *self;
        match event {
            BackendEvent::ThinkingChunk {
                session_id,
                entry_id,
                chunk,
                bot_id,
            } => {
                // Most chunks join a thought already showing: that thought
                // changes, and nothing else needs to look again
                let showing = self.find_entry(session_id, entry_id, |kind| match kind {
                    Kind::Thinking(block) => Some(*block),
                    _ => None,
                });
                if let Some(block) = showing {
                    block.push(chunk);
                    if !untrack(|| self.read(session_id, |s| s.busy)) {
                        self.edit(session_id, |s| {
                            s.busy = true;
                            s.fault = None;
                        });
                    }
                    return;
                }
                self.edit(session_id, |s| {
                    s.busy = true;
                    s.fault = None;
                    let block = store.owner.get_value().with(ThinkingStream::new);
                    block.push(chunk);
                    let mut entry = Entry::new(entry_id, Kind::Thinking(block));
                    entry.from = bot_id.or(s.typing).or(s.bot);
                    s.entries.push(entry);
                });
            }
            BackendEvent::ThinkingCompleted {
                session_id,
                entry_id,
                elapsed_ms,
            } => {
                // Only updates the inner ThinkingStream signal; zero session broadcast needed
                let showing = self.find_entry(session_id, entry_id, |kind| match kind {
                    Kind::Thinking(block) => Some(*block),
                    _ => None,
                });
                if let Some(block) = showing {
                    block.finish(elapsed_ms);
                }
            }
            BackendEvent::TokenChunk {
                session_id,
                entry_id,
                chunk,
                bot_id,
            } => {
                // Most chunks join a reply already being written: that reply
                // changes, and nothing else needs to look again
                let showing = self.find_entry(session_id, entry_id, |kind| match kind {
                    Kind::Streaming(stream) => Some(*stream),
                    _ => None,
                });
                if let Some(stream) = showing {
                    stream.push(chunk);
                    if !untrack(|| self.read(session_id, |s| s.busy)) {
                        self.edit(session_id, |s| {
                            s.busy = true;
                            s.fault = None;
                        });
                    }
                    return;
                }
                self.edit(session_id, |s| {
                    s.busy = true;
                    s.fault = None;
                    s.updated_at = Some(now_unix_secs());
                    s.when = "Just now".into();
                    let stream = store.owner.get_value().with(TextStream::new);
                    stream.push(chunk);
                    let mut entry = Entry::new(entry_id, Kind::Streaming(stream));
                    entry.from = bot_id.or(s.typing).or(s.bot);
                    s.entries.push(entry);
                });
            }
            BackendEvent::ReplyCompleted {
                session_id,
                entry_id,
                text,
                bot_id,
                usage,
                interim,
            } => {
                self.edit(session_id, |s| {
                    s.updated_at = Some(now_unix_secs());
                    s.when = "Just now".into();
                    // Text written before using tools is finished, but the run
                    // goes on, so the chat stays working and can still be stopped
                    if !interim {
                        s.busy = false;
                        s.typing = None;
                        for entry in &mut s.entries {
                            match &mut entry.kind {
                                Kind::Thinking(block) => block.finish(None),
                                Kind::Steps(steps) => {
                                    for step in steps.iter_mut().filter(|st| st.state == State::Working) {
                                        step.state = State::Idle;
                                        entry.revision += 1;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if usage.is_some() {
                        s.usage = usage;
                    }
                    if let Some(entry) = s.entries.iter_mut().find(|e| e.id == entry_id) {
                        if let Kind::Streaming(stream) = entry.kind {
                            entry.from = bot_id.or(entry.from).or(s.bot);
                            // The words still coming in finish at their own pace;
                            // only then does the finished reply take their place
                            stream.finish_then(move || {
                                let final_text = if text.is_empty() {
                                    stream.text()
                                } else {
                                    text
                                };
                                store.edit(session_id, |s| {
                                    let Some(entry) = s.entries.iter_mut().find(|e| e.id == entry_id) else {
                                        return;
                                    };
                                    if matches!(entry.kind, Kind::Streaming(_)) {
                                        entry.kind = Kind::Reply(final_text);
                                        entry.revision += 1;
                                    }
                                });
                            });
                            return;
                        }
                    }
                    // With no words, this only says the run is over
                    if !text.is_empty() {
                        store.push_from(s, bot_id.or(s.bot), Kind::Reply(text));
                        // Kept under the backend's id, so that regenerating or
                        // deleting it here does the same there
                        if let Some(entry) = s.entries.last_mut() {
                            entry.id = entry_id;
                        }
                    }
                });
            }
            BackendEvent::PlanUpdated { session_id, steps } => {
                self.edit(session_id, |s| {
                    s.plan = steps
                        .into_iter()
                        .map(|step| PlanStep {
                            title: step.title,
                            progress: match step.state.as_str() {
                                "done" => Progress::Done,
                                "now" => Progress::Now,
                                _ => Progress::Next,
                            },
                        })
                        .collect();
                });
            }
            BackendEvent::StepUpdated {
                session_id,
                title,
                detail,
                working,
                fault,
                input,
                output,
                tool,
            } => {
                let state = if fault {
                    State::Fault
                } else if working {
                    State::Working
                } else {
                    State::Idle
                };
                let new_step = Step {
                    title,
                    detail,
                    state,
                    input,
                    output,
                    tool,
                };
                self.edit(session_id, |s| {
                    if working {
                        s.busy = true;
                        s.fault = None;
                    }
                    if let Some(entry) = s.entries.last_mut() {
                        if let Kind::Steps(steps) = &mut entry.kind {
                            if let Some(existing) =
                                steps.iter_mut().find(|st| st.title == new_step.title)
                            {
                                *existing = new_step;
                            } else {
                                steps.push(new_step);
                            }
                            entry.revision += 1;
                            return;
                        }
                    }
                    store.push(s, Kind::Steps(vec![new_step]));
                });
            }
            BackendEvent::FileChanged {
                session_id,
                file,
                removed,
                added,
            } => {
                self.edit(session_id, |s| {
                    if !s.files.contains(&file) {
                        s.files.push(file.clone());
                    }
                    store.push(
                        s,
                        Kind::Change {
                            file,
                            removed,
                            added,
                            reverted: false,
                        },
                    );
                });
            }
            BackendEvent::PermissionRequested {
                session_id,
                request_id,
                bot_id,
                question,
                command,
                edits,
                runs,
                web,
                external,
            } => {
                self.edit(session_id, |s| {
                    s.busy = false;
                    store.push_from(
                        s,
                        bot_id.or(s.bot),
                        Kind::Ask(Request {
                            id: request_id,
                            question,
                            command,
                            edits,
                            runs,
                            web,
                            external,
                            answer: None,
                            then: &[],
                            outcome: String::new(),
                            refused: String::new(),
                        }),
                    );
                });
            }
            BackendEvent::BotTyping { session_id, bot_id } => {
                self.edit(session_id, |s| {
                    s.typing = bot_id;
                    s.busy = bot_id.is_some();
                });
            }
            BackendEvent::FactRemembered {
                session_id,
                bot_id,
                text,
                source,
            } => {
                let fact_id = self.keep(bot_id, text, &source);
                self.edit(session_id, |s| {
                    store.push_from(s, bot_id.or(s.bot), Kind::Remembered(fact_id));
                });
            }
            BackendEvent::RunFault {
                session_id,
                message,
            } => {
                self.edit(session_id, |s| {
                    s.busy = false;
                    s.typing = None;
                    s.fault = Some(message);
                    for entry in &mut s.entries {
                        match &mut entry.kind {
                            Kind::Thinking(block) => block.stop(),
                            Kind::Streaming(stream) if stream.is_streaming_untracked() => {
                                stream.stop();
                            }
                            Kind::Plan(plan) => plan.stop(),
                            Kind::Steps(steps) => {
                                for step in steps.iter_mut().filter(|st| st.state == State::Working) {
                                    step.state = State::Fault;
                                    entry.revision += 1;
                                }
                            }
                            _ => {}
                        }
                    }
                    for sa in s.subagents.iter_mut().filter(|a| a.state == State::Working) {
                        sa.state = State::Fault;
                        sa.detail = "Stopped on error".into();
                    }
                    pause(&mut s.plan);
                });
            }
            BackendEvent::ScheduleStatus {
                routine_id,
                last_run,
                last_error,
                next,
            } => {
                self.routines.update(|all| {
                    if let Some(r) = all.iter_mut().find(|r| r.id == routine_id) {
                        r.last_run = Some(last_run);
                        r.last_error = last_error;
                        r.next = next;
                    }
                });
            }
            BackendEvent::RoutinesUpdated { routines } => {
                // Reuse existing `Routine::on` signals by ID to avoid leaking watch_routine Effects
                let existing_on: HashMap<u32, RwSignal<bool>> = self
                    .routines
                    .with_untracked(|all| all.iter().map(|r| (r.id, r.on)).collect());
                let owner = self.owner.get_value();
                let mapped: Vec<Routine> = owner.with(|| {
                    routines
                        .into_iter()
                        .map(|r| {
                            let on = if let Some(&sig) = existing_on.get(&r.id) {
                                if sig.get_untracked() != r.on {
                                    sig.set(r.on);
                                }
                                sig
                            } else {
                                let sig = RwSignal::new(r.on);
                                self.watch_routine(r.id, sig);
                                sig
                            };
                            Routine {
                                id: r.id,
                                bot: r.bot,
                                name: r.name,
                                when: r.when,
                                cron: r.cron,
                                about: r.about,
                                next: r.next,
                                on,
                                ran_in: r.ran_in,
                                last_run: r.last_run,
                                last_error: r.last_error,
                            }
                        })
                        .collect()
                });
                self.routines.set(mapped);
            }
            BackendEvent::QueuedConsumed {
                session_id,
                queue_id,
                steered,
            } => {
                self.edit(session_id, |s| {
                    if let Some(pos) = s.queue.iter().position(|q| q.id == queue_id) {
                        let item = s.queue.remove(pos);
                        if steered {
                            store.push(s, Kind::Note("Steered after step".into()));
                        }
                        store.push(
                            s,
                            Kind::Said {
                                text: item.text,
                                files: item.files,
                            },
                        );
                        if let Some(entry) = s.entries.last_mut() {
                            entry.reply_to = item.reply_to;
                        }
                    }
                });
            }
            BackendEvent::BotInterrupted {
                session_id,
                paused_task,
            } => {
                self.edit(session_id, |s| {
                    if let Some(label) = paused_task {
                        store.push(s, Kind::Note(format!("Paused {label} to answer you")));
                    } else {
                        store.push(s, Kind::Note("Interrupted current work to answer you".into()));
                    }
                });
            }
            BackendEvent::BackgroundQueueUpdated { session_id, tasks } => {
                self.edit(session_id, |s| {
                    s.background_queue = tasks
                        .into_iter()
                        .map(|t| BackgroundTask {
                            id: t.id,
                            routine_id: t.routine_id,
                            label: t.label,
                        })
                        .collect();
                });
            }
            BackendEvent::HandoffReceived {
                session_id,
                from_bot,
                to_bot,
                message,
            } => {
                let sender = untrack(|| store.bot_name(from_bot));
                self.edit(session_id, |s| {
                    store.push_from(s, Some(to_bot), Kind::Handoff { from: from_bot });
                    store.push_from(
                        s,
                        Some(to_bot),
                        Kind::Said {
                            text: format!("[Handoff from {sender}]: {message}"),
                            files: Vec::new(),
                        },
                    );
                });
            }
            BackendEvent::SessionUpdated {
                session_id,
                title,
                workspace,
                usage,
            } => {
                self.edit(session_id, |s| {
                    if let Some(t) = title {
                        s.title = t;
                    }
                    if let Some(w) = workspace {
                        s.workspace = w;
                    }
                    if usage.is_some() {
                        s.usage = usage;
                    }
                });
            }
            BackendEvent::MessageUpdated {
                session_id,
                entry_id,
                read,
                add_reaction,
            } => {
                self.edit(session_id, |s| {
                    if let Some(entry) = s.entries.iter_mut().find(|e| e.id == entry_id) {
                        if let Some(r) = read {
                            entry.read = r;
                        }
                        if let Some(reaction) = add_reaction {
                            entry.reactions.push(Pinned {
                                emoji: reaction.emoji,
                                by: reaction.by,
                            });
                        }
                        entry.revision += 1;
                    }
                });
            }
            BackendEvent::SubagentSpawned {
                session_id,
                subagent_id,
                role,
                prompt,
                model,
            } => {
                self.edit(session_id, |s| {
                    s.busy = true;
                    if !s.subagents.iter().any(|a| a.id == subagent_id) {
                        s.subagents.push(Subagent {
                            id: subagent_id.clone(),
                            role: role.clone(),
                            prompt,
                            model,
                            state: State::Working,
                            detail: "Working…".into(),
                            steps: Vec::new(),
                            messages: Vec::new(),
                            summary: None,
                        });
                        store.push(
                            s,
                            Kind::Subagent {
                                id: subagent_id,
                                role,
                            },
                        );
                    }
                });
            }
            BackendEvent::SubagentUpdated {
                session_id,
                subagent_id,
                state,
                detail,
                step: step_dto,
            } => {
                self.edit(session_id, |s| {
                    if let Some(sa) = s.subagents.iter_mut().find(|a| a.id == subagent_id) {
                        sa.state = parse_state(&state);
                        if !detail.is_empty() {
                            sa.detail = detail;
                        }
                        if let Some(st) = step_dto {
                            let converted = Step {
                                title: st.title,
                                detail: st.detail,
                                state: parse_state(&st.state),
                                input: st.input,
                                output: st.output,
                                tool: st.tool,
                            };
                            if let Some(existing) =
                                sa.steps.iter_mut().find(|x| x.title == converted.title)
                            {
                                *existing = converted;
                            } else {
                                sa.steps.push(converted);
                            }
                        }
                    }
                });
            }
            BackendEvent::SubagentMessage {
                session_id,
                subagent_id,
                from_user,
                text,
            } => {
                self.edit(session_id, |s| {
                    if let Some(sa) = s.subagents.iter_mut().find(|a| a.id == subagent_id) {
                        sa.messages.push(SubagentNote { from_user, text });
                    }
                });
            }
            BackendEvent::SubagentFinished {
                session_id,
                subagent_id,
                summary,
                failed,
            } => {
                self.edit(session_id, |s| {
                    if let Some(sa) = s.subagents.iter_mut().find(|a| a.id == subagent_id) {
                        sa.state = if failed { State::Fault } else { State::Idle };
                        sa.detail = if failed { "Failed" } else { "Done" }.into();
                        sa.summary = Some(summary);
                    }
                });
            }
            BackendEvent::Notice { message, fault } => {
                self.toast(message, fault);
            }
        }
    }

    /// Does something to a conversation a moment from now.
    fn after(&self, id: u32, millis: u64, f: impl FnOnce(&mut Session) + 'static) {
        let store = *self;
        set_timeout(move || store.edit(id, f), Duration::from_millis(millis));
    }

    pub fn stop(&self, id: u32) {
        self.dispatch(commands::STOP_RUN, serde_json::json!({ "session_id": id }));
        let store = *self;
        self.edit(id, |t| {
            t.run += 1;
            t.busy = false;
            let speaker = t.typing.take().or(t.bot);
            let mut stopped_stream = false;
            for entry in &mut t.entries {
                match &mut entry.kind {
                    Kind::Steps(steps) => {
                        for step in steps.iter_mut().filter(|step| step.state == State::Working) {
                            step.state = State::Idle;
                            step.detail = "stopped".into();
                            entry.revision += 1;
                        }
                    }
                    Kind::Thinking(block) => {
                        block.stop();
                    }
                    Kind::Streaming(stream) if stream.is_streaming_untracked() => {
                        stream.stop();
                        stopped_stream = true;
                    }
                    Kind::Plan(plan) => {
                        plan.stop();
                    }
                    _ => {}
                }
            }
            for sa in t.subagents.iter_mut().filter(|a| a.state == State::Working) {
                sa.state = State::Idle;
                sa.detail = "Stopped".into();
            }
            pause(&mut t.plan);
            store.record(speaker, "Stopped when you asked");
            if !stopped_stream {
                store.push_from(
                    t,
                    speaker,
                    Kind::Reply("Stopped. Nothing else will run.".into()),
                );
            }
        });
    }

    /// Answers a permission request.
    /// Lets a bot go on doing, without asking, the kinds of thing a request
    /// asked about.
    fn allow_always(&self, bot: Option<u32>, request: &Request) {
        if request.external {
            self.settings.update(|s| s.permissions.external_freely = true);
            return;
        }
        let access = match bot {
            Some(id) => {
                let Some(access) = untrack(|| self.with_bot(id, |b| b.access)) else {
                    return;
                };
                access
            }
            None => self.chat_access,
        };
        if request.edits {
            access.edit_freely.set(true);
        }
        if request.runs {
            access.run_freely.set(true);
        }
        if request.web {
            access.web_freely.set(true);
        }
    }

    pub fn answer(&self, id: u32, entry_id: u32, answer: Answer) {
        let mut found = None;
        self.edit(id, |t| {
            if let Some(entry) = t.entries.iter_mut().find(|e| e.id == entry_id) {
                if let Kind::Ask(request) = &mut entry.kind {
                    if request.answer.is_some() {
                        return;
                    }
                    request.answer = Some(answer);
                    entry.revision += 1;
                    found = Some((entry.from.or(t.bot), request.clone()));
                }
            }
        });
        let Some((bot, request)) = found else {
            return;
        };
        let store = *self;

        if backend::is_tauri() {
            let request_id = request.id.clone();
            let choice = match answer {
                Answer::Allowed => "allow_once",
                Answer::Always => "always_allow",
                Answer::Declined => "decline",
            };
            wasm_bindgen_futures::spawn_local(async move {
                let waiting = backend::invoke::<_, bool>(
                    commands::ANSWER_PERMISSION,
                    &serde_json::json!({
                        "session_id": id,
                        "request_id": request_id,
                        "answer": choice,
                    }),
                )
                .await;
                // Never persist a decision for an expired or unconfirmed prompt.
                if matches!(waiting, Ok(true)) {
                    if answer == Answer::Always {
                        store.allow_always(bot, &request);
                    }
                    store.edit(id, |t| t.busy = true);
                } else {
                    let note = if waiting.is_err() {
                        "Could not confirm this permission response."
                    } else {
                        "This permission request is no longer active."
                    };
                    store.edit(id, |t| {
                        if let Some(entry) = t.entries.iter_mut().find(|e| e.id == entry_id) {
                            entry.kind = Kind::Note(note.into());
                            entry.revision += 1;
                        }
                    });
                }
            });
            return;
        }

        if answer == Answer::Declined {
            let refused = if request.refused.is_empty() {
                "Understood. I won’t do that.".to_string()
            } else {
                request.refused
            };
            let is_chat = untrack(|| self.read(id, Session::is_chat));
            if is_chat {
                let run = self.begin(id, |t| pause(&mut t.plan));
                self.stream_reply(id, run, refused);
            } else {
                self.edit(id, |t| {
                    pause(&mut t.plan);
                    store.push_from(t, bot, Kind::Reply(refused));
                });
            }
            return;
        }
        if answer == Answer::Always {
            self.allow_always(bot, &request);
        }

        let actions = request.then;
        let Some(first) = actions.first().copied() else {
            return;
        };
        let mut activity = 0;
        let run = self.begin(id, |t| {
            activity = store.push_from(t, bot, Kind::Steps(vec![first.started()]));
        });
        let mut at = 0;
        for (index, action) in actions.iter().copied().enumerate() {
            at += 1400 + index as u64 * 1200;
            let next = actions.get(index + 1).copied();
            let outcome = request.outcome.clone();
            self.later(id, run, at, move |store, t| {
                update_steps(t, activity, |steps| {
                    steps[index] = action.finished();
                    steps.extend(next.map(Action::started));
                });
                advance(&mut t.plan);
                store.record(bot, format!("{} · {}", action.done, action.result));
                if next.is_none() {
                    t.plan.iter_mut().for_each(|s| s.progress = Progress::Done);
                    if t.is_chat() {
                        set_timeout(
                            move || store.stream_reply(id, run, outcome),
                            Duration::from_millis(120),
                        );
                    } else {
                        t.busy = false;
                        store.push_from(t, bot, Kind::Reply(outcome));
                    }
                }
            });
        }
    }

    /// Tries again after a fault, or runs the report again.
    pub fn retry(&self, id: u32) {
        if self.backend_ready.get_untracked() {
            self.begin(id, |t| t.fault = None);
            self.dispatch(commands::RETRY_RUN, serde_json::json!({ "session_id": id }));
            return;
        }
        let server_url = self
            .settings
            .with_untracked(|s| s.local_server.base_url.clone());
        let run = self.begin(id, |t| t.fault = None);
        self.later(id, run, 1800, move |store, t| {
            t.busy = false;
            t.entries.iter_mut().for_each(mark_read);
            store.record(t.bot, "Ran the nightly report · 3 updates");
            store.push(
                t,
                Kind::Steps(vec![step(
                    "Reached the model server",
                    &server_url,
                    State::Idle,
                    "",
                )]),
            );
            store.push(
                t,
                Kind::Reply(
                    "Connected. The report found 3 dependency updates and no failing checks."
                        .into(),
                ),
            );
            store.routines.update(|all| {
                for r in all.iter_mut().filter(|r| r.ran_in == Some(id)) {
                    r.last_error = None;
                    r.last_run = Some("Just now".into());
                }
            });
            store.finish_turn_or_drain(id, run);
        });
    }
}

/// Takes out the whole reply that `entry_id` is part of, as the backend does:
/// everything its speaker thought and said since they were last asked.
fn drop_turn(entries: &mut Vec<Entry>, entry_id: u32) {
    let Some(at) = entries.iter().position(|e| e.id == entry_id) else {
        return;
    };
    let speaker = entries[at].from;
    let asks = |e: &Entry| {
        matches!(
            e.kind,
            Kind::Said { .. } | Kind::Routine(_) | Kind::Handoff { .. } | Kind::Note(_)
        )
    };
    let start = entries[..at].iter().rposition(asks).map_or(0, |i| i + 1);
    let end = entries[at..]
        .iter()
        .position(asks)
        .map_or(entries.len(), |i| at + i);
    let mut index = 0;
    entries.retain(|e| {
        let in_turn = (start..end).contains(&index) && e.from == speaker;
        index += 1;
        e.id != entry_id
            && !(in_turn
                && matches!(
                    e.kind,
                    Kind::Reply(_) | Kind::Streaming(_) | Kind::Thinking(_)
                ))
    });
}

/// Inserts a queued message in priority order: `Steer` items stay ahead of `Queue` items,
/// preserving FIFO order within each group.
fn insert_queued(queue: &mut Vec<QueuedMessage>, item: QueuedMessage) {
    match item.mode {
        BusySendMode::Steer => {
            let at = queue
                .iter()
                .position(|q| q.mode != BusySendMode::Steer)
                .unwrap_or(queue.len());
            queue.insert(at, item);
        }
        BusySendMode::Queue => queue.push(item),
    }
}

/// Changes a queued message's mode and repositions it so `Steer` items always precede `Queue` items.
fn reprioritize_queued(queue: &mut Vec<QueuedMessage>, queue_id: u32, mode: BusySendMode) {
    let Some(pos) = queue.iter().position(|q| q.id == queue_id) else {
        return;
    };
    let mut item = queue.remove(pos);
    item.mode = mode;
    insert_queued(queue, item);
}

/// Pops the highest-priority queued message: first `Steer` item if any exist, otherwise FIFO front.
fn pop_next_queued(queue: &mut Vec<QueuedMessage>) -> Option<QueuedMessage> {
    if queue.is_empty() {
        return None;
    }
    let idx = queue
        .iter()
        .position(|q| q.mode == BusySendMode::Steer)
        .unwrap_or(0);
    Some(queue.remove(idx))
}

impl Action {
    fn started(self) -> Step {
        step(self.running, self.doing, State::Working, "")
    }

    fn finished(self) -> Step {
        step(self.done, self.result, State::Idle, self.output)
    }
}

/// Marks something you said as taken in.
fn mark_read(entry: &mut Entry) {
    if matches!(entry.kind, Kind::Said { .. }) && !entry.read {
        entry.read = true;
        entry.revision += 1;
    }
}

/// Gives a sample entry its time, and the reaction its bot gave it.
fn stamp(session: &mut Session, index: usize, at: Option<&str>, theirs: Option<&str>) {
    let bot = session.bot;
    if let Some(entry) = session.entries.get_mut(index) {
        entry.at = at.map(str::to_string);
        entry.reactions.extend(theirs.map(|emoji| Pinned {
            emoji: emoji.into(),
            by: bot,
        }));
    }
}

/// Moves a plan on by one step.
fn advance(plan: &mut [PlanStep]) {
    if let Some(now) = plan.iter().position(|s| s.progress == Progress::Now) {
        plan[now].progress = Progress::Done;
        if let Some(next) = plan.get_mut(now + 1) {
            next.progress = Progress::Now;
        }
    }
}

/// Leaves a plan where it is, with no step under way.
fn pause(plan: &mut [PlanStep]) {
    plan.iter_mut()
        .filter(|s| s.progress == Progress::Now)
        .for_each(|s| s.progress = Progress::Next);
}

fn update_steps(session: &mut Session, entry_id: u32, f: impl FnOnce(&mut Vec<Step>)) {
    if let Some(entry) = session.entries.iter_mut().find(|e| e.id == entry_id) {
        if let Kind::Steps(steps) = &mut entry.kind {
            f(steps);
            entry.revision += 1;
        }
    }
}

fn shorten(text: &str, limit: usize) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() <= limit {
        line.to_string()
    } else {
        let cut: String = line.chars().take(limit).collect();
        format!("{}…", cut.trim_end())
    }
}

/// Decides whether a chat message is a non-simple task that warrants a live
/// step-by-step checklist, and returns tailored steps for it.
fn plan_for_task(text: &str, has_files: bool) -> Option<Vec<String>> {
    let trimmed = text.trim();
    if trimmed.is_empty() && !has_files {
        return None;
    }

    let lower = trimmed.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|w| !w.is_empty())
        .collect();

    let has_word = |list: &[&str]| words.iter().any(|w| list.contains(w));

    let audit_verbs = [
        "audit", "review", "inspect", "evaluate", "assess", "critique",
    ];
    let fix_verbs = [
        "fix",
        "debug",
        "investigate",
        "diagnose",
        "resolve",
        "troubleshoot",
    ];
    let build_verbs = [
        "implement",
        "build",
        "create",
        "add",
        "design",
        "setup",
        "configure",
        "integrate",
        "wire",
        "write",
        "make",
    ];
    let refactor_verbs = [
        "refactor", "clean", "cleanup", "optimize", "migrate", "redesign", "rename", "extract",
        "convert", "replace", "upgrade", "update",
    ];
    let general_verbs = [
        "analyze",
        "analyse",
        "compare",
        "plan",
        "check",
        "deploy",
        "benchmark",
        "profile",
        "document",
        "test",
        "verify",
    ];

    let multi_part = trimmed.contains('\n')
        || trimmed.contains(';')
        || trimmed.contains(',')
        || lower.contains(" and ")
        || lower.contains(" then ")
        || lower.contains(" also ")
        || lower.contains("set up")
        || lower.contains("hook up");

    let is_complex = has_files
        || multi_part
        || words.len() >= 7
        || has_word(&audit_verbs)
        || has_word(&fix_verbs)
        || has_word(&build_verbs)
        || has_word(&refactor_verbs)
        || has_word(&general_verbs);

    if !is_complex {
        return None;
    }

    let steps: &[&str] = if has_word(&audit_verbs) {
        &[
            "Load project guidelines and design rules",
            "Read relevant source files and styles",
            "Check layout, contrast and edge cases",
            "Verify against existing checks and tests",
            "Write up ranked findings",
        ]
    } else if has_word(&fix_verbs) {
        &[
            "Locate relevant files and trace the issue",
            "Isolate root cause and check edge cases",
            "Draft a focused fix",
            "Verify behavior and check for regressions",
        ]
    } else if has_word(&refactor_verbs) {
        &[
            "Map current structure and call sites",
            "Plan safe incremental changes",
            "Apply the updates cleanly",
            "Verify formatting and tests",
        ]
    } else if has_word(&build_verbs) {
        &[
            "Inspect existing architecture and conventions",
            "Outline components and state changes",
            "Implement the requested changes",
            "Run checks and verify edge cases",
        ]
    } else {
        &[
            "Gather context from the workspace",
            "Inspect relevant files and constraints",
            "Work through the requested task",
            "Verify results and summarize",
        ]
    };

    Some(steps.iter().map(|s| (*s).to_string()).collect())
}

/// Whether someone is new here: they have not been welcomed, and have no
/// cloud provider set up. Someone already using the app is never welcomed.
pub fn needs_welcome(settings: &AppSettings) -> bool {
    !settings.onboarded && !settings.providers.iter().any(|p| p.is_configured())
}

/// The first odd id after `after`.
fn next_odd(after: u32) -> u32 {
    let next = after.saturating_add(1);
    if next % 2 == 1 {
        next
    } else {
        next.saturating_add(1)
    }
}

fn now_unix_secs() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        (web_sys::js_sys::Date::now() / 1000.0) as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}

fn format_when_relative(updated_at: i64, now: i64, fallback: &str) -> String {
    let diff = now.saturating_sub(updated_at);
    if diff < 60 {
        return "Just now".into();
    }
    if diff < 3600 {
        return format!("{}m ago", diff / 60);
    }
    if diff < 86400 {
        return format!("{}h ago", diff / 3600);
    }
    if diff < 172_800 {
        return "Yesterday".into();
    }
    if diff < 604_800 {
        return format!("{}d ago", diff / 86400);
    }
    #[cfg(target_arch = "wasm32")]
    {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let date = web_sys::js_sys::Date::new(&leptos::wasm_bindgen::JsValue::from_f64(
            (updated_at as f64) * 1000.0,
        ));
        let now_date = web_sys::js_sys::Date::new(&leptos::wasm_bindgen::JsValue::from_f64(
            (now as f64) * 1000.0,
        ));
        let month = MONTHS
            .get(date.get_month() as usize)
            .copied()
            .unwrap_or("");
        let day = date.get_date();
        let year = date.get_full_year();
        if !month.is_empty() {
            return if year == now_date.get_full_year() {
                format!("{month} {day}")
            } else {
                format!("{month} {day}, {year}")
            };
        }
    }
    if !fallback.is_empty() && !matches!(fallback, "Just now" | "Today" | "Now") {
        fallback.to_string()
    } else {
        format!("{}d ago", diff / 86400)
    }
}

/// The highest id the backend has used or kept.
fn highest_id(state: &BootstrapState) -> u32 {
    let sessions = state.sessions.iter().flat_map(|s| {
        std::iter::once(s.id)
            .chain(s.entries.iter().map(|e| e.id))
            .chain(s.bot)
            .chain(s.group_members.iter().copied())
    });
    let bots = state.bots.iter().flat_map(|b| [b.id, b.session]);
    let routines = state.routines.iter().map(|r| r.id);
    let facts = state.facts.iter().map(|f| f.id);
    sessions
        .chain(bots)
        .chain(routines)
        .chain(facts)
        .chain(std::iter::once(state.next_id))
        .max()
        .unwrap_or_default()
}

/// Whether an entry is something done on the way to a reply: steps, or a
/// thought.
fn is_activity(entry: &Entry) -> bool {
    matches!(entry.kind, Kind::Steps(_) | Kind::Thinking(_))
}

/// The entries of a thread as it shows them. A run of activity, steps and
/// thoughts by one speaker with nothing else between them, is shown as one;
/// everything else stands alone. A new stretch of the day starts a new run.
pub fn folded(entries: &[Entry]) -> Vec<Vec<Entry>> {
    let mut shown: Vec<Vec<Entry>> = Vec::new();
    for entry in entries {
        let joins = is_activity(entry)
            && entry.at.is_none()
            && shown.last().and_then(|run| run.last()).is_some_and(|last| {
                is_activity(last)
                    && (last.from == entry.from || last.from.is_none() || entry.from.is_none())
            });
        match shown.last_mut() {
            Some(run) if joins => run.push(entry.clone()),
            _ => shown.push(vec![entry.clone()]),
        }
    }
    shown
}

/// What a run of activity did, in order.
pub fn acts(run: &[Entry]) -> Vec<Act> {
    run.iter()
        .flat_map(|entry| match &entry.kind {
            Kind::Steps(steps) => steps.iter().cloned().map(Act::Step).collect(),
            Kind::Thinking(block) => vec![Act::Thought(*block)],
            _ => Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        folded, insert_queued, plan_for_task, pop_next_queued, reprioritize_queued, short_tokens,
        BusySendMode, Entry, Kind, QueuedMessage,
    };
    use crate::components::State;

    #[test]
    fn bulk_memory_scopes_are_unambiguous_on_the_wire() {
        use super::MemorySelection;
        use serde_json::json;

        assert_eq!(json!(MemorySelection::Global), "global");
        assert_eq!(json!(MemorySelection::All), "all");
        assert_eq!(json!(MemorySelection::Ids([9].into())), json!({"ids": [9]}));
        assert_eq!(json!(MemorySelection::Ids(Default::default())), json!({"ids": []}));
    }

    #[test]
    fn permission_events_keep_web_and_external_actions_separate() {
        let mut event = serde_json::json!({
            "type": "permission_requested", "session_id": 1, "request_id": "sample",
            "question": "Continue?", "edits": false, "runs": false, "web": true
        });
        // The previous wire format has no external field.
        let previous: super::BackendEvent = serde_json::from_value(event.clone()).unwrap();
        assert!(matches!(previous, super::BackendEvent::PermissionRequested {
            web: true, external: false, ..
        }));
        event["external"] = true.into();
        event["web"] = false.into();
        let current: super::BackendEvent = serde_json::from_value(event).unwrap();
        assert!(matches!(current, super::BackendEvent::PermissionRequested {
            web: false, external: true, ..
        }));
    }

    #[test]
    fn token_counts_read_short() {
        assert_eq!(short_tokens(900), "900");
        assert_eq!(short_tokens(8_192), "8k");
        assert_eq!(short_tokens(32_768), "32k");
        assert_eq!(short_tokens(128_000), "128k");
        assert_eq!(short_tokens(131_072), "131k");
        assert_eq!(short_tokens(1_000_000), "1M");
        assert_eq!(short_tokens(1_048_576), "1.05M");
        assert_eq!(short_tokens(2_000_000), "2M");
    }

    fn steps(id: u32, titles: &[&str]) -> Entry {
        Entry::new(
            id,
            Kind::Steps(
                titles
                    .iter()
                    .map(|title| super::step(title, "", State::Idle, ""))
                    .collect(),
            ),
        )
    }

    fn ids(shown: &[Vec<Entry>]) -> Vec<Vec<u32>> {
        shown
            .iter()
            .map(|run| run.iter().map(|e| e.id).collect())
            .collect()
    }

    #[test]
    fn new_ids_start_above_everything_kept_and_never_meet_the_backends() {
        let state: super::BootstrapState = serde_json::from_value(serde_json::json!({
            "next_id": 2400,
            "sessions": [{
                "id": 1001, "bot": null, "group_name": null, "group_members": [],
                "title": "hey", "workspace": "~", "when": "", "files": [],
                "entries": [{
                    "id": 2611, "body": { "kind": "said", "text": "hey", "files": [] },
                    "at": null, "read": true, "from": null, "reply_to": null, "edited": false
                }],
                "plan": [], "fault": null, "usage": null
            }]
        }))
        .expect("a kept chat reads back");
        let highest = super::highest_id(&state);
        assert_eq!(highest, 2611);
        // The interface counts on odd ids, the backend on even ones
        let next = super::next_odd(highest);
        assert!(next > highest && next % 2 == 1);
        assert_eq!(super::next_odd(2612), 2613);
    }

    #[test]
    fn activity_with_nothing_said_between_is_shown_as_one() {
        let entries = vec![
            Entry::new(1, Kind::Reply("I'll look that up.".into())),
            steps(2, &["Search web · a", "Search web · b"]),
            steps(3, &["Fetch https://example.com"]),
            steps(4, &["Read notes.md"]),
            Entry::new(5, Kind::Reply("Let me pull a couple more angles.".into())),
            steps(6, &["Search web · c"]),
            Entry::new(7, Kind::Note("Steered".into())),
            steps(8, &["Fetch https://example.org"]),
        ];
        assert_eq!(
            ids(&folded(&entries)),
            vec![vec![1], vec![2, 3, 4], vec![5], vec![6], vec![7], vec![8]]
        );
    }

    #[test]
    fn activity_by_different_bots_stays_apart() {
        let mut first = steps(1, &["Search web · a"]);
        first.from = Some(10);
        let mut second = steps(2, &["Search web · b"]);
        second.from = Some(11);
        let mut third = steps(3, &["Read notes.md"]);
        third.from = Some(11);
        assert_eq!(
            ids(&folded(&[first, second, third])),
            vec![vec![1], vec![2, 3]]
        );
    }

    fn q(id: u32, text: &str, mode: BusySendMode) -> QueuedMessage {
        QueuedMessage {
            id,
            text: text.into(),
            files: Vec::new(),
            reply_to: None,
            mode,
        }
    }

    #[test]
    fn steering_last_queued_message_runs_ahead_of_regular_queued_messages() {
        let mut queue = Vec::new();
        insert_queued(&mut queue, q(1, "first", BusySendMode::Queue));
        insert_queued(&mut queue, q(2, "second", BusySendMode::Queue));
        insert_queued(&mut queue, q(3, "third", BusySendMode::Queue));

        // Promote the last item to Steer: it must jump ahead of regular queued items
        reprioritize_queued(&mut queue, 3, BusySendMode::Steer);
        assert_eq!(queue[0].id, 3);
        assert_eq!(queue[1].id, 1);
        assert_eq!(queue[2].id, 2);

        let first_out = pop_next_queued(&mut queue).expect("steered item first");
        assert_eq!(first_out.id, 3);
        assert_eq!(first_out.mode, BusySendMode::Steer);

        let second_out = pop_next_queued(&mut queue).expect("remaining FIFO");
        assert_eq!(second_out.id, 1);
    }

    #[test]
    fn simple_messages_skip_plan_and_complex_tasks_generate_one() {
        assert!(plan_for_task("hello", false).is_none());
        assert!(plan_for_task("what is 2 + 2?", false).is_none());
        assert!(plan_for_task("explain closures briefly", false).is_none());

        let audit = plan_for_task("Audit the UI", false).expect("audit should generate a plan");
        assert_eq!(audit.len(), 5);
        assert!(audit[0].contains("guidelines"));

        let multi = plan_for_task("Read the config and summarize changes", false)
            .expect("multi-clause task should generate a plan");
        assert!(multi.len() >= 4);

        assert!(plan_for_task("Look at this", true).is_some());
    }
}

fn parse_state(raw: &str) -> State {
    match raw {
        "working" => State::Working,
        "waiting" => State::Waiting,
        "fault" => State::Fault,
        _ => State::Idle,
    }
}

fn step(title: &str, detail: &str, state: State, output: &str) -> Step {
    step_with_input(title, detail, state, "", output)
}

fn step_with_input(title: &str, detail: &str, state: State, input: &str, output: &str) -> Step {
    Step {
        title: title.into(),
        detail: detail.into(),
        state,
        input: input.into(),
        output: output.into(),
        tool: String::new(),
    }
}

// ---------- Memory, as the preview hears it ----------

/// What a message asks of a bot's memory.
enum Asked {
    Keep(String),
    Recall,
    Drop(String),
}

/// A stand-in for the model, which will judge for itself what is worth keeping.
fn asked_of_memory(text: &str) -> Option<Asked> {
    let line = text.trim();
    let plain = line.to_ascii_lowercase();
    if plain.contains("what do you remember") || plain.contains("what do you know about me") {
        return Some(Asked::Recall);
    }
    if plain.ends_with('?') {
        return None;
    }
    let skip = if plain.starts_with("please ") { 7 } else { 0 };
    let (line, plain) = (&line[skip..], &plain[skip..]);
    for opening in ["remember that ", "remember: ", "remember "] {
        if plain.starts_with(opening) {
            return Some(Asked::Keep(sentence(&line[opening.len()..])));
        }
    }
    if let Some(about) = plain.strip_prefix("forget ") {
        return Some(Asked::Drop(about.to_string()));
    }
    // Things it keeps without being told to
    ["i prefer ", "i like ", "always ", "never ", "from now on"]
        .iter()
        .any(|opening| plain.starts_with(opening))
        .then(|| Asked::Keep(sentence(line)))
}

/// The fact that shares the most telling words with a description.
fn closest<'a>(facts: impl Iterator<Item = &'a Fact>, about: &str) -> Option<&'a Fact> {
    let words: Vec<&str> = about
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| word.len() > 3 && !["that", "about", "what", "this", "your"].contains(word))
        .collect();
    facts
        .map(|fact| {
            let text = fact.text.to_ascii_lowercase();
            (
                words.iter().filter(|word| text.contains(*word)).count(),
                fact,
            )
        })
        .filter(|(shared, _)| *shared > 0)
        .max_by_key(|(shared, _)| *shared)
        .map(|(_, fact)| fact)
}

/// Sets words down as a sentence.
fn sentence(words: &str) -> String {
    let words = words.trim();
    let mut letters = words.chars();
    let mut line: String = letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default();
    if !line.is_empty() && !line.ends_with(['.', '!', '?']) {
        line.push('.');
    }
    line
}

// ---------- Samples ----------

const SYNC_ACTIONS: [Action; 2] = [
    Action {
        running: "Editing tests/sync.rs",
        done: "Edited tests/sync.rs",
        doing: "",
        result: "1 line",
        output: "",
    },
    Action {
        running: "Running the sync test 20 times",
        done: "Ran the sync test 20 times",
        doing: "cargo test sync",
        result: "20 passed",
        output:
            "running 1 test\ntest sync::delivers_in_order ... ok\n\n20 runs, 20 passed, 0 failed",
    },
];

const CONFIG_ACTIONS: [Action; 1] = [Action {
    running: "Running the config tests",
    done: "Ran the config tests",
    doing: "cargo test config",
    result: "9 passed",
    output: "running 9 tests\n\n9 passed, 0 failed",
}];

const AUDIT_ACTIONS: [Action; 1] = [Action {
    running: "Running cargo audit",
    done: "Ran cargo audit",
    doing: "cargo audit",
    result: "2 advisories",
    output: "Scanning Cargo.lock (214 crates)\nwarning: 2 advisories found",
}];

fn plan(titles: &[&str], now: usize) -> Vec<PlanStep> {
    titles
        .iter()
        .enumerate()
        .map(|(index, title)| PlanStep {
            title: title.to_string(),
            progress: match index.cmp(&now) {
                std::cmp::Ordering::Less => Progress::Done,
                std::cmp::Ordering::Equal => Progress::Now,
                std::cmp::Ordering::Greater => Progress::Next,
            },
        })
        .collect()
}

fn said(text: &str) -> Kind {
    Kind::Said {
        text: text.into(),
        files: Vec::new(),
    }
}

fn reply(text: &str) -> Kind {
    Kind::Reply(text.into())
}

/// A conversation with nothing in it yet.
pub(super) fn blank(id: u32, bot: Option<u32>, workspace: &str) -> Session {
    Session {
        id,
        bot,
        group: None,
        typing: None,
        title: String::new(),
        workspace: workspace.into(),
        when: "Just now".into(),
        updated_at: Some(now_unix_secs()),
        files: Vec::new(),
        entries: Vec::new(),
        plan: Vec::new(),
        subagents: Vec::new(),
        queue: Vec::new(),
        background_queue: Vec::new(),
        active_routine: None,
        busy: false,
        fault: None,
        usage: None,
        pinned: false,
        category: None,
        run: 0,
    }
}

fn session(
    id: u32,
    bot: Option<u32>,
    workspace: &str,
    title: &str,
    when: &str,
    kinds: Vec<Kind>,
) -> Session {
    Session {
        title: title.into(),
        when: when.into(),
        updated_at: None,
        entries: kinds
            .into_iter()
            .zip(1..)
            .map(|(kind, entry)| Entry {
                from: bot,
                // Numbered apart from other conversations, so quotes stay put
                ..Entry::new(id * 100 + entry, kind)
            })
            .collect(),
        ..blank(id, bot, workspace)
    }
}

/// Three bots working out a release together.
fn sample_group(workspace: &str) -> Session {
    let mut release = Session {
        group: Some(Group {
            name: RwSignal::new("Lantern release".into()),
            members: RwSignal::new(vec![CHIEF, ENGINEER, WATCH]),
        }),
        ..session(
            RELEASE_GROUP,
            None,
            workspace,
            "",
            "Monday",
            vec![
                said("Can we get the release ready this week?"),
                reply("I’ll keep track. @Engineer, can you check that the changelog is complete?"),
                reply("It’s missing the config key rename. I’ll add it."),
                reply("Two dependency updates are safe to take before the release."),
            ],
        )
    };
    for (index, bot) in [(1, CHIEF), (2, ENGINEER), (3, WATCH)] {
        release.entries[index].from = Some(bot);
    }
    release.entries[0].at = Some("Monday 16:05".into());
    release.entries[0].read = true;
    let pin = |emoji: &str, by| Pinned {
        emoji: emoji.into(),
        by,
    };
    release.entries[0].reactions = vec![pin("👍", Some(CHIEF)), pin("👍", Some(ENGINEER))];
    release.entries[2].reactions = vec![pin("🎉", None), pin("👀", Some(CHIEF))];
    release.entries[2].reply_to = Some(release.entries[1].id);
    release
}

/// Three chats, then the conversation of each sample bot, then a group.
fn sample_sessions(workspace: &str) -> Vec<Session> {
    let sync = Session {
        files: vec!["tests/sync.rs".into(), "src/client.rs".into()],
        plan: plan(&["Reproduce", "Find the cause", "Edit", "Verify"], 2),
        subagents: vec![Subagent {
            id: "sub-sync-runner".into(),
            role: "Test Runner".into(),
            prompt: "Run tests/sync.rs 20 times and isolate the timing race.".into(),
            model: "Qwen4 35B".into(),
            state: State::Idle,
            detail: "Done".into(),
            steps: vec![step_with_input(
                "Ran sync suite 20 times",
                "4 failed",
                State::Fault,
                "cargo test sync -- --nocapture",
                "test sync::delivers_in_order ... FAILED\n  expected 3 messages, found 2\n\n20 runs, 16 passed, 4 failed",
            )],
            messages: vec![SubagentNote {
                from_user: false,
                text: "Confirmed the 50ms sleep races whenever the server ack takes >50ms.".into(),
            }],
            summary: Some("Reproduced 4/20 failures caused by fixed 50ms sleep before server ack.".into()),
        }],
        usage: Some(UsageStats {
            model: "Qwen4 35B".into(),
            input_tokens: 4_820,
            output_tokens: 612,
            cached_tokens: 3_940,
            elapsed_ms: 2_340,
        }),
        ..session(
            1,
            None,
            workspace,
            "Fix the flaky sync test",
            "9:14",
            vec![
                said("The sync test fails about one run in five. Find out why and fix it."),
                reply("I’ll reproduce it first, then look at how the test waits for the server."),
                Kind::Subagent {
                    id: "sub-sync-runner".into(),
                    role: "Test Runner".into(),
                },
                Kind::Steps(vec![
                    step_with_input(
                        "Searched the workspace",
                        "3 matches",
                        State::Idle,
                        "rg \"delivers_in_order\" tests/ src/",
                        "tests/sync.rs\nsrc/client.rs\nsrc/server.rs",
                    ),
                    step_with_input(
                        "Read tests/sync.rs",
                        "148 lines",
                        State::Idle,
                        "read_file tests/sync.rs (1..148)",
                        "",
                    ),
                    step_with_input(
                        "Ran the sync test 20 times",
                        "4 failed",
                        State::Fault,
                        "cargo test sync -- --nocapture",
                        "test sync::delivers_in_order ... FAILED\n  expected 3 messages, found 2\n\n20 runs, 16 passed, 4 failed",
                    ),
                ]),
                reply(
                    "The test reads the result 50 ms after sending, but the server sometimes takes longer. \
                     Waiting for the server to acknowledge the message removes the race.",
                ),
                Kind::Change {
                    file: "tests/sync.rs".into(),
                    removed: vec!["sleep(Duration::from_millis(50)).await;".into()],
                    added: vec!["client.acknowledged().await?;".into()],
                    reverted: false,
                },
                Kind::Ask(Request {
                    id: "req-sync-1".into(),
                    question: "Edit tests/sync.rs, then run the test 20 more times.".into(),
                    command: Some("cargo test sync".into()),
                    edits: true,
                    runs: true,
                    web: false,
                    external: false,
                    answer: None,
                    then: &SYNC_ACTIONS,
                    outcome: "Fixed. The test now waits for the server to acknowledge the message, \
                              and it passed 20 runs out of 20."
                        .into(),
                    refused: "Nothing was changed. Ask again when you want the edit.".into(),
                }),
            ],
        )
    };

    let audit = Session {
        files: vec!["Cargo.lock".into()],
        plan: plan(&["Read the lockfile", "Run the audit", "Report"], 1),
        ..session(
            5,
            None,
            workspace,
            "Check for security advisories",
            "8:30",
            vec![
                said("Check whether any of our dependencies have known security advisories."),
                reply("I’ve read the lockfile. The audit needs to run a command."),
                Kind::Ask(Request {
                    id: "req-audit-1".into(),
                    question: format!("Run cargo audit in {workspace}. It changes no files."),
                    command: Some("cargo audit".into()),
                    edits: false,
                    runs: true,
                    web: false,
                    external: false,
                    answer: None,
                    then: &AUDIT_ACTIONS,
                    outcome:
                        "Two advisories, both in crates used only by tests. Updating them is safe."
                            .into(),
                    refused: "I didn’t run the audit. Ask again when you want it.".into(),
                }),
            ],
        )
    };

    let config = session(
        4,
        None,
        workspace,
        "Rename the config keys",
        "Monday",
        vec![
            said("Rename the old config keys to snake_case."),
            reply(
                "Done. I renamed 11 keys in config.toml and updated the 4 places that read them.",
            ),
        ],
    );

    let mut chief = session(
        CHIEF_SESSION,
        Some(CHIEF),
        workspace,
        "",
        "8:00",
        vec![
            said("Keep an eye on my projects and tell me each morning what changed."),
            reply("Will do. You’ll find it here every day at 8:00."),
            Kind::Remembered(5),
            Kind::Routine("Morning summary".into()),
            reply("Morning. Watch’s nightly report didn’t run last night."),
            reply("Archivist has started on your design notes."),
        ],
    );
    stamp(&mut chief, 0, Some("Monday 17:40"), Some("👍"));
    stamp(&mut chief, 3, Some("Today 8:00"), None);

    let mut engineer = session(
        ENGINEER_SESSION,
        Some(ENGINEER),
        workspace,
        "",
        "Monday",
        vec![
            Kind::Handoff { from: CHIEF },
            reply("I’ll watch the config loader for the old key names."),
            Kind::Remembered(4),
            reply("Mind if I run its tests now, to be sure nothing still reads them?"),
            Kind::Ask(Request {
                id: "req-eng-1".into(),
                question: format!("Run cargo test config in {workspace}. It changes no files."),
                command: Some("cargo test config".into()),
                edits: false,
                runs: true,
                web: false,
                external: false,
                answer: None,
                then: &CONFIG_ACTIONS,
                outcome: "All 9 pass, and nothing reads the old names any more.".into(),
                refused: "No problem. I’ll leave them for now.".into(),
            }),
        ],
    );
    stamp(&mut engineer, 0, Some("Today 9:30"), None);

    let mut archivist = Session {
        workspace: "~/notes".into(),
        plan: plan(
            &["Read the notes", "Build the index", "Check the results"],
            1,
        ),
        busy: true,
        ..session(
            ARCHIVIST_SESSION,
            Some(ARCHIVIST),
            "~/notes",
            "",
            "8:52",
            vec![
                said("Read through my design notes and make them searchable."),
                reply("On it. I’ll message you when the index is ready."),
                Kind::Steps(vec![
                    step("Read the notes folder", "86 files", State::Idle, ""),
                    step("Building the index", "52 of 86", State::Working, ""),
                ]),
            ],
        )
    };
    stamp(&mut archivist, 0, Some("Today 8:52"), Some("👍"));
    archivist.entries.iter_mut().for_each(mark_read);

    let mut watch = Session {
        fault: Some(UNREACHED.into()),
        ..session(
            WATCH_SESSION,
            Some(WATCH),
            workspace,
            "",
            "Yesterday",
            vec![
                said("Every night, send me a summary of dependency updates."),
                reply("You’ll have it every day at 23:00."),
                Kind::Routine("Nightly report".into()),
                reply("Last night’s report didn’t run."),
            ],
        )
    };
    stamp(&mut watch, 0, Some("Sunday 19:12"), None);
    stamp(&mut watch, 2, Some("Yesterday 23:00"), None);
    if let Some(entry) = watch.entries.get_mut(1) {
        entry.reactions.push(Pinned {
            emoji: "❤️".into(),
            by: None,
        });
    }
    for entry in chief.entries.iter_mut().chain(watch.entries.iter_mut()) {
        mark_read(entry);
    }

    vec![
        sync,
        audit,
        config,
        chief,
        engineer,
        archivist,
        watch,
        sample_group(workspace),
    ]
}

fn sample_facts() -> Vec<Fact> {
    let fact = |id, text: &str, source: &str, bot| Fact {
        id,
        text: text.into(),
        source: source.into(),
        bot,
    };
    vec![
        fact(
            1,
            "Prefers small, focused changes over broad rewrites.",
            "Fix the flaky sync test",
            None,
        ),
        fact(
            2,
            "Run the tests before calling anything done.",
            "its conversation",
            Some(ENGINEER),
        ),
        fact(
            3,
            "Design notes live in the notes folder.",
            "its conversation",
            Some(ARCHIVIST),
        ),
        fact(
            4,
            "Config keys are written in snake_case.",
            "its conversation",
            Some(ENGINEER),
        ),
        fact(
            5,
            "You want to hear each morning what changed in your projects.",
            "its conversation",
            Some(CHIEF),
        ),
    ]
}

fn sample_log() -> Vec<Work> {
    let work = |bot, day: &str, at: &str, what: &str| Work {
        bot,
        day: day.into(),
        at: at.into(),
        what: what.into(),
    };
    vec![
        work(
            ENGINEER,
            "Today",
            "9:30",
            "Took over the config loader from Chief",
        ),
        work(
            ARCHIVIST,
            "Today",
            "8:52",
            "Read the notes folder · 86 files",
        ),
        work(CHIEF, "Today", "8:00", "Summed up what changed overnight"),
        work(
            CHIEF,
            "Today",
            "8:00",
            "Noted that Watch’s nightly report didn’t run",
        ),
        work(
            WATCH,
            "Yesterday",
            "23:00",
            "Nightly report didn’t run: no answer from the model server",
        ),
        work(CHIEF, "Monday", "17:40", "Set up the morning summary"),
        work(WATCH, "Sunday", "19:12", "Set up the nightly report"),
    ]
}

/// A token count as a meter shows it: 8k, 128k, 1M, 1.05M.
pub fn short_tokens(tokens: u32) -> String {
    if tokens >= 1_000_000 {
        let millions = format!("{:.2}", f64::from(tokens) / 1_000_000.0);
        format!("{}M", millions.trim_end_matches('0').trim_end_matches('.'))
    } else if tokens >= 1_000 {
        format!("{}k", tokens / 1_000)
    } else {
        tokens.to_string()
    }
}
