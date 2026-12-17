//! Persistent desktop state, atomic disk storage, permission gates,
//! priority message queues, and live run / subagent coordination.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
        Arc, Condvar, Mutex, OnceLock, Weak,
    },
    time::{Duration, Instant},
};

use chrono::{Datelike, DateTime, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{mpsc, oneshot, watch};

use crate::{
    mcp::McpRemoteTool,
    os::{atomic_write, create_private_dir},
    protocol::{
        AppSettings, BackendEvent, BackgroundTaskDto, BootstrapState, BotDto, BusySendMode,
        EntryDto, EntryKindDto, FactDto, SessionDto, SkillDto, SubagentDto, SubagentMessageDto,
        WorkDto, BACKEND_EVENT_CHANNEL,
    },
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileSnapshot {
    pub path: String,
    /// `None` means the file did not exist before the edit (revert removes it).
    pub previous_content: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedState {
    pub bootstrap: BootstrapState,
    pub next_id: u32,
    /// Legacy in-state snapshots; new snapshots live on disk under `<data_dir>/snapshots/`.
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub file_snapshots: HashMap<String, FileSnapshot>,
    /// Unix timestamp (seconds) of the last scheduler tick, used for `catch_up_missed`.
    pub last_scheduler_tick_unix: Option<i64>,
}

impl Default for PersistedState {
    fn default() -> Self {
        let settings = AppSettings::default();
        let ws = settings.default_workspace.clone();
        let skills = default_skills();
        let skill_flags = skills.iter().map(|s| s.on).collect::<Vec<_>>();
        let primary_bot = BotDto {
            id: 1,
            name: "Atlas".into(),
            job: "General software engineering, codebase research, and workspace automation."
                .into(),
            instructions:
                "Be concise, verify changes with real tools, and report exact file paths.".into(),
            workspace: String::new(),
            color: Some("#68acff".into()),
            session: 11,
            model: settings.default_model.clone(),
            edit_freely: settings.permissions.edit_freely,
            run_freely: settings.permissions.run_freely,
            web_freely: settings.permissions.web_freely,
            skill_enabled: skill_flags,
        };
        let now_ts = Utc::now().timestamp();
        let bot_session = SessionDto {
            id: 11,
            bot: Some(1),
            group_name: None,
            group_members: Vec::new(),
            title: "Atlas".into(),
            workspace: ws.clone(),
            when: "Just now".into(),
            updated_at: Some(now_ts),
            files: Vec::new(),
            entries: Vec::new(),
            plan: Vec::new(),
            subagents: Vec::new(),
            fault: None,
            usage: None,
            pinned: false,
            category: None,
        };
        let starter_chat = SessionDto {
            id: 1,
            bot: None,
            group_name: None,
            group_members: Vec::new(),
            title: "New chat".into(),
            workspace: ws,
            when: "Just now".into(),
            updated_at: Some(now_ts),
            files: Vec::new(),
            entries: Vec::new(),
            plan: Vec::new(),
            subagents: Vec::new(),
            fault: None,
            usage: None,
            pinned: false,
            category: None,
        };
        Self {
            bootstrap: BootstrapState {
                settings,
                bots: vec![primary_bot],
                sessions: vec![starter_chat, bot_session],
                routines: Vec::new(),
                facts: Vec::new(),
                log: Vec::new(),
                skills,
                primary_bot: Some(1),
                next_id: 0,
                active_sessions: Vec::new(),
            },
            next_id: 2000,
            file_snapshots: HashMap::new(),
            last_scheduler_tick_unix: None,
        }
    }
}

pub fn default_skills() -> Vec<SkillDto> {
    vec![
        SkillDto {
            id: "files".into(),
            name: "Files".into(),
            about: "Read, search and edit files in the workspace.".into(),
            on: true,
        },
        SkillDto {
            id: "terminal".into(),
            name: "Terminal".into(),
            about: "Run commands and read what they print.".into(),
            on: true,
        },
        SkillDto {
            id: "web_search".into(),
            name: "Web search".into(),
            about: "Look things up and cite where they came from.".into(),
            on: true,
        },
        SkillDto {
            id: "browser".into(),
            name: "Browser".into(),
            about: "Open pages and fill in forms.".into(),
            on: false,
        },
        SkillDto {
            id: "messages".into(),
            name: "Messages".into(),
            about: "Send you updates in a chat app.".into(),
            on: false,
        },
        SkillDto {
            id: "schedules".into(),
            name: "Schedules".into(),
            about: "Start work at times you set.".into(),
            on: true,
        },
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionDecision {
    Allowed,
    Always,
    Declined,
}

struct PendingPermission {
    cancel: watch::Receiver<bool>,
    reply: oneshot::Sender<PermissionDecision>,
}

/// A dropped or cancelled tool must not leave a live approval in the queue.
pub struct PermissionWait<'a> {
    state: &'a AppState,
    key: (u32, String),
    pub receiver: oneshot::Receiver<PermissionDecision>,
}

impl Drop for PermissionWait<'_> {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.state.permissions.lock() {
            pending.remove(&self.key);
        }
    }
}

#[derive(Clone, Debug)]
pub struct QueuedItem {
    pub queue_id: u32,
    pub text: String,
    pub files: Vec<String>,
    pub reply_to: Option<u32>,
    pub mode: BusySendMode,
}

#[derive(Clone, Debug)]
pub enum BackgroundJobKind {
    Routine {
        routine_id: u32,
        bot_id: u32,
        name: String,
        about: String,
        cron: String,
    },
    Handoff {
        from_bot: u32,
        target_bot: u32,
        message: String,
    },
}

#[derive(Clone, Debug)]
pub struct BackgroundJob {
    pub id: u32,
    pub label: String,
    pub kind: BackgroundJobKind,
}

impl BackgroundJob {
    pub fn to_dto(&self) -> BackgroundTaskDto {
        let routine_id = match &self.kind {
            BackgroundJobKind::Routine { routine_id, .. } => Some(*routine_id),
            BackgroundJobKind::Handoff { .. } => None,
        };
        BackgroundTaskDto {
            id: self.id,
            routine_id,
            label: self.label.clone(),
        }
    }
}

pub struct ActiveRun {
    pub generation: u64,
    pub cancel: watch::Sender<bool>,
    pub active_bg: Option<BackgroundJob>,
}

pub struct SubagentHandle {
    pub cancel: watch::Sender<bool>,
    pub inbox: mpsc::UnboundedSender<String>,
}

#[derive(Default)]
struct SaveFlags {
    state_dirty: bool,
    settings_dirty: bool,
    /// Retry on the next save or explicit flush, never in a busy loop.
    retry_pending: bool,
    flush_requested: bool,
    first_dirty_at: Option<Instant>,
}

/// All destructive scopes are explicit: JSON null can mean neither Global nor All.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemorySelection {
    All,
    Global,
    Ids(HashSet<u32>),
}

