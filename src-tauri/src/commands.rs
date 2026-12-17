//! Complete Tauri IPC command layer matching every command in `ui/src/backend.rs`.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{Local, Utc};
use tauri::State;
use tokio::process::Command;

use crate::{
    agent, mcp,
    protocol::{
        AppSettings, BackendEvent, BootstrapState, BotDto, BusySendMode, ConnectionCheck,
        EntryDto, EntryKindDto, FactDto, LocalServerConfig, LogLevel, McpServerConfig,
        MessagingConfig, ProviderConfig, ReactionDto, RoutineDto, SessionDto,
    },
    providers, scheduler,
    state::{data_dir_for, expand_tilde, AppState, PermissionDecision, QueuedItem},
    tools,
};

type Shared = Arc<AppState>;

// ---------- Bootstrap, Settings & Diagnostics ----------

#[tauri::command(rename_all = "snake_case")]
pub async fn bootstrap(state: State<'_, Shared>) -> Result<tauri::ipc::Response, String> {
    let state = state.inner().clone();
    let bytes = tokio::task::spawn_blocking(move || {
        let active_sessions = state.active_run_sessions();
        let now = Local::now();
        let mut payload = {
            let guard = state.data.lock().expect("state mutex poisoned");
            BootstrapState {
                next_id: guard.next_id,
                active_sessions,
                ..guard.bootstrap.clone()
            }
        };
        for session in &mut payload.sessions {
            if let Some(ts) = session.updated_at {
                session.when = crate::state::AppState::format_relative_when(ts, now);
            } else if matches!(session.when.as_str(), "Just now" | "Today" | "Now") {
                session.when.clear();
            }
        }
        serde_json::to_vec(&payload).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command(rename_all = "snake_case")]
pub fn load_settings(state: State<'_, Shared>) -> AppSettings {
    state.settings()
}

#[tauri::command(rename_all = "snake_case")]
pub fn save_settings(state: State<'_, Shared>, settings: AppSettings) -> Result<(), String> {
    let autostart = settings.launch_at_login;
    let autostart_changed = {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let changed = guard.bootstrap.settings.launch_at_login != autostart;
        guard.bootstrap.settings = settings;
        changed
    };
    state.invalidate_mcp_cache();
    state.save_settings();
    state.log(LogLevel::Info, "settings", "Queued settings for saving");
    if autostart_changed {
        crate::os::sync_autostart(autostart);
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn test_provider(
    state: State<'_, Shared>,
    provider: ProviderConfig,
) -> Result<ConnectionCheck, String> {
    Ok(providers::test_provider(state.http(), &provider).await)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn discover_local_models(
    state: State<'_, Shared>,
    config: LocalServerConfig,
) -> Result<ConnectionCheck, String> {
    Ok(providers::discover_local_models(state.http(), &config).await)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn test_mcp_server(
    state: State<'_, Shared>,
    server: McpServerConfig,
) -> Result<ConnectionCheck, String> {
    state.invalidate_mcp_cache();
    Ok(mcp::test_mcp_server(&state, &server).await)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn test_messaging(
    state: State<'_, Shared>,
    config: MessagingConfig,
) -> Result<ConnectionCheck, String> {
    let started = std::time::Instant::now();
    match tools::deliver_message_update(
        state.http(),
        &config,
        "Nil Agent",
        "Test message from Nil Agent Settings.",
    )
    .await
    {
        Ok(channel) => Ok(ConnectionCheck {
            ok: true,
            message: format!("Sent test via {channel}"),
            models: Vec::new(),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            named_models: Vec::new(),
            windows: Default::default(),
        }),
        Err(err) => Ok(ConnectionCheck {
            ok: false,
            message: err.to_string(),
            models: Vec::new(),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            named_models: Vec::new(),
            windows: Default::default(),
        }),
    }
}

/// Keeps a pasted or dropped file in the data folder and says where, so it can
/// be attached like any other file. `data` is base64.
#[tauri::command(rename_all = "snake_case")]
pub async fn save_attachment(
    state: State<'_, Shared>,
    name: String,
    data: String,
) -> Result<String, String> {
    let dir = data_dir_for(&state.settings());
    tokio::task::spawn_blocking(move || {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .map_err(|e| format!("The file could not be read: {e}"))?;
        if bytes.len() > crate::attachments::SAVE_LIMIT {
            return Err("The file is too large to attach.".into());
        }
        crate::attachments::save(&dir, &name, &bytes)
            .map(|path| path.display().to_string())
            .map_err(|e| format!("The file could not be kept: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// An image on disk as a `data:` address, for showing attachments and the
/// images the agent shows in its replies.
#[tauri::command(rename_all = "snake_case")]
pub async fn read_image(path: String) -> Result<String, String> {
    let path = expand_tilde(path.trim());
    tokio::task::spawn_blocking(move || crate::attachments::image_address(&path))
        .await
        .map_err(|e| e.to_string())?
}

/// The newest release of Nil Agent, if it is newer than this one.
#[tauri::command(rename_all = "snake_case")]
pub async fn check_update(
    state: State<'_, Shared>,
) -> Result<Option<crate::updates::Update>, String> {
    crate::updates::check(state.http())
        .await
        .map_err(|e| e.to_string())
}

/// Opens a release's page in the browser. Only this project's releases.
#[tauri::command(rename_all = "snake_case")]
pub async fn open_release(url: String) -> Result<(), String> {
    if !url.starts_with(crate::updates::RELEASES) {
        return Err("Not a Nil Agent release".into());
    }
    crate::os::open_url_in_browser(&url)
        .await
        .map_err(|e| e.to_string())
}

/// Opens a link from a message in the browser. Only web addresses.
#[tauri::command(rename_all = "snake_case")]
pub async fn open_link(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Not a web address".into());
    }
    crate::os::open_url_in_browser(&url)
        .await
        .map_err(|e| e.to_string())
}

/// Makes the whole interface larger or smaller, as a browser's zoom does.
#[tauri::command(rename_all = "snake_case")]
pub fn set_zoom(window: tauri::WebviewWindow, scale: f64) -> Result<(), String> {
    if !scale.is_finite() || !(0.25..=5.0).contains(&scale) {
        return Err(format!("Zoom {scale} is out of range"));
    }
    window.set_zoom(scale).map_err(|e| e.to_string())
}

/// Writes down speech recorded in the composer: a base64 WAV recording.
#[tauri::command(rename_all = "snake_case")]
pub async fn transcribe(state: State<'_, Shared>, audio: String) -> Result<String, String> {
    let wav = tokio::task::spawn_blocking(move || {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(audio.trim())
            .map_err(|e| format!("The recording could not be read: {e}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    let settings = state.settings();
    crate::voice::transcribe(state.http(), &settings, wav)
        .await
        .map_err(|e| {
            state.log(LogLevel::Warn, "voice", "Transcription failed");
            e.to_string()
        })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn pick_folder() -> Result<Option<String>, String> {
    native_pick_folder().await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn pick_files() -> Result<Vec<String>, String> {
    native_pick_files().await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn open_data_dir(
    state: State<'_, Shared>,
    path: Option<String>,
) -> Result<(), String> {
    let dir = match path {
        Some(p) if !p.trim().is_empty() => expand_tilde(&p),
        _ => data_dir_for(&state.settings()),
    };
    let _ = crate::os::create_private_dir(&dir);
    open_in_os(&dir).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn open_file(workspace: String, file: String) -> Result<(), String> {
    let f = expand_tilde(&file);
    let target = if f.is_absolute() {
        f
    } else {
        expand_tilde(&workspace).join(f)
    };
    if !target.exists() {
        return Err(format!("File not found: {}", target.display()));
    }
    // A link the agent wrote must not start a program: its folder opens instead
    match target.parent() {
        Some(folder) if target.is_file() && runs_when_opened(&target) => {
            open_in_os(&folder.to_path_buf()).await
        }
        _ => open_in_os(&target).await,
    }
}

/// Whether opening a file would run it rather than show it.
fn runs_when_opened(path: &Path) -> bool {
    const KINDS: [&str; 24] = [
        "appref-ms", "bat", "cmd", "com", "cpl", "exe", "hta", "jar", "js", "jse", "lnk", "msc",
        "msi", "pif", "ps1", "py", "pyw", "reg", "scr", "url", "vbe", "vbs", "wsf", "wsh",
    ];
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    // Windows ignores dots and spaces left at the end of a name
    name.trim_end_matches(['.', ' '])
        .rsplit_once('.')
        .is_some_and(|(_, kind)| KINDS.contains(&kind))
}

// ---------- Chats ----------

#[tauri::command(rename_all = "snake_case")]
pub fn create_chat(
    state: State<'_, Shared>,
    id: u32,
    workspace: String,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if !guard.bootstrap.sessions.iter().any(|s| s.id == id) {
            guard.bootstrap.sessions.insert(
                0,
                SessionDto {
                    id,
                    bot: None,
                    group_name: None,
                    group_members: Vec::new(),
                    title: "New chat".into(),
                    workspace,
                    when: "Just now".into(),
                    updated_at: Some(Utc::now().timestamp()),
                    files: Vec::new(),
                    entries: Vec::new(),
                    plan: Vec::new(),
                    subagents: Vec::new(),
                    fault: None,
                    usage: None,
                    pinned: false,
                    category: None,
                },
            );
            guard.next_id = guard.next_id.max(id.saturating_add(1));
        }
    }
    state.save();
    Ok(())
}

/// Starts a chat with a copy of another, up to and including one message, so
/// the conversation can go another way from there.
#[tauri::command(rename_all = "snake_case")]
pub fn branch_chat(
    state: State<'_, Shared>,
    session_id: u32,
    entry_id: u32,
    id: u32,
    title: String,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if guard.bootstrap.sessions.iter().any(|s| s.id == id) {
            return Ok(());
        }
        let from = guard
            .bootstrap
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .ok_or_else(|| format!("Chat {session_id} not found"))?;
        let upto = from
            .entries
            .iter()
            .position(|e| e.id == entry_id)
            .ok_or_else(|| format!("Message {entry_id} not found"))?;
        let branch = SessionDto {
            id,
            title,
            when: "Just now".into(),
            updated_at: Some(Utc::now().timestamp()),
            entries: from.entries[..=upto].to_vec(),
            plan: Vec::new(),
            subagents: Vec::new(),
            fault: None,
            usage: None,
            pinned: false,
            bot: from.bot,
            group_name: from.group_name.clone(),
            group_members: from.group_members.clone(),
            workspace: from.workspace.clone(),
            files: from.files.clone(),
            category: from.category.clone(),
        };
        guard.bootstrap.sessions.insert(0, branch);
        guard.next_id = guard.next_id.max(id.saturating_add(1));
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn rename_chat(state: State<'_, Shared>, id: u32, title: String) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard.bootstrap.sessions.iter_mut().find(|s| s.id == id) {
            s.title = title;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_chat_workspace(
    state: State<'_, Shared>,
    id: u32,
    workspace: String,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard.bootstrap.sessions.iter_mut().find(|s| s.id == id) {
            s.workspace = workspace;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn pin_chat(state: State<'_, Shared>, id: u32, pinned: bool) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard.bootstrap.sessions.iter_mut().find(|s| s.id == id) {
            s.pinned = pinned;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_chat_category(
    state: State<'_, Shared>,
    id: u32,
    category: Option<String>,
) -> Result<(), String> {
    let cleaned = category
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard.bootstrap.sessions.iter_mut().find(|s| s.id == id) {
            s.category = cleaned;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn delete_chat(state: State<'_, Shared>, id: u32) -> Result<(), String> {
    state.cancel_run(id);
    state.forget_session(id);
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        guard
            .bootstrap
            .sessions
            .retain(|s| !(s.id == id && s.bot.is_none() && s.group_name.is_none()));
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn clear_chats(state: State<'_, Shared>) -> Result<(), String> {
    let chat_ids: Vec<u32> = {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let ids: Vec<u32> = guard
            .bootstrap
            .sessions
            .iter()
            .filter(|s| s.bot.is_none() && s.group_name.is_none())
            .map(|s| s.id)
            .collect();
        guard
            .bootstrap
            .sessions
            .retain(|s| s.bot.is_some() || s.group_name.is_some());
        ids
    };
    for id in chat_ids {
        state.cancel_run(id);
        state.forget_session(id);
    }
    state.save();
    Ok(())
}

// ---------- Messaging, Queue/Steer, Runs, Permissions, Compaction, Revert & Subagents ----------

#[allow(clippy::too_many_arguments)]
#[tauri::command(rename_all = "snake_case")]
pub fn send_message(
    state: State<'_, Shared>,
    session_id: u32,
    text: String,
    files: Option<Vec<String>>,
    reply_to: Option<u32>,
    model: Option<String>,
    workspace: Option<String>,
    targets: Option<Vec<u32>>,
    #[allow(unused_variables)] priority: Option<String>,
    interrupt: Option<bool>,
    halt: Option<bool>,
) -> Result<(), String> {
    let files = files.unwrap_or_default();
    let entry_id = state.next_id();
    let resolved_targets: Vec<Option<u32>>;

    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let session = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
            .ok_or_else(|| format!("Session {session_id} not found"))?;

        if let Some(ws) = workspace.filter(|w| !w.trim().is_empty()) {
            session.workspace = ws;
        }
        for f in &files {
            if !session.files.contains(f) {
                session.files.push(f.clone());
            }
        }
        session.fault = None;
        session.updated_at = Some(Utc::now().timestamp());
        session.when = "Just now".into();
        session.entries.push(Arc::new(EntryDto {
            id: entry_id,
            body: EntryKindDto::Said {
                text,
                files,
            },
            at: Some(crate::state::AppState::format_stamp(Local::now())),
            read: false,
            from: targets
                .as_ref()
                .filter(|t| t.len() == 1)
                .and_then(|t| t.first().copied())
                .or(session.bot),
            reactions: Vec::new(),
            reply_to,
            edited: false,
        }));

        resolved_targets = match targets {
            Some(list) if !list.is_empty() => list.into_iter().map(Some).collect(),
            _ => vec![session.bot],
        };
    }
    state.save();

    // Grok Bot direct halt command while working: stop cleanly without launching a new turn
    if halt.unwrap_or(false) && interrupt.unwrap_or(false) {
        let displaced = state.cancel_run(session_id);
        if let Some(bg_job) = displaced {
            state.emit(BackendEvent::BotInterrupted {
                session_id,
                paused_task: Some(bg_job.label),
            });
        }
        let reply_id = state.next_id();
        let reply_text = "Stopped right away. Everything already completed was kept.".to_string();
        let lead = resolved_targets.first().copied().flatten();
        state.record_entry(
            session_id,
            EntryDto {
                id: reply_id,
                body: EntryKindDto::Reply {
                    text: reply_text.clone(),
                },
                at: None,
                read: true,
                from: lead,
                reactions: Vec::new(),
                reply_to: None,
                edited: false,
            },
        );
        state.emit(BackendEvent::ReplyCompleted {
            session_id,
            entry_id: reply_id,
            text: reply_text,
            bot_id: lead,
            usage: None,
            interim: false,
        });
        return Ok(());
    }

    // Coalesce rapid consecutive direct bot/group messages (350ms) so multi-line bursts
    // batch cleanly into one API turn instead of aborting multiple requests.
    let is_bot_direct = priority.as_deref() == Some("direct");
    let coalesce_ms = if is_bot_direct { 350 } else { 0 };
    agent::spawn_session_turn(
        state.inner().clone(),
        session_id,
        resolved_targets,
        model,
        None,
        coalesce_ms,
    );
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn queue_message(
    state: State<'_, Shared>,
    session_id: u32,
    queue_id: u32,
    text: String,
    files: Option<Vec<String>>,
    reply_to: Option<u32>,
    mode: BusySendMode,
) -> Result<(), String> {
    state.enqueue(
        session_id,
        QueuedItem {
            queue_id,
            text,
            files: files.unwrap_or_default(),
            reply_to,
            mode,
        },
    );
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn steer_message(
    state: State<'_, Shared>,
    session_id: u32,
    queue_id: u32,
    mode: BusySendMode,
) -> Result<(), String> {
    state.reprioritize_queued(session_id, queue_id, mode);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn cancel_queued_message(
    state: State<'_, Shared>,
    session_id: u32,
    queue_id: u32,
) -> Result<(), String> {
    let _ = state.cancel_queued(session_id, queue_id);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn dismiss_background_task(
    state: State<'_, Shared>,
    session_id: u32,
    task_id: u32,
) -> Result<(), String> {
    state.dismiss_background(session_id, task_id);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn stop_run(state: State<'_, Shared>, session_id: u32) -> Result<(), String> {
    let _ = state.cancel_run(session_id);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn retry_run(state: State<'_, Shared>, session_id: u32) -> Result<(), String> {
    let targets = {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let session = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
            .ok_or_else(|| format!("Session {session_id} not found"))?;
        session.fault = None;
        if let Some(bot) = session.bot {
            vec![Some(bot)]
        } else if !session.group_members.is_empty() {
            vec![session.group_members.first().copied()]
        } else {
            vec![None]
        }
    };
    state.save();
    agent::spawn_session_turn(state.inner().clone(), session_id, targets, None, None, 0);
    Ok(())
}

/// Takes out the whole reply that `entry_id` is part of, ready for another. A
/// turn is saved in parts, so this is everything its speaker thought and said
/// since they were last asked. What they did, such as file changes, stays.
fn drop_turn(entries: &mut Vec<Arc<EntryDto>>, entry_id: u32) {
    let Some(at) = entries.iter().position(|e| e.id == entry_id) else {
        return;
    };
    let speaker = entries[at].from;
    let asks = |e: &Arc<EntryDto>| {
        matches!(
            e.body,
            EntryKindDto::Said { .. }
                | EntryKindDto::Routine { .. }
                | EntryKindDto::Handoff { .. }
                | EntryKindDto::Note { .. }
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
                    e.body,
                    EntryKindDto::Reply { .. } | EntryKindDto::Thinking { .. }
                ))
    });
}

#[tauri::command(rename_all = "snake_case")]
pub fn regenerate_reply(
    state: State<'_, Shared>,
    session_id: u32,
    entry_id: u32,
    bot_id: Option<u32>,
    model: Option<String>,
) -> Result<(), String> {
    let target = {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let session = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
            .ok_or_else(|| format!("Session {session_id} not found"))?;
        let inferred = session
            .entries
            .iter()
            .find(|e| e.id == entry_id)
            .and_then(|e| e.from)
            .or(bot_id)
            .or(session.bot);
        drop_turn(&mut session.entries, entry_id);
        session.fault = None;
        inferred
    };
    state.save();
    agent::spawn_session_turn(state.inner().clone(), session_id, vec![target], model, None, 0);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn edit_message(
    state: State<'_, Shared>,
    session_id: u32,
    entry_id: u32,
    text: String,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            if let Some(e) = s.entries.iter_mut().find(|e| e.id == entry_id) {
                let e = Arc::make_mut(e);
                if let EntryKindDto::Said { text: old, .. } = &mut e.body {
                    *old = text;
                    e.edited = true;
                }
            }
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn delete_message(
    state: State<'_, Shared>,
    session_id: u32,
    entry_id: u32,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            s.entries.retain(|e| e.id != entry_id);
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn react_message(
    state: State<'_, Shared>,
    session_id: u32,
    entry_id: u32,
    emoji: String,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            if let Some(e) = s.entries.iter_mut().find(|e| e.id == entry_id) {
                let e = Arc::make_mut(e);
                let before = e.reactions.len();
                e.reactions
                    .retain(|r| !(r.by.is_none() && r.emoji == emoji));
                if e.reactions.len() == before {
                    e.reactions.push(ReactionDto { emoji, by: None });
                }
            }
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn answer_permission(
    state: State<'_, Shared>,
    session_id: u32,
    request_id: String,
    answer: String,
) -> Result<bool, String> {
    // Whether a run was still waiting on it, rather than one that has ended
    Ok(state.resolve_permission(session_id, request_id, permission_decision(&answer)))
}

/// Reads an answer as the interface sends it. Anything unknown declines.
fn permission_decision(answer: &str) -> PermissionDecision {
    match answer {
        "allow_once" | "allowed" => PermissionDecision::Allowed,
        "always_allow" | "always" => PermissionDecision::Always,
        _ => PermissionDecision::Declined,
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn compact_session(
    state: State<'_, Shared>,
    session_id: u32,
) -> Result<(), String> {
    agent::compact_session(state.inner().clone(), session_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn revert_change(
    state: State<'_, Shared>,
    session_id: u32,
    entry_id: u32,
    file: String,
) -> Result<(), String> {
    let state_arc = state.inner().clone();
    let snapshot = tokio::task::spawn_blocking(move || {
        state_arc.take_file_snapshot(session_id, entry_id, &file)
    })
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| "No saved snapshot available to revert.".to_string())?;
    let path = PathBuf::from(&snapshot.path);
    let prev = snapshot.previous_content;
    tokio::task::spawn_blocking(move || match prev {
        Some(prev) => fs::write(&path, prev)
            .map_err(|e| format!("Could not restore {}: {e}", path.display())),
        None => {
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("Could not remove {}: {e}", path.display()))
            } else {
                Ok(())
            }
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            if let Some(e) = s.entries.iter_mut().find(|e| e.id == entry_id) {
                let e = Arc::make_mut(e);
                if let EntryKindDto::Change { reverted, .. } = &mut e.body {
                    *reverted = true;
                }
            }
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn message_subagent(
    state: State<'_, Shared>,
    session_id: u32,
    subagent_id: String,
    text: String,
) -> Result<(), String> {
    state.push_subagent_message(session_id, &subagent_id, true, text.clone());
    if !state.send_to_subagent(&subagent_id, text) {
        state.push_subagent_message(
            session_id,
            &subagent_id,
            false,
            "This subagent has already finished. Ask the main chat to spawn a new one if needed."
                .into(),
        );
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn stop_subagent(
    state: State<'_, Shared>,
    session_id: u32,
    subagent_id: String,
) -> Result<(), String> {
    state.stop_subagent_handle(&subagent_id);
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            if let Some(sa) = s.subagents.iter_mut().find(|a| a.id == subagent_id) {
                sa.state = "idle".into();
                sa.detail = "Stopped".into();
            }
        }
    }
    state.save();
    Ok(())
}

// ---------- Bots ----------

#[allow(clippy::too_many_arguments)]
#[tauri::command(rename_all = "snake_case")]
pub fn create_bot(
    state: State<'_, Shared>,
    id: u32,
    session: u32,
    name: String,
    job: String,
    instructions: Option<String>,
    workspace: Option<String>,
    model: String,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let settings = guard.bootstrap.settings.clone();
        let ws = workspace
            .clone()
            .filter(|w| !w.trim().is_empty())
            .unwrap_or_else(|| settings.default_workspace.clone());
        let skill_enabled = guard.bootstrap.skills.iter().map(|s| s.on).collect();
        guard.bootstrap.bots.push(BotDto {
            id,
            name: name.clone(),
            job,
            instructions: instructions.unwrap_or_default(),
            workspace: workspace.unwrap_or_default(),
            color: None,
            session,
            model,
            edit_freely: settings.permissions.edit_freely,
            run_freely: settings.permissions.run_freely,
            web_freely: settings.permissions.web_freely,
            skill_enabled,
        });
        guard.bootstrap.sessions.push(SessionDto {
            id: session,
            bot: Some(id),
            group_name: None,
            group_members: Vec::new(),
            title: name,
            workspace: ws,
            when: "Just now".into(),
            updated_at: Some(Utc::now().timestamp()),
            files: Vec::new(),
            entries: Vec::new(),
            plan: Vec::new(),
            subagents: Vec::new(),
            fault: None,
            usage: None,
            pinned: false,
            category: None,
        });
        guard.next_id = guard
            .next_id
            .max(id.max(session).saturating_add(1));
    }
    state.save();
    Ok(())
}

#[allow(clippy::too_many_arguments)]
#[tauri::command(rename_all = "snake_case")]
pub fn update_bot(
    state: State<'_, Shared>,
    id: u32,
    name: String,
    job: String,
    instructions: String,
    workspace: String,
    color: Option<String>,
    model: String,
    edit_freely: bool,
    run_freely: bool,
    web_freely: bool,
    skill_enabled: Vec<bool>,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let default_ws = guard.bootstrap.settings.default_workspace.clone();
        let mut bot_session = None;
        if let Some(bot) = guard.bootstrap.bots.iter_mut().find(|b| b.id == id) {
            bot.name = name.clone();
            bot.job = job;
            bot.instructions = instructions;
            bot.workspace = workspace.clone();
            bot.color = color;
            bot.model = model;
            bot.edit_freely = edit_freely;
            bot.run_freely = run_freely;
            bot.web_freely = web_freely;
            bot.skill_enabled = skill_enabled;
            bot_session = Some(bot.session);
        }
        if let Some(sid) = bot_session {
            if let Some(s) = guard.bootstrap.sessions.iter_mut().find(|s| s.id == sid) {
                s.title = name;
                s.workspace = if workspace.trim().is_empty() {
                    default_ws
                } else {
                    workspace
                };
            }
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn delete_bot(state: State<'_, Shared>, id: u32) -> Result<(), String> {
    let session_id = {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let sid = guard
            .bootstrap
            .bots
            .iter()
            .find(|b| b.id == id)
            .map(|b| b.session);
        guard.bootstrap.bots.retain(|b| b.id != id);
        if let Some(sid) = sid {
            guard.bootstrap.sessions.retain(|s| s.id != sid);
        }
        if guard.bootstrap.primary_bot == Some(id) {
            guard.bootstrap.primary_bot = None;
        }
        guard.bootstrap.routines.retain(|r| r.bot != id);
        guard.bootstrap.facts.retain(|f| f.bot != Some(id));
        guard.bootstrap.log.retain(|w| w.bot != id);
        for s in &mut guard.bootstrap.sessions {
            s.group_members.retain(|&m| m != id);
        }
        sid
    };
    if let Some(sid) = session_id {
        state.cancel_run(sid);
        state.forget_session(sid);
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_primary_bot(state: State<'_, Shared>, bot_id: Option<u32>) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        guard.bootstrap.primary_bot = bot_id;
    }
    state.save();
    Ok(())
}

// ---------- Groups ----------

#[tauri::command(rename_all = "snake_case")]
pub fn create_group(
    state: State<'_, Shared>,
    id: u32,
    name: String,
    members: Vec<u32>,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let ws = guard.bootstrap.settings.default_workspace.clone();
        guard.bootstrap.sessions.push(SessionDto {
            id,
            bot: None,
            group_name: Some(name.clone()),
            group_members: members,
            title: name,
            workspace: ws,
            when: "Just now".into(),
            updated_at: Some(Utc::now().timestamp()),
            files: Vec::new(),
            entries: Vec::new(),
            plan: Vec::new(),
            subagents: Vec::new(),
            fault: None,
            usage: None,
            pinned: false,
            category: None,
        });
        guard.next_id = guard.next_id.max(id.saturating_add(1));
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn update_group(
    state: State<'_, Shared>,
    id: u32,
    name: String,
    members: Vec<u32>,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard.bootstrap.sessions.iter_mut().find(|s| s.id == id) {
            s.group_name = Some(name.clone());
            s.title = name;
            s.group_members = members;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn delete_group(state: State<'_, Shared>, id: u32) -> Result<(), String> {
    state.cancel_run(id);
    state.forget_session(id);
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        guard.bootstrap.sessions.retain(|s| s.id != id);
    }
    state.save();
    Ok(())
}

// ---------- Schedules ----------

#[tauri::command(rename_all = "snake_case")]
pub fn create_schedule(
    state: State<'_, Shared>,
    id: u32,
    bot: u32,
    name: String,
    cron: String,
    when: String,
    about: String,
) -> Result<(), String> {
    let next = scheduler::describe_next_run(&cron, Local::now());
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        guard.bootstrap.routines.push(RoutineDto {
            id,
            bot,
            name,
            when,
            cron,
            about,
            next,
            on: true,
            ran_in: None,
            last_run: None,
            last_error: None,
        });
        guard.next_id = guard.next_id.max(id.saturating_add(1));
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn update_schedule(
    state: State<'_, Shared>,
    id: u32,
    bot: u32,
    name: String,
    cron: String,
    when: String,
    about: String,
) -> Result<(), String> {
    let next = scheduler::describe_next_run(&cron, Local::now());
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(r) = guard.bootstrap.routines.iter_mut().find(|r| r.id == id) {
            r.bot = bot;
            r.name = name;
            r.cron = cron;
            r.when = when;
            r.about = about;
            r.next = next;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn toggle_schedule(state: State<'_, Shared>, id: u32, on: bool) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(r) = guard.bootstrap.routines.iter_mut().find(|r| r.id == id) {
            r.on = on;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn delete_schedule(state: State<'_, Shared>, id: u32) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        guard.bootstrap.routines.retain(|r| r.id != id);
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn run_schedule(
    state: State<'_, Shared>,
    id: u32,
    session_id: u32,
    bot_id: u32,
) -> Result<(), String> {
    let routine = {
        let guard = state.data.lock().expect("state mutex poisoned");
        guard
            .bootstrap
            .routines
            .iter()
            .find(|r| r.id == id)
            .cloned()
            .ok_or_else(|| format!("Schedule {id} not found"))?
    };
    scheduler::trigger_routine(
        state.inner().clone(),
        id,
        session_id,
        bot_id,
        routine.name,
        routine.about,
        routine.cron,
    );
    Ok(())
}

// ---------- Skills & Memory ----------

#[tauri::command(rename_all = "snake_case")]
pub fn toggle_skill(state: State<'_, Shared>, id: String, on: bool) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(s) = guard.bootstrap.skills.iter_mut().find(|s| s.id == id) {
            s.on = on;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn remember_fact(
    state: State<'_, Shared>,
    id: u32,
    bot: Option<u32>,
    text: String,
) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if !guard.bootstrap.facts.iter().any(|f| f.id == id) {
            guard.bootstrap.facts.insert(
                0,
                FactDto {
                    id,
                    text,
                    source: "You".into(),
                    bot,
                },
            );
            guard.next_id = guard.next_id.max(id.saturating_add(1));
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn correct_fact(state: State<'_, Shared>, id: u32, text: String) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(f) = guard.bootstrap.facts.iter_mut().find(|f| f.id == id) {
            f.text = text;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_fact_scope(state: State<'_, Shared>, id: u32, bot: Option<u32>) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(f) = guard.bootstrap.facts.iter_mut().find(|f| f.id == id) {
            f.bot = bot;
        }
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn forget_fact(state: State<'_, Shared>, id: u32) -> Result<(), String> {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        guard.bootstrap.facts.retain(|f| f.id != id);
    }
    state.save();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn clear_facts(
    state: State<'_, Shared>,
    scope: crate::state::MemorySelection,
) -> Result<Vec<u32>, String> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.forget_memories(scope))
        .await
        .map_err(|_| "Could not finish saving memory.".to_string())?
}

// ---------- Native OS Helpers (Zero extra crates required) ----------

async fn open_in_os(path: &PathBuf) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let res = {
        // Windows wants its own slashes
        let path: PathBuf = path.components().collect();
        crate::os::shell_open(path.as_os_str())
    };
    #[cfg(not(target_os = "windows"))]
    let res = {
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        Command::new(program).arg(path).status().await.map(drop)
    };
    res.map_err(|e| format!("Could not open {}: {e}", path.display()))
}

async fn native_pick_folder() -> Result<Option<String>, String> {
    if cfg!(target_os = "windows") {
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.FolderBrowserDialog
$d.Description = 'Choose workspace folder'
$d.ShowNewFolderButton = $true
if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { Write-Output $d.SelectedPath }
"#;
        let out = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", script])
            .output()
            .await
            .map_err(|e| format!("Folder dialog failed: {e}"))?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok((!path.is_empty()).then_some(path))
    } else if cfg!(target_os = "macos") {
        let out = Command::new("osascript")
            .args(["-e", "POSIX path of (choose folder with prompt \"Choose workspace folder\")"])
            .output()
            .await
            .map_err(|e| format!("Folder dialog failed: {e}"))?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok((!path.is_empty()).then_some(path))
    } else {
        let out = Command::new("zenity")
            .args(["--file-selection", "--directory", "--title=Choose workspace folder"])
            .output()
            .await
            .map_err(|e| format!("Folder dialog failed: {e}"))?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok((!path.is_empty()).then_some(path))
    }
}

async fn native_pick_files() -> Result<Vec<String>, String> {
    if cfg!(target_os = "windows") {
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Multiselect = $true
$d.Title = 'Attach files'
if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { $d.FileNames | ForEach-Object { Write-Output $_ } }
"#;
        let out = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", script])
            .output()
            .await
            .map_err(|e| format!("File dialog failed: {e}"))?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    } else if cfg!(target_os = "macos") {
        let out = Command::new("osascript")
            .args([
                "-e",
                "set fs to choose file with multiple selections allowed\nset out to \"\"\nrepeat with f in fs\nset out to out & (POSIX path of f) & linefeed\nend repeat\nreturn out",
            ])
            .output()
            .await
            .map_err(|e| format!("File dialog failed: {e}"))?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    } else {
        let out = Command::new("zenity")
            .args(["--file-selection", "--multiple", "--separator=\n"])
            .output()
            .await
            .map_err(|e| format!("File dialog failed: {e}"))?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn programs_are_not_started_by_opening_a_link() {
        use super::runs_when_opened;
        use std::path::Path;

        for program in ["a/setup.EXE", "a/run.bat", "a/x & y.js", "a/run.cmd. "] {
            assert!(runs_when_opened(Path::new(program)), "{program}");
        }
        for document in ["a/notes.txt", "a/main.rs", "a/chart.png", "a/exe", "a.bat/readme"] {
            assert!(!runs_when_opened(Path::new(document)), "{document}");
        }
    }

    #[test]
    fn regenerating_takes_out_the_whole_turn() {
        use super::{drop_turn, EntryDto, EntryKindDto};

        let entry = |id: u32, body: EntryKindDto| std::sync::Arc::new(EntryDto {
            id,
            body,
            at: None,
            read: true,
            from: None,
            reactions: Vec::new(),
            reply_to: None,
            edited: false,
        });
        let said = || EntryKindDto::Said {
            text: "hi".into(),
            files: Vec::new(),
        };
        let reply = || EntryKindDto::Reply { text: "ok".into() };
        let thought = || EntryKindDto::Thinking {
            text: "hm".into(),
            elapsed_ms: None,
        };
        let change = EntryKindDto::Change {
            file: "a.rs".into(),
            removed: Vec::new(),
            added: Vec::new(),
            reverted: false,
        };
        let mut entries = vec![
            entry(1, said()),
            entry(2, reply()),
            entry(3, said()),
            entry(4, reply()),
            entry(5, thought()),
            entry(6, change),
            entry(7, reply()),
        ];
        drop_turn(&mut entries, 7);
        let left: Vec<u32> = entries.iter().map(|e| e.id).collect();
        assert_eq!(left, [1, 2, 3, 6]);
    }

    use super::{permission_decision, PermissionDecision};

    #[test]
    fn permission_answers_from_the_interface_are_understood() {
        assert_eq!(permission_decision("allow_once"), PermissionDecision::Allowed);
        assert_eq!(permission_decision("always_allow"), PermissionDecision::Always);
        assert_eq!(permission_decision("decline"), PermissionDecision::Declined);
        assert_eq!(permission_decision("whatever"), PermissionDecision::Declined);
    }
}