pub struct AppState {
    pub data: Mutex<PersistedState>,
    pub runs: Mutex<HashMap<u32, ActiveRun>>,
    pub queues: Mutex<HashMap<u32, Vec<QueuedItem>>>,
    /// Per-bot/group background queue for schedules & bot-to-bot handoffs waiting behind user turns.
    pub bg_queues: Mutex<HashMap<u32, Vec<BackgroundJob>>>,
    permissions: Mutex<HashMap<(u32, String), PendingPermission>>,
    pub subagents: Mutex<HashMap<String, SubagentHandle>>,
    /// Cached MCP tool schemas keyed by server ID so we don't respawn stdio servers every turn.
    pub mcp_cache: Mutex<HashMap<String, (Instant, Vec<McpRemoteTool>)>>,
    /// Scheduled routines currently executing (or reserved to execute), so the
    /// configured concurrency limit is a real global bound rather than a per-tick one.
    scheduled_running: AtomicUsize,
    /// Atomic copy of `settings.diagnostics.log_level` so filtered logs never lock `data`.
    log_level_rank: AtomicU8,
    http: OnceLock<reqwest::Client>,
    /// Cookie-aware clients for the browser tools, one per session (so one per bot),
    /// each with its own cookie jar. A login made by one bot is never visible to
    /// another bot or chat. Provider and search traffic keeps using `http`, so
    /// site cookies never leak into model or search requests.
    browsers: Mutex<HashMap<u32, reqwest::Client>>,
    /// MCP client that only follows same-origin redirects (plus an http -> https
    /// upgrade on the same host), so a server cannot bounce a session header or
    /// tool request to a different origin.
    mcp_http: OnceLock<reqwest::Client>,
    emitter: OnceLock<AppHandle>,
    /// Maps `"{session_id}:{entry_id}"` and `"{session_id}:{file}"` -> disk snapshot path.
    snapshot_files: Mutex<HashMap<String, PathBuf>>,
    /// Cached DPAPI-encrypted settings so non-settings saves skip re-encrypting & rewriting `settings.json`.
    cached_encrypted_settings: Mutex<Option<AppSettings>>,
    /// Debounced background persistence coordination.
    save_signal: (Mutex<SaveFlags>, Condvar),
    save_worker_started: AtomicBool,
    weak_self: OnceLock<Weak<AppState>>,
}

impl AppState {
    pub fn load() -> Arc<Self> {
        Self::from_persisted(load_persisted_state().unwrap_or_default())
    }

    fn from_persisted(state: PersistedState) -> Arc<Self> {
        let log_rank = crate::os::level_rank(state.bootstrap.settings.diagnostics.log_level);
        let arc = Arc::new(Self {
            data: Mutex::new(state),
            runs: Mutex::new(HashMap::new()),
            queues: Mutex::new(HashMap::new()),
            bg_queues: Mutex::new(HashMap::new()),
            permissions: Mutex::new(HashMap::new()),
            subagents: Mutex::new(HashMap::new()),
            mcp_cache: Mutex::new(HashMap::new()),
            scheduled_running: AtomicUsize::new(0),
            log_level_rank: AtomicU8::new(log_rank),
            http: OnceLock::new(),
            browsers: Mutex::new(HashMap::new()),
            mcp_http: OnceLock::new(),
            emitter: OnceLock::new(),
            snapshot_files: Mutex::new(HashMap::new()),
            cached_encrypted_settings: Mutex::new(None),
            save_signal: (Mutex::new(SaveFlags::default()), Condvar::new()),
            save_worker_started: AtomicBool::new(false),
            weak_self: OnceLock::new(),
        });
        let _ = arc.weak_self.set(Arc::downgrade(&arc));
        arc
    }

    pub fn http(&self) -> &reqwest::Client {
        self.http.get_or_init(|| {
            reqwest::Client::builder()
                .user_agent(concat!("NilAgent/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(15))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
    }

    pub fn mcp_http(&self) -> anyhow::Result<&reqwest::Client> {
        if let Some(existing) = self.mcp_http.get() {
            return Ok(existing);
        }
        // A failed initialization must not silently bypass the redirect policy.
        // Leave the cell empty so a later connection can try again.
        let client = reqwest::Client::builder()
            .user_agent(concat!("NilAgent/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 {
                    return attempt.error("too many MCP redirects");
                }
                let allowed = attempt
                    .previous()
                    .first()
                    .is_some_and(|origin| mcp_redirect_allowed(origin, attempt.url()));
                if allowed {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| anyhow::anyhow!("Could not initialize the restricted MCP client"))?;
        Ok(self.mcp_http.get_or_init(|| client))
    }

    /// The browser client for `session_id`, created on first use. Each session has
    /// its own cookie jar; redirects (including cross-origin ones, as in a real
    /// browser) are followed up to 8 hops.
    pub fn browser_for(&self, session_id: u32) -> reqwest::Client {
        if let Some(existing) = self
            .browsers
            .lock()
            .expect("browsers mutex poisoned")
            .get(&session_id)
            .cloned()
        {
            return existing;
        }
        let client = new_browser_client();
        let mut browsers = self.browsers.lock().expect("browsers mutex poisoned");
        browsers.entry(session_id).or_insert(client).clone()
    }

    /// Drops everything kept in memory for a session that is being deleted: its
    /// queued background jobs, queued messages, browser cookies, snapshots and CLI threads.
    pub fn forget_session(&self, session_id: u32) {
        if let Ok(mut pending) = self.permissions.lock() {
            pending.retain(|(session, _), _| *session != session_id);
        }
        if let Ok(mut queues) = self.bg_queues.lock() {
            queues.remove(&session_id);
        }
        if let Ok(mut queues) = self.queues.lock() {
            queues.remove(&session_id);
        }
        if let Ok(mut browsers) = self.browsers.lock() {
            browsers.remove(&session_id);
        }
        let prefix = format!("{session_id}:");
        let mut removed_paths = Vec::new();
        if let Ok(mut idx) = self.snapshot_files.lock() {
            idx.retain(|k, path| {
                if k.starts_with(&prefix) {
                    removed_paths.push(path.clone());
                    false
                } else {
                    true
                }
            });
        }
        if let Ok(mut guard) = self.data.lock() {
            guard.file_snapshots.retain(|k, _| !k.starts_with(&prefix));
        }
        let snap_dir = data_dir_for(&self.settings()).join("snapshots");
        let file_prefix = format!("{session_id}-");
        std::thread::spawn(move || {
            for p in removed_paths {
                let _ = fs::remove_file(p);
            }
            if let Ok(entries) = fs::read_dir(&snap_dir) {
                for entry in entries.flatten() {
                    if entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| n.starts_with(&file_prefix))
                    {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        });
        crate::cli_agents::forget_session(session_id);
    }

    pub fn invalidate_mcp_cache(&self) {
        if let Ok(mut guard) = self.mcp_cache.lock() {
            guard.clear();
        }
    }

    /// Reserves one global scheduled-run slot. Returns false when the configured
    /// limit is already in use, so callers can defer the routine instead of
    /// silently exceeding it.
    pub fn try_acquire_scheduled(&self, max: usize) -> bool {
        let max = max.max(1);
        let mut current = self.scheduled_running.load(Ordering::Acquire);
        loop {
            if current >= max {
                return false;
            }
            match self.scheduled_running.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }

    pub fn release_scheduled(&self) {
        let _ = self
            .scheduled_running
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                Some(n.saturating_sub(1))
            });
    }

    /// Takes ownership of a slot reserved with `try_acquire_scheduled`. The slot is
    /// released when the guard drops, including when a turn task panics.
    pub fn adopt_scheduled_slot(self: &Arc<Self>) -> ScheduledSlot {
        ScheduledSlot(self.clone())
    }

    #[allow(dead_code)]
    pub fn scheduled_running(&self) -> usize {
        self.scheduled_running.load(Ordering::Acquire)
    }

    pub fn log(&self, level: crate::protocol::LogLevel, target: &str, message: &str) {
        if crate::os::level_rank(level) > self.log_level_rank.load(Ordering::Relaxed) {
            return;
        }
        crate::os::log_event(&self.settings(), level, target, message);
    }

    pub fn attach_handle(&self, handle: AppHandle) {
        let _ = self.emitter.set(handle);
    }

    pub fn emit(&self, event: BackendEvent) {
        // Asking the window whether it is in front waits on the thread that
        // draws it. Only the few events that can notify ask, so a streaming
        // reply's tokens never wait on a busy window and arrive in bursts.
        let may_notify = matches!(
            event,
            BackendEvent::PermissionRequested { .. }
                | BackendEvent::RunFault { .. }
                | BackendEvent::ScheduleStatus { .. }
        );
        let mut window_unfocused = false;
        if let Some(handle) = self.emitter.get() {
            let _ = handle.emit(BACKEND_EVENT_CHANNEL, &event);
            window_unfocused = may_notify
                && handle
                    .get_webview_window("main")
                    .map(|w| !w.is_visible().unwrap_or(true) || !w.is_focused().unwrap_or(true))
                    .unwrap_or(false);
        }
        if window_unfocused {
            let s = self.settings();
            if s.notifications_enabled {
                match &event {
                    BackendEvent::PermissionRequested { question, .. } if s.notify_permissions => {
                        crate::os::send_desktop_notification(
                            "Nil Agent · Permission needed".into(),
                            question.clone(),
                        );
                    }
                    BackendEvent::RunFault { message, .. } if s.notify_faults => {
                        crate::os::send_desktop_notification(
                            "Nil Agent · Action needed".into(),
                            message.clone(),
                        );
                    }
                    BackendEvent::ScheduleStatus {
                        last_run,
                        last_error,
                        ..
                    } if s.notify_schedules => {
                        let body = last_error
                            .clone()
                            .unwrap_or_else(|| format!("Schedule finished ({last_run})"));
                        crate::os::send_desktop_notification("Nil Agent · Schedule".into(), body);
                    }
                    _ => {}
                }
            }
        }
    }

    /// A new id. The backend's ids are even and the interface's odd, so that
    /// the two, counting at the same time, never hand out the same one.
    pub fn next_id(&self) -> u32 {
        let mut guard = self.data.lock().expect("state mutex poisoned");
        guard.next_id = next_even(guard.next_id);
        guard.next_id
    }

    /// Bulk forget is acknowledged only after the atomic state write succeeds.
    /// Serialize with the normal writer, but don't block chat updates on disk I/O
    /// or consume their dirty flags. Merge only the IDs in this snapshot.
    pub(crate) fn forget_memories(&self, scope: MemorySelection) -> Result<Vec<u32>, String> {
        let _turn = SAVING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut snapshot = self.data.lock().expect("state mutex poisoned").clone();
        let mut removed = HashSet::new();
        snapshot.bootstrap.facts.retain(|fact| {
            let selected = match &scope {
                MemorySelection::All => true,
                MemorySelection::Global => fact.bot.is_none(),
                MemorySelection::Ids(ids) => ids.contains(&fact.id),
            };
            if selected {
                removed.insert(fact.id);
            }
            !selected
        });
        if removed.is_empty() {
            return Ok(Vec::new());
        }

        let (protected, ready) = crate::os::encrypt_settings_secrets(&snapshot.bootstrap.settings);
        if !ready {
            return Err("Could not protect settings while saving memory.".into());
        }
        save_persisted_state(&snapshot, &protected, false)
            .map_err(|_| "Could not save memory.".to_string())?;
        self.data
            .lock()
            .expect("state mutex poisoned")
            .bootstrap
            .facts
            .retain(|fact| !removed.contains(&fact.id));
        Ok(removed.into_iter().collect())
    }

    /// Schedules a coalesced background write of `state.json` (non-blocking).
    pub fn save(&self) {
        self.schedule_save(false);
    }

    /// Schedules a coalesced background write of both `settings.json` (with DPAPI
    /// re-encryption) and `state.json`, and updates cached atomic settings fields.
    pub fn save_settings(&self) {
        let rank = {
            let guard = self.data.lock().expect("state mutex poisoned");
            crate::os::level_rank(guard.bootstrap.settings.diagnostics.log_level)
        };
        self.log_level_rank.store(rank, Ordering::Relaxed);
        self.schedule_save(true);
    }

    fn schedule_save(&self, settings_changed: bool) {
        self.ensure_save_worker();
        let (lock, cv) = &self.save_signal;
        let mut flags = lock.lock().unwrap_or_else(|p| p.into_inner());
        flags.state_dirty = true;
        if settings_changed {
            flags.settings_dirty = true;
        }
        if flags.first_dirty_at.is_none() {
            flags.first_dirty_at = Some(Instant::now());
        }
        cv.notify_one();
    }

    fn ensure_save_worker(&self) {
        if self.save_worker_started.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(weak) = self.weak_self.get().cloned() else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("nil-saver".into())
            .spawn(move || {
                const DEBOUNCE: Duration = Duration::from_millis(120);
                const MAX_DELAY: Duration = Duration::from_millis(450);
                loop {
                    let Some(state) = weak.upgrade() else {
                        return;
                    };
                    {
                        let (lock, cv) = &state.save_signal;
                        let mut flags = lock.lock().unwrap_or_else(|p| p.into_inner());
                        while !flags.state_dirty && !flags.settings_dirty && !flags.flush_requested
                        {
                            let (next, _) = cv
                                .wait_timeout(flags, Duration::from_secs(5))
                                .unwrap_or_else(|p| p.into_inner());
                            flags = next;
                            // Re-check liveness if idle
                            if !flags.state_dirty
                                && !flags.settings_dirty
                                && !flags.flush_requested
                                && weak.strong_count() <= 1
                            {
                                return;
                            }
                        }
                        // Coalesce bursts unless a flush was requested
                        while !flags.flush_requested {
                            let elapsed = flags
                                .first_dirty_at
                                .map(|t| t.elapsed())
                                .unwrap_or(MAX_DELAY);
                            if elapsed >= MAX_DELAY {
                                break;
                            }
                            let wait = DEBOUNCE.min(MAX_DELAY.saturating_sub(elapsed));
                            let (next, res) = cv
                                .wait_timeout(flags, wait)
                                .unwrap_or_else(|p| p.into_inner());
                            flags = next;
                            if res.timed_out() {
                                break;
                            }
                        }
                    }
                    state.write_if_dirty();
                }
            });
    }

    /// Synchronously flushes any pending state/settings changes to disk.
    /// Called on application exit, including after a prior failed write.
    pub fn flush_sync(&self) {
        {
            let (lock, cv) = &self.save_signal;
            let mut flags = lock.lock().unwrap_or_else(|p| p.into_inner());
            flags.flush_requested = true;
            cv.notify_one();
        }
        self.write_if_dirty();
    }

    fn write_if_dirty(&self) {
        let _turn = SAVING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (need_state, need_settings) = {
            let (lock, _) = &self.save_signal;
            let mut flags = lock.lock().unwrap_or_else(|p| p.into_inner());
            let s = flags.state_dirty || flags.retry_pending;
            flags.retry_pending = false;
            let cfg = flags.settings_dirty;
            flags.state_dirty = false;
            flags.settings_dirty = false;
            flags.flush_requested = false;
            flags.first_dirty_at = None;
            (s, cfg)
        };
        if !need_state && !need_settings {
            return;
        }
        let snapshot = {
            let guard = self.data.lock().expect("state mutex poisoned");
            guard.clone()
        };
        let mut cached_enc = self
            .cached_encrypted_settings
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let write_settings = need_settings || cached_enc.is_none();
        let mut complete = true;
        if write_settings {
            let (protected, ready) =
                crate::os::encrypt_settings_secrets(&snapshot.bootstrap.settings);
            *cached_enc = Some(protected);
            complete = ready;
        }
        let encrypted_settings = cached_enc
            .as_ref()
            .expect("cached encrypted settings initialized");
        // Still save conversations when OS protection is unavailable. Keep
        // the last good settings file and retry with the live keys later.
        let saved = save_persisted_state(&snapshot, encrypted_settings, write_settings && complete);
        if !complete || saved.is_err() {
            *cached_enc = None;
            let (lock, _) = &self.save_signal;
            lock.lock().unwrap_or_else(|p| p.into_inner()).retry_pending = true;
            let reason = if saved.is_err() {
                "Could not finish writing local data; will retry on the next save"
            } else {
                "Could not protect credentials; keeping previous settings until the next save"
            };
            crate::os::log_event(
                &snapshot.bootstrap.settings,
                crate::protocol::LogLevel::Error,
                "storage",
                reason,
            );
        }
    }

    pub fn settings(&self) -> AppSettings {
        self.data
            .lock()
            .expect("state mutex poisoned")
            .bootstrap
            .settings
            .clone()
    }

    /// Registers a new active run for `session_id`, cancelling any previous in-flight run.
    pub fn start_run(
        &self,
        session_id: u32,
        active_bg: Option<BackgroundJob>,
    ) -> (u64, watch::Receiver<bool>, Option<BackgroundJob>) {
        let mut runs = self.runs.lock().expect("runs mutex poisoned");
        let mut generation = 1u64;
        let mut displaced_bg = None;
        if let Some(prev) = runs.remove(&session_id) {
            generation = prev.generation.saturating_add(1);
            let _ = prev.cancel.send(true);
            displaced_bg = prev.active_bg;
        }
        let (tx, rx) = watch::channel(false);
        runs.insert(
            session_id,
            ActiveRun {
                generation,
                cancel: tx,
                active_bg,
            },
        );
        (generation, rx, displaced_bg)
    }

    pub fn finish_run(&self, session_id: u32, generation: u64) {
        let mut runs = self.runs.lock().expect("runs mutex poisoned");
        if runs
            .get(&session_id)
            .is_some_and(|r| r.generation == generation)
        {
            runs.remove(&session_id);
        }
    }

    pub fn is_session_running(&self, session_id: u32) -> bool {
        self.runs
            .lock()
            .expect("runs mutex poisoned")
            .contains_key(&session_id)
    }

    pub fn active_run_sessions(&self) -> Vec<u32> {
        self.runs
            .lock()
            .expect("runs mutex poisoned")
            .keys()
            .copied()
            .collect()
    }

    pub fn cancel_run(&self, session_id: u32) -> Option<BackgroundJob> {
        let mut runs = self.runs.lock().expect("runs mutex poisoned");
        if let Some(active) = runs.remove(&session_id) {
            let _ = active.cancel.send(true);
            active.active_bg
        } else {
            None
        }
    }

    // ---------- Bot Background Queue (Schedules & Handoffs) ----------

    pub fn enqueue_background(&self, session_id: u32, job: BackgroundJob, front: bool) {
        let snapshot = {
            let mut queues = self.bg_queues.lock().expect("bg_queues mutex poisoned");
            let list = queues.entry(session_id).or_default();
            if front {
                list.insert(0, job);
            } else {
                list.push(job);
            }
            list.iter().map(BackgroundJob::to_dto).collect::<Vec<_>>()
        };
        self.emit(BackendEvent::BackgroundQueueUpdated {
            session_id,
            tasks: snapshot,
        });
    }

    #[allow(dead_code)]
    pub fn pop_next_background(&self, session_id: u32) -> Option<BackgroundJob> {
        let (popped, snapshot) = {
            let mut queues = self.bg_queues.lock().expect("bg_queues mutex poisoned");
            let list = queues.get_mut(&session_id)?;
            if list.is_empty() {
                return None;
            }
            let job = list.remove(0);
            let snap = list.iter().map(BackgroundJob::to_dto).collect::<Vec<_>>();
            (job, snap)
        };
        self.emit(BackendEvent::BackgroundQueueUpdated {
            session_id,
            tasks: snapshot,
        });
        Some(popped)
    }

    pub fn dismiss_background(&self, session_id: u32, task_id: u32) {
        let snapshot = {
            let mut queues = self.bg_queues.lock().expect("bg_queues mutex poisoned");
            let list = queues.entry(session_id).or_default();
            list.retain(|j| j.id != task_id);
            list.iter().map(BackgroundJob::to_dto).collect::<Vec<_>>()
        };
        self.emit(BackendEvent::BackgroundQueueUpdated {
            session_id,
            tasks: snapshot,
        });
    }

    // ---------- Priority Queue (Steer ahead of Queue) ----------

    pub fn enqueue(&self, session_id: u32, item: QueuedItem) {
        let mut queues = self.queues.lock().expect("queues mutex poisoned");
        let list = queues.entry(session_id).or_default();
        insert_queued_priority(list, item);
    }

    pub fn reprioritize_queued(&self, session_id: u32, queue_id: u32, mode: BusySendMode) {
        let mut queues = self.queues.lock().expect("queues mutex poisoned");
        if let Some(list) = queues.get_mut(&session_id) {
            if let Some(pos) = list.iter().position(|q| q.queue_id == queue_id) {
                let mut item = list.remove(pos);
                item.mode = mode;
                insert_queued_priority(list, item);
            }
        }
    }

    pub fn cancel_queued(&self, session_id: u32, queue_id: u32) -> Option<QueuedItem> {
        let mut queues = self.queues.lock().expect("queues mutex poisoned");
        let list = queues.get_mut(&session_id)?;
        let pos = list.iter().position(|q| q.queue_id == queue_id)?;
        Some(list.remove(pos))
    }

    pub fn pop_next_steer(&self, session_id: u32) -> Option<QueuedItem> {
        let mut queues = self.queues.lock().expect("queues mutex poisoned");
        let list = queues.get_mut(&session_id)?;
        let pos = list.iter().position(|q| q.mode == BusySendMode::Steer)?;
        Some(list.remove(pos))
    }

    pub fn pop_next_queued(&self, session_id: u32) -> Option<QueuedItem> {
        let mut queues = self.queues.lock().expect("queues mutex poisoned");
        let list = queues.get_mut(&session_id)?;
        if list.is_empty() {
            return None;
        }
        if let Some(pos) = list.iter().position(|q| q.mode == BusySendMode::Steer) {
            Some(list.remove(pos))
        } else {
            Some(list.remove(0))
        }
    }

    // ---------- Permission Gates ----------

    pub fn register_permission(
        &self,
        session_id: u32,
        request_id: &str,
        cancel: &watch::Receiver<bool>,
    ) -> PermissionWait<'_> {
        let (reply, receiver) = oneshot::channel();
        let key = (session_id, request_id.to_owned());
        let pending = PendingPermission { cancel: cancel.clone(), reply };
        self.permissions
            .lock()
            .expect("permissions mutex poisoned")
            .insert(key.clone(), pending);
        PermissionWait { state: self, key, receiver }
    }

    pub fn resolve_permission(
        &self,
        session_id: u32,
        request_id: String,
        decision: PermissionDecision,
    ) -> bool {
        let request = self
            .permissions
            .lock()
            .expect("permissions mutex poisoned")
            .remove(&(session_id, request_id));
        let Some(request) = request else {
            return false;
        };
        if *request.cancel.borrow() || request.cancel.has_changed().is_err() {
            return false;
        }
        request.reply.send(decision).is_ok()
    }

    // ---------- Subagents ----------

    pub fn register_subagent(
        &self,
        subagent_id: String,
    ) -> (watch::Receiver<bool>, mpsc::UnboundedReceiver<String>) {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (msg_tx, msg_rx) = mpsc::unbounded_channel();
        self.subagents
            .lock()
            .expect("subagents mutex poisoned")
            .insert(
                subagent_id,
                SubagentHandle {
                    cancel: cancel_tx,
                    inbox: msg_tx,
                },
            );
        (cancel_rx, msg_rx)
    }

    pub fn send_to_subagent(&self, subagent_id: &str, text: String) -> bool {
        self.subagents
            .lock()
            .expect("subagents mutex poisoned")
            .get(subagent_id)
            .map(|h| h.inbox.send(text).is_ok())
            .unwrap_or(false)
    }

    pub fn stop_subagent_handle(&self, subagent_id: &str) {
        if let Some(handle) = self
            .subagents
            .lock()
            .expect("subagents mutex poisoned")
            .remove(subagent_id)
        {
            let _ = handle.cancel.send(true);
        }
    }

    pub fn remove_subagent_handle(&self, subagent_id: &str) {
        self.subagents
            .lock()
            .expect("subagents mutex poisoned")
            .remove(subagent_id);
    }

    // ---------- Session & Data Helpers ----------

    pub fn record_entry(&self, session_id: u32, entry: EntryDto) {
        {
            let mut guard = self.data.lock().expect("state mutex poisoned");
            if let Some(session) = guard
                .bootstrap
                .sessions
                .iter_mut()
                .find(|s| s.id == session_id)
            {
                session.entries.push(Arc::new(entry));
                session.updated_at = Some(Utc::now().timestamp());
                session.when = "Just now".into();
            }
        }
        self.save();
    }

    pub fn format_stamp(now: DateTime<Local>) -> String {
        format!("{} {}, {}", now.format("%b"), now.day(), now.format("%H:%M"))
    }

    pub fn format_relative_when(updated_at: i64, now: DateTime<Local>) -> String {
        let diff = now.timestamp().saturating_sub(updated_at);
        if diff < 60 {
            return "Just now".into();
        }
        if diff < 3600 {
            return format!("{}m ago", diff / 60);
        }
        let Some(dt) = Local.timestamp_opt(updated_at, 0).single() else {
            return format!("{}h ago", diff / 3600);
        };
        let today = now.date_naive();
        let date = dt.date_naive();
        let days = today.signed_duration_since(date).num_days();
        if days == 0 {
            format!("{}h ago", (diff / 3600).max(1))
        } else if days == 1 {
            "Yesterday".into()
        } else if days > 1 && days < 7 {
            format!("{days}d ago")
        } else if dt.year() == now.year() {
            format!("{} {}", dt.format("%b"), dt.day())
        } else {
            format!("{} {}, {}", dt.format("%b"), dt.day(), dt.year())
        }
    }

    pub fn record_work_log(&self, bot_id: Option<u32>, what: impl Into<String>) {
        let Some(bot) = bot_id else {
            return;
        };
        let now = Local::now();
        {
            let mut guard = self.data.lock().expect("state mutex poisoned");
            if !guard.bootstrap.settings.memory.auto_work_log {
                return;
            }
            guard.bootstrap.log.insert(
                0,
                WorkDto {
                    bot,
                    day: now.format("%b %d").to_string(),
                    at: now.format("%H:%M").to_string(),
                    what: what.into(),
                },
            );
            guard.bootstrap.log.truncate(200);
        }
        self.save();
    }

    /// Keeps something learned, unless it is already in memory. None if it is.
    pub fn add_fact(&self, bot: Option<u32>, text: String, source: String) -> Option<FactDto> {
        let id = self.next_id();
        let fact = FactDto {
            id,
            text,
            source,
            bot,
        };
        let candidate = fact_words(&fact.text);
        {
            let mut guard = self.data.lock().expect("state mutex poisoned");
            let max_facts = guard.bootstrap.settings.memory.max_facts.max(10) as usize;
            // A bot also reads global memory, unless that is switched off
            let reads_global = guard.bootstrap.settings.memory.global_memory_enabled;
            let known = guard.bootstrap.facts.iter().any(|f| {
                (f.bot == bot || (f.bot.is_none() && reads_global))
                    && same_fact(&fact_words(&f.text), &candidate)
            });
            if known {
                return None;
            }
            guard.bootstrap.facts.insert(0, fact.clone());
            guard.bootstrap.facts.truncate(max_facts);
        }
        self.save();
        Some(fact)
    }

    pub fn push_subagent_message(
        &self,
        session_id: u32,
        subagent_id: &str,
        from_user: bool,
        text: String,
    ) {
        {
            let mut guard = self.data.lock().expect("state mutex poisoned");
            if let Some(session) = guard
                .bootstrap
                .sessions
                .iter_mut()
                .find(|s| s.id == session_id)
            {
                if let Some(sa) = session.subagents.iter_mut().find(|a| a.id == subagent_id) {
                    sa.messages.push(SubagentMessageDto {
                        from_user,
                        text: text.clone(),
                    });
                }
            }
        }
        self.save();
        self.emit(BackendEvent::SubagentMessage {
            session_id,
            subagent_id: subagent_id.to_string(),
            from_user,
            text,
        });
    }

    pub fn add_subagent(&self, session_id: u32, subagent: SubagentDto) {
        let entry_id = self.next_id();
        {
            let mut guard = self.data.lock().expect("state mutex poisoned");
            if let Some(session) = guard
                .bootstrap
                .sessions
                .iter_mut()
                .find(|s| s.id == session_id)
            {
                session.entries.push(Arc::new(EntryDto {
                    id: entry_id,
                    body: EntryKindDto::Subagent {
                        subagent_id: subagent.id.clone(),
                        role: subagent.role.clone(),
                    },
                    at: None,
                    read: true,
                    from: session.bot,
                    reactions: Vec::new(),
                    reply_to: None,
                    edited: false,
                }));
                session.subagents.push(subagent.clone());
            }
        }
        self.save();
        self.emit(BackendEvent::SubagentSpawned {
            session_id,
            subagent_id: subagent.id,
            role: subagent.role,
            prompt: subagent.prompt,
            model: subagent.model,
        });
    }

    pub fn record_file_snapshot(
        &self,
        session_id: u32,
        entry_id: u32,
        file: &str,
        snapshot: FileSnapshot,
    ) {
        let dir = data_dir_for(&self.settings()).join("snapshots");
        let path = dir.join(format!("{session_id}-{entry_id}.json"));
        let entry_key = format!("{session_id}:{entry_id}");
        let file_key = format!("{session_id}:{file}");
        if let Ok(bytes) = serde_json::to_vec(&snapshot) {
            if create_private_dir(&dir)
                .and_then(|_| atomic_write(&path, &bytes))
                .is_ok()
            {
                let mut idx = self
                    .snapshot_files
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                idx.insert(entry_key, path.clone());
                idx.insert(file_key, path);
                return;
            }
        }
        // Fallback to in-state map if disk snapshot write failed
        {
            let mut guard = self.data.lock().expect("state mutex poisoned");
            guard.file_snapshots.insert(entry_key, snapshot);
        }
        self.save();
    }

    pub fn take_file_snapshot(
        &self,
        session_id: u32,
        entry_id: u32,
        file: &str,
    ) -> Option<FileSnapshot> {
        let entry_key = format!("{session_id}:{entry_id}");
        let file_key = format!("{session_id}:{file}");
        let disk_path = {
            let mut idx = self
                .snapshot_files
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let found = idx.remove(&entry_key).or_else(|| idx.remove(&file_key));
            if let Some(ref p) = found {
                // Clean up the companion key pointing to the same snapshot file
                idx.retain(|_, v| v != p);
            }
            found
        };
        let candidate_path = disk_path.unwrap_or_else(|| {
            data_dir_for(&self.settings())
                .join("snapshots")
                .join(format!("{session_id}-{entry_id}.json"))
        });
        if let Ok(bytes) = fs::read(&candidate_path) {
            let _ = fs::remove_file(&candidate_path);
            if let Ok(snap) = serde_json::from_slice::<FileSnapshot>(&bytes) {
                return Some(snap);
            }
        }
        let mut guard = self.data.lock().expect("state mutex poisoned");
        let taken = guard
            .file_snapshots
            .remove(&entry_key)
            .or_else(|| guard.file_snapshots.remove(&file_key));
        // Clean up duplicate legacy key if both were stored
        guard.file_snapshots.remove(&file_key);
        taken
    }
}

pub fn insert_queued_priority(queue: &mut Vec<QueuedItem>, item: QueuedItem) {
    if item.mode == BusySendMode::Steer {
        let pos = queue
            .iter()
            .position(|q| q.mode != BusySendMode::Steer)
            .unwrap_or(queue.len());
        queue.insert(pos, item);
    } else {
        queue.push(item);
    }
}

// ---------- Disk Persistence ----------

/// A reserved scheduled-run slot, released on drop.
pub struct ScheduledSlot(Arc<AppState>);

impl Drop for ScheduledSlot {
    fn drop(&mut self) {
        self.0.release_scheduled();
    }
}

fn new_browser_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 ",
            "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 NilAgent/",
            env!("CARGO_PKG_VERSION")
        ))
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::limited(8))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// MCP redirects may stay on the same origin, or upgrade http to https on the
/// same host (default ports). Anything else is refused.
pub(crate) fn mcp_redirect_allowed(from: &reqwest::Url, to: &reqwest::Url) -> bool {
    if from.host_str() != to.host_str() {
        return false;
    }
    if from.scheme() == to.scheme() {
        return from.port_or_known_default() == to.port_or_known_default();
    }
    from.scheme() == "http"
        && to.scheme() == "https"
        && from.port().is_none()
        && to.port().is_none()
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    } else if trimmed == "~" {
        if let Some(home) = home_dir() {
            return home;
        }
    }
    PathBuf::from(trimmed)
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

const DATA_DIR: &str = "~/.nil-agent";
/// The folder used before the app was renamed to Nil Agent.
const LEGACY_DATA_DIR: &str = "~/.null-agent";

pub fn data_dir_for(settings: &AppSettings) -> PathBuf {
    let raw = settings.diagnostics.data_dir.trim();
    if raw.is_empty() || raw == LEGACY_DATA_DIR {
        default_state_dir()
    } else {
        expand_tilde(raw)
    }
}

/// The default data folder. A folder left by the old name is moved to the new
/// one on first use; if that move fails, the old folder keeps being used so no
/// data is ever orphaned.
fn default_state_dir() -> PathBuf {
    let new = expand_tilde(DATA_DIR);
    let legacy = expand_tilde(LEGACY_DATA_DIR);
    if !new.exists() && legacy.is_dir() && fs::rename(&legacy, &new).is_err() {
        return legacy;
    }
    new
}

/// Points a saved setting at the renamed folder.
fn upgrade_legacy_data_dir(settings: &mut AppSettings) {
    let legacy = settings.diagnostics.data_dir.trim() == LEGACY_DATA_DIR;
    if legacy && default_state_dir() == expand_tilde(DATA_DIR) {
        settings.diagnostics.data_dir = DATA_DIR.into();
    }
}

fn load_persisted_state() -> Option<PersistedState> {
    let default_dir = default_state_dir();
    let boot_settings = fs::read_to_string(default_dir.join("settings.json"))
        .ok()
        .and_then(|raw| {
            let upgraded = crate::cli_agents::upgrade_saved_models_cow(&raw);
            serde_json::from_str::<AppSettings>(&upgraded).ok()
        })
        .map(|mut settings| {
            upgrade_legacy_data_dir(&mut settings);
            settings
        });
    let active_dir = boot_settings
        .as_ref()
        .map(data_dir_for)
        .unwrap_or_else(|| default_dir.clone());

    let state_path = active_dir.join("state.json");
    let mut persisted = if let Ok(raw) = fs::read_to_string(&state_path) {
        let upgraded = crate::cli_agents::upgrade_saved_models_cow(&raw);
        serde_json::from_str::<PersistedState>(&upgraded).ok()
    } else {
        None
    }?;

    // Reuse already-parsed `boot_settings` when `active_dir == default_dir`
    if active_dir != default_dir {
        let settings_path = active_dir.join("settings.json");
        if let Ok(raw) = fs::read_to_string(&settings_path) {
            let upgraded = crate::cli_agents::upgrade_saved_models_cow(&raw);
            if let Ok(mut settings) = serde_json::from_str::<AppSettings>(&upgraded) {
                upgrade_legacy_data_dir(&mut settings);
                persisted.bootstrap.settings = settings;
            }
        } else if let Some(settings) = boot_settings {
            persisted.bootstrap.settings = settings;
        }
    } else if let Some(settings) = boot_settings {
        persisted.bootstrap.settings = settings;
    }

    crate::os::decrypt_settings_secrets(&mut persisted.bootstrap.settings);
    persisted.bootstrap.settings.add_missing_providers();

    if persisted.bootstrap.skills.is_empty() {
        persisted.bootstrap.skills = default_skills();
    }
    Some(persisted)
}

/// Serialize snapshots and writes together so older saves cannot publish last.
static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Zero-copy serialization view of `BootstrapState` substituting encrypted settings
/// without cloning `PersistedState` a second time.
#[derive(Serialize)]
struct BootstrapForDisk<'a> {
    settings: &'a AppSettings,
    bots: &'a [BotDto],
    sessions: &'a [SessionDto],
    routines: &'a [crate::protocol::RoutineDto],
    facts: &'a [FactDto],
    log: &'a [WorkDto],
    skills: &'a [SkillDto],
    primary_bot: Option<u32>,
    next_id: u32,
}

#[derive(Serialize)]
struct StateForDisk<'a> {
    bootstrap: BootstrapForDisk<'a>,
    next_id: u32,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    file_snapshots: &'a HashMap<String, FileSnapshot>,
    last_scheduler_tick_unix: Option<i64>,
}

fn save_persisted_state(
    state: &PersistedState,
    encrypted_settings: &AppSettings,
    write_settings: bool,
) -> std::io::Result<()> {
    let dir = data_dir_for(&state.bootstrap.settings);
    create_private_dir(&dir)?;

    let mut pointer_result = Ok(());
    if write_settings {
        let settings_bytes = serde_json::to_vec_pretty(encrypted_settings)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let settings_file = dir.join("settings.json");
        atomic_write(&settings_file, &settings_bytes)?;

        // Keep default bootstrap settings pointer synced if user configured a custom data_dir
        let default_dir = default_state_dir();
        if dir != default_dir {
            pointer_result = create_private_dir(&default_dir)
                .and_then(|_| atomic_write(&default_dir.join("settings.json"), &settings_bytes));
        }
    }

    let state_for_disk = StateForDisk {
        bootstrap: BootstrapForDisk {
            settings: encrypted_settings,
            bots: &state.bootstrap.bots,
            sessions: &state.bootstrap.sessions,
            routines: &state.bootstrap.routines,
            facts: &state.bootstrap.facts,
            log: &state.bootstrap.log,
            skills: &state.bootstrap.skills,
            primary_bot: state.bootstrap.primary_bot,
            next_id: state.bootstrap.next_id,
        },
        next_id: state.next_id,
        file_snapshots: &state.file_snapshots,
        last_scheduler_tick_unix: state.last_scheduler_tick_unix,
    };
    // Compact JSON for `state.json`: ~40% smaller on disk and significantly faster to serialize/parse
    let state_bytes = serde_json::to_vec(&state_for_disk)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    atomic_write(&dir.join("state.json"), &state_bytes)?;
    pointer_result
}

fn fact_words(text: &str) -> Vec<String> {
    const FILLER: [&str; 13] = [
        "a", "an", "the", "user", "they", "their", "he", "she", "i", "is", "are", "to", "s",
    ];
    text.to_lowercase()
        .replace('\u{2019}', "'")
        .replace("n't", " not")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !FILLER.contains(w))
        .map(|w| match w.strip_suffix('s') {
            Some(one) if one.len() > 2 && !one.ends_with('s') => one.to_string(),
            _ => w.to_string(),
        })
        .filter(|w| w != "user")
        .collect()
}

/// Whether two memories say the same thing in nearly the same words: ignoring
/// case, punctuation, plurals and who it is about ("User prefers…" and
/// "Prefers…"), with at most one word more in one of them. Rewordings that go
/// further are left to the model, which is told what is already remembered.
fn same_fact(a: &[String], b: &[String]) -> bool {
    const NEGATIONS: [&str; 4] = ["not", "no", "never", "without"];
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short == long {
        return !short.is_empty();
    }
    if short.len() < 3 || long.len() != short.len() + 1 {
        return false;
    }
    let at = short
        .iter()
        .zip(long)
        .position(|(x, y)| x != y)
        .unwrap_or(short.len());
    let extra = &long[at];
    // A "not" or a number changes what is said
    short[at..] == long[at + 1..]
        && !NEGATIONS.contains(&extra.as_str())
        && !extra.chars().any(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    #[test]
    fn bulk_forget_is_explicit_and_only_reports_saved_ids() {
        assert!(serde_json::from_str::<MemorySelection>("null").is_err());
        assert!(serde_json::from_str::<MemorySelection>(r#"{"ids":null}"#).is_err());
        let parse = |json: &str| serde_json::from_str::<MemorySelection>(json).unwrap();
        let dir = std::env::temp_dir().join(format!("nil-bulk-memory-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let target = dir.join("data");
        let mut state = PersistedState::default();
        state.bootstrap.settings.diagnostics.data_dir = target.to_string_lossy().into_owned();
        state.bootstrap.facts = [(1, None), (2, Some(42)), (3, Some(42))]
            .into_iter()
            .map(|(id, bot)| FactDto {
                id,
                bot,
                text: format!("Example {id}"),
                source: "test".into(),
            })
            .collect();
        let app = AppState::from_persisted(state);
        let live = || {
            app.data.lock().unwrap().bootstrap.facts.iter().map(|f| f.id).collect::<Vec<_>>()
        };
        let saved = || {
            let bytes = fs::read(target.join("state.json")).unwrap();
            let disk: PersistedState = serde_json::from_slice(&bytes).unwrap();
            disk.bootstrap.facts.iter().map(|f| f.id).collect::<Vec<_>>()
        };

        // An ordinary file in place of the directory also forces failure as root.
        fs::write(&target, b"not a directory").unwrap();
        assert!(app.forget_memories(parse(r#"{"ids":[2]}"#)).is_err());
        assert_eq!(live(), [1, 2, 3]);
        assert_eq!(fs::read(&target).unwrap(), b"not a directory");
        fs::remove_file(&target).unwrap();

        assert!(app.forget_memories(parse(r#"{"ids":[]}"#)).unwrap().is_empty());
        assert_eq!(app.forget_memories(parse(r#"{"ids":[2,2,99]}"#)).unwrap(), [2]);
        assert_eq!(live(), [1, 3]);
        assert_eq!(saved(), live());
        assert_eq!(app.forget_memories(parse(r#""global""#)).unwrap(), [1]);
        assert_eq!(live(), [3]);
        assert_eq!(saved(), live());
        assert_eq!(app.forget_memories(parse(r#""all""#)).unwrap(), [3]);
        assert!(live().is_empty());
        assert_eq!(saved(), live());
        assert!(!target.join("settings.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn state_only_save_keeps_the_previous_settings_and_current_history() {
        let dir = std::env::temp_dir().join(format!("nil-stateonly-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let config = dir.join("settings.json");
        atomic_write(&config, b"previous settings").unwrap();
        let mut state = PersistedState::default();
        state.bootstrap.settings.diagnostics.data_dir = dir.to_string_lossy().into_owned();
        state.bootstrap.sessions[0].title = "Current chat".into();
        let redacted = state.bootstrap.settings.clone();
        state.bootstrap.settings.providers[0].api_key = "sample credential".into();
        save_persisted_state(&state, &redacted, false).unwrap();
        assert_eq!(fs::read(config).unwrap(), b"previous settings");
        let raw = fs::read_to_string(dir.join("state.json")).unwrap();
        assert!(!raw.contains("sample credential"));
        let saved: PersistedState = serde_json::from_str(&raw).unwrap();
        assert_eq!(saved.bootstrap.sessions[0].title, "Current chat");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn snapshot_shares_unchanged_history_and_isolates_later_edits() {
        let mut live = PersistedState::default();
        let entry = EntryDto {
            id: 9,
            body: EntryKindDto::Said { text: "original".into(), files: vec!["a.png".into()] },
            at: None,
            read: false,
            from: None,
            reactions: vec![],
            reply_to: Some(2),
            edited: false,
        };
        let plain = serde_json::to_vec(&entry).unwrap();
        live.bootstrap.sessions[0].entries.push(Arc::new(entry));
        let saved = live.clone();
        let old = &saved.bootstrap.sessions[0].entries[0];
        let changed = &mut live.bootstrap.sessions[0].entries[0];
        assert!(Arc::ptr_eq(old, changed));
        let edit = Arc::make_mut(changed);
        edit.edited = true;
        edit.read = true;
        if let EntryKindDto::Said { text, .. } = &mut edit.body {
            *text = "edited".into();
        }
        assert!(!Arc::ptr_eq(old, changed));
        assert_eq!(serde_json::to_vec(old).unwrap(), plain);
        assert_ne!(serde_json::to_vec(changed).unwrap(), plain);
        let recovered: PersistedState =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(serde_json::to_vec(&recovered.bootstrap.sessions[0].entries[0]).unwrap(), plain);
    }

    #[test]
    fn the_same_memory_in_other_words_is_recognised() {
        let same_fact = |a: &str, b: &str| super::same_fact(&fact_words(a), &fact_words(b));

        let kept = "User prefers maximally succinct responses.";
        for again in [
            "Prefers maximally succinct responses.",
            "The user prefers maximally succinct responses",
            "user prefers succinct responses",
        ] {
            assert!(same_fact(kept, again), "{again}");
        }
        for (a, b) in [
            (kept, "User prefers detailed responses."),
            ("Likes dark mode", "Does not like dark mode"),
            ("User likes using emojis", "User doesn't like using emojis"),
            ("Prefers Rust over Python", "Prefers Python over Rust"),
            ("Deploy target is fly.io", "Deploy target is Vercel"),
            ("Project database is Postgres", "Project database is Postgres 16"),
            ("Uses tabs", "Uses spaces"),
        ] {
            assert!(!same_fact(a, b), "{a} / {b}");
        }
    }

    use super::*;

    #[test]
    fn steer_items_sort_ahead_of_regular_queue_items() {
        let mut q = Vec::new();
        insert_queued_priority(
            &mut q,
            QueuedItem {
                queue_id: 1,
                text: "first".into(),
                files: vec![],
                reply_to: None,
                mode: BusySendMode::Queue,
            },
        );
        insert_queued_priority(
            &mut q,
            QueuedItem {
                queue_id: 2,
                text: "second".into(),
                files: vec![],
                reply_to: None,
                mode: BusySendMode::Queue,
            },
        );
        insert_queued_priority(
            &mut q,
            QueuedItem {
                queue_id: 3,
                text: "urgent".into(),
                files: vec![],
                reply_to: None,
                mode: BusySendMode::Steer,
            },
        );
        assert_eq!(q[0].queue_id, 3);
        assert_eq!(q[1].queue_id, 1);
        assert_eq!(q[2].queue_id, 2);
    }

    #[test]
    fn background_queue_requeues_displaced_jobs_at_front_and_supports_dismiss() {
        let state = AppState::load();
        let make_job = |id: u32, label: &str| BackgroundJob {
            id,
            label: label.into(),
            kind: BackgroundJobKind::Handoff {
                from_bot: 1,
                target_bot: 2,
                message: label.into(),
            },
        };
        state.enqueue_background(99, make_job(10, "queued handoff"), false);
        state.enqueue_background(99, make_job(11, "displaced schedule"), true);
        state.enqueue_background(99, make_job(12, "dismissed job"), false);
        state.dismiss_background(99, 12);

        let first = state.pop_next_background(99).expect("first job");
        assert_eq!(first.id, 11);
        let second = state.pop_next_background(99).expect("second job");
        assert_eq!(second.id, 10);
        assert!(state.pop_next_background(99).is_none());
    }

    #[test]
    fn scheduled_slots_are_a_global_bound() {
        let state = AppState::load();
        assert!(state.try_acquire_scheduled(2));
        assert!(state.try_acquire_scheduled(2));
        assert!(!state.try_acquire_scheduled(2));
        assert_eq!(state.scheduled_running(), 2);
        state.release_scheduled();
        assert!(state.try_acquire_scheduled(2));
        state.release_scheduled();
        state.release_scheduled();
        assert_eq!(state.scheduled_running(), 0);

        assert!(state.try_acquire_scheduled(1));
        let slot = state.adopt_scheduled_slot();
        assert!(!state.try_acquire_scheduled(1));
        drop(slot);
        assert_eq!(state.scheduled_running(), 0);
    }

    #[test]
    fn permission_answers_belong_to_one_live_chat_and_one_request() {
        let state = AppState::from_persisted(PersistedState::default());
        let (stop, cancel) = watch::channel(false);
        let mut waiting = state.register_permission(11, "one", &cancel);
        let answer = |session, id: &str| {
            state.resolve_permission(session, id.to_owned(), PermissionDecision::Allowed)
        };
        assert!(!answer(12, "one"));
        assert!(answer(11, "one"));
        assert_eq!(waiting.receiver.try_recv().unwrap(), PermissionDecision::Allowed);
        assert!(!answer(11, "one"));

        drop(state.register_permission(11, "two", &cancel));
        assert!(state.permissions.lock().unwrap().is_empty());
        assert!(!answer(11, "two"));

        let _waiting = state.register_permission(11, "three", &cancel);
        stop.send(true).unwrap();
        assert!(!answer(11, "three"));
        assert!(state.permissions.lock().unwrap().is_empty());
    }

    #[test]
    fn restricted_mcp_client_is_shared_across_requests() {
        let state = AppState::from_persisted(PersistedState::default());
        assert!(std::ptr::eq(state.mcp_http().unwrap(), state.mcp_http().unwrap()));
    }

    #[test]
    fn mcp_redirects_stay_on_the_same_origin() {
        let u = |s: &str| reqwest::Url::parse(s).unwrap();
        assert!(mcp_redirect_allowed(
            &u("http://localhost:8000/mcp"),
            &u("http://localhost:8000/mcp/")
        ));
        assert!(mcp_redirect_allowed(
            &u("http://example.com/mcp"),
            &u("https://example.com/mcp")
        ));
        assert!(!mcp_redirect_allowed(
            &u("https://example.com/mcp"),
            &u("https://evil.com/mcp")
        ));
        assert!(!mcp_redirect_allowed(
            &u("http://localhost:8000/mcp"),
            &u("http://localhost:9000/mcp")
        ));
        assert!(!mcp_redirect_allowed(
            &u("https://example.com/mcp"),
            &u("http://example.com/mcp")
        ));
    }
}

/// The first even id after `after`.
fn next_even(after: u32) -> u32 {
    let next = after.saturating_add(1);
    if next % 2 == 0 {
        next
    } else {
        next.saturating_add(1)
    }
}

#[cfg(test)]
mod id_tests {
    use super::next_even;

    #[test]
    fn backend_ids_are_always_even_and_always_new() {
        assert_eq!(next_even(2000), 2002);
        assert_eq!(next_even(2001), 2002);
        assert_eq!(next_even(2002), 2004);
    }
}
