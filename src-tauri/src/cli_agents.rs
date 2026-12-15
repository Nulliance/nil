//! Claude Code and Codex, driven through their own command line programs.
//!
//! Both are run exactly as a person would run them in a terminal: the official
//! binary, signed in by its own `login`, in non-interactive mode (`claude -p`,
//! `codex exec`). This app never reads, copies or forwards their sign-in tokens
//! and never poses as either client; that is what gets accounts blocked.
//!
//! Each runs a whole turn as its own agent, with its own tools, in the chat's
//! folder. What it may do is set from the chat's permissions. Neither can stop
//! to ask in this mode, so anything that would need asking is refused instead.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, LazyLock, Mutex,
    },
    time::{Duration, Instant},
};

use anyhow::{anyhow, Result};
use serde::Deserialize;
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::watch,
};

use crate::{
    protocol::{
        AppSettings, ConnectionCheck, NamedModel, PermissionDefaults, ProviderConfig,
        ProviderKind, ReasoningEffort, UsageStats,
    },
    providers::{ChatMessage, ModelResponse, StreamDelta},
};

/// Model ids for Claude Code start with this, then the model it is given.
pub const CLAUDE_CODE_PREFIX: &str = "claude-code/";
/// Model ids for Codex start with this, then the model it is given, or `default`.
pub const CODEX_PREFIX: &str = "codex/";

/// What a chat turn lets the agent do, and where.
#[derive(Clone, Debug)]
pub struct AgentTurn {
    pub workspace: PathBuf,
    pub edit_freely: bool,
    pub run_freely: bool,
    pub web_freely: bool,
    pub allowed_commands: Vec<String>,
    pub blocked_commands: Vec<String>,
}

impl AgentTurn {
    pub fn new(
        workspace: PathBuf,
        (edit, run, web): (bool, bool, bool),
        permissions: &PermissionDefaults,
    ) -> Self {
        Self {
            workspace,
            edit_freely: edit,
            run_freely: run,
            web_freely: web,
            allowed_commands: permissions.allowed_commands.clone(),
            blocked_commands: permissions.blocked_commands.clone(),
        }
    }
}

/// The agent's own session for a chat, so the next message carries on from it
/// instead of sending the whole conversation again.
#[derive(Clone)]
struct Thread {
    id: String,
    /// The reply it ended on, to tell that the chat was not edited since.
    last_reply: Arc<str>,
}

static THREADS: LazyLock<Mutex<HashMap<String, Thread>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Drops cached CLI agent thread resumes belonging to a deleted session.
pub fn forget_session(session_id: u32) {
    if let Ok(mut map) = THREADS.lock() {
        let needle_a = format!("session-{session_id}");
        let needle_b = format!(":{session_id}");
        map.retain(|k, _| !k.contains(&needle_a) && !k.ends_with(&needle_b));
    }
}

fn thread_key(kind: ProviderKind, cache_key: &str) -> String {
    format!("{kind:?}:{cache_key}")
}

/// The session to carry on, if the chat is just the last exchange plus a new message.
fn resumable(
    kind: ProviderKind,
    cache_key: Option<&str>,
    messages: &[ChatMessage],
) -> Option<String> {
    let thread = THREADS
        .lock()
        .ok()?
        .get(&thread_key(kind, cache_key?))
        .cloned()?;
    let mut talk = messages
        .iter()
        .rev()
        .filter(|m| !matches!(m, ChatMessage::System(_)));
    if !matches!(talk.next(), Some(ChatMessage::User(..))) {
        return None;
    }
    // Thinking can split a reply into several parts. Match just that tail,
    // without materializing the history, joining parts or copying the reply.
    let mut parts = talk
        .map_while(|m| match m {
            ChatMessage::Assistant { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .peekable();
    parts.peek()?;
    let exact = parts
        .clone()
        .try_fold(thread.last_reply.as_ref(), |rest, part| rest.strip_suffix(part));
    if exact == Some("") {
        return Some(thread.id);
    }
    // Preserve whitespace-insensitive matching, including Unicode whitespace.
    let actual = parts
        .flat_map(|s| s.chars().rev())
        .filter(|c| !c.is_whitespace());
    let expected = thread.last_reply.chars().rev().filter(|c| !c.is_whitespace());
    actual.eq(expected).then_some(thread.id)
}

fn remember(kind: ProviderKind, cache_key: Option<&str>, id: Option<String>, reply: &str) {
    let (Some(key), Some(id)) = (cache_key, id) else {
        return;
    };
    if let Ok(mut threads) = THREADS.lock() {
        threads.insert(
            thread_key(kind, key),
            Thread {
                id,
                last_reply: Arc::from(reply),
            },
        );
    }
}

fn forget(kind: ProviderKind, cache_key: Option<&str>) {
    if let (Some(key), Ok(mut threads)) = (cache_key, THREADS.lock()) {
        threads.remove(&thread_key(kind, key));
    }
}

/// What to send: only the new message when the session carries on, otherwise
/// the conversation so far, written out.
fn prompt_for(messages: &[ChatMessage], resuming: bool, include_system: bool) -> Cow<'_, str> {
    let last_user = messages
        .iter()
        .rev()
        .find_map(|m| match m {
            ChatMessage::User(text, _) => Some(text.as_str()),
            _ => None,
        })
        .unwrap_or_default();
    if resuming {
        return Cow::Borrowed(last_user);
    }
    // Size from borrowed message lengths and role labels. No tool output
    // or hidden system prompt should inflate the allocation.
    let text_bytes: usize = messages
        .iter()
        .map(|m| match m {
            ChatMessage::System(s) if include_system => s.len() + 2,
            ChatMessage::User(text, _) => text.len() + 8,
            ChatMessage::Assistant { text, .. } => text.len() + 13,
            _ => 0,
        })
        .sum();
    let mut out = String::with_capacity(text_bytes + 80);
    if include_system {
        for m in messages {
            if let ChatMessage::System(text) = m {
                out.push_str(text.trim());
                out.push_str("\n\n");
            }
        }
    }
    let mut talk = messages
        .iter()
        .filter(|m| matches!(m, ChatMessage::User(..) | ChatMessage::Assistant { .. }));
    talk.next_back(); // The final message is appended separately below.
    let mut earlier = talk.peekable();
    if earlier.peek().is_some() {
        out.push_str("The conversation so far:\n\n");
        for m in earlier {
            match m {
                ChatMessage::User(text, _) => {
                    out.push_str("User: ");
                    out.push_str(text.trim());
                }
                ChatMessage::Assistant { text, .. } => {
                    out.push_str("Assistant: ");
                    out.push_str(text.trim());
                }
                _ => {}
            }
            out.push_str("\n\n");
        }
        out.push_str("Now reply to the user's latest message:\n\n");
    }
    out.push_str(last_user);
    Cow::Owned(out)
}

// ---------- Finding the programs ----------

fn program_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::ClaudeCode => "claude",
        _ => "codex",
    }
}

static PROGRAM_CACHE: LazyLock<Mutex<HashMap<(ProviderKind, String), (Instant, Option<PathBuf>)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The path set in Settings, or the program as found on PATH or where its own
/// installer puts it. Cached briefly to avoid repeated PATH × PATHEXT stat storms.
pub fn find_program(provider: &ProviderConfig) -> Option<PathBuf> {
    let set = provider.base_url.trim();
    let cache_key = (provider.kind, set.to_string());
    if let Ok(guard) = PROGRAM_CACHE.lock() {
        if let Some((at, cached)) = guard.get(&cache_key) {
            if at.elapsed() < Duration::from_secs(60) {
                return cached.clone();
            }
        }
    }
    let found = find_program_uncached(provider.kind, set);
    if let Ok(mut guard) = PROGRAM_CACHE.lock() {
        guard.insert(cache_key, (Instant::now(), found.clone()));
    }
    found
}

fn find_program_uncached(kind: ProviderKind, set: &str) -> Option<PathBuf> {
    if !set.is_empty() {
        let path = PathBuf::from(set);
        return path.is_file().then_some(path);
    }
    let name = program_name(kind);
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| e.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    // A desktop app may start with a shorter PATH than a terminal has
    if let Some(home) = home_dir() {
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".claude").join("local"));
        dirs.push(home.join(".npm-global").join("bin"));
        if cfg!(windows) {
            dirs.push(home.join("AppData").join("Roaming").join("npm"));
            dirs.push(
                home.join("AppData")
                    .join("Local")
                    .join("Programs")
                    .join("OpenAI")
                    .join("Codex")
                    .join("bin"),
            );
        }
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    for dir in dirs {
        for ext in &exts {
            let candidate = dir.join(format!("{name}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn command(program: &Path, cwd: Option<&Path>) -> Command {
    let mut cmd = Command::new(program);
    if let Some(dir) = cwd.filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    crate::os::hide_windows_console(&mut cmd);
    cmd
}

fn missing(provider: &ProviderConfig) -> anyhow::Error {
    let name = program_name(provider.kind);
    if provider.base_url.trim().is_empty() {
        anyhow!(
            "{} was not found. Install it and sign in with `{name}` in a terminal, or set its path in Settings → Providers.",
            provider.name
        )
    } else {
        anyhow!(
            "{} was not found at {}.",
            provider.name,
            provider.base_url.trim()
        )
    }
}

// ---------- Models ----------

/// The Claude models Claude Code runs, by their full names, so the picker shows
/// the model rather than an alias whose meaning changes underneath it.
const CLAUDE_CODE_MODELS: [(&str, &str); 3] = [
    ("claude-opus-5-5", "Claude Opus 5.5"),
    ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
    ("claude-haiku-5-5", "Claude Haiku 5.5"),
];

/// Where Codex keeps its settings and the model list it fetched for this plan.
fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".codex")))
}

/// The models each program offers, as picker IDs with their names, and the
/// windows of those it reports one for. Claude Code's are fixed; Codex's come
/// from the list Codex itself keeps for the signed-in plan, falling back to the
/// model set in its own config.
pub fn program_models(kind: ProviderKind) -> (Vec<NamedModel>, BTreeMap<String, u32>) {
    match kind {
        ProviderKind::ClaudeCode => (
            CLAUDE_CODE_MODELS
                .iter()
                .map(|(id, name)| NamedModel {
                    id: format!("{CLAUDE_CODE_PREFIX}{id}"),
                    name: (*name).to_string(),
                })
                .collect(),
            BTreeMap::new(),
        ),
        _ => {
            let home = codex_home();
            let cached = home
                .as_ref()
                .and_then(|home| std::fs::read_to_string(home.join("models_cache.json")).ok())
                .map(|raw| parse_codex_models(&raw))
                .unwrap_or_default();
            if !cached.0.is_empty() {
                return cached;
            }
            let configured = home
                .and_then(|home| std::fs::read_to_string(home.join("config.toml")).ok())
                .and_then(|raw| codex_configured_model(&raw));
            let models = configured
                .map(|slug| NamedModel {
                    id: format!("{CODEX_PREFIX}{slug}"),
                    name: tidy_codex_name(&slug),
                })
                .into_iter()
                .collect();
            (models, BTreeMap::new())
        }
    }
}

/// The models in Codex's `models_cache.json` that Codex itself lists, in its order.
fn parse_codex_models(raw: &str) -> (Vec<NamedModel>, BTreeMap<String, u32>) {
    let mut models = Vec::new();
    let mut windows = BTreeMap::new();
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return (models, windows);
    };
    let mut listed: Vec<&Value> = v
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("visibility").and_then(Value::as_str) == Some("list"))
        .collect();
    listed.sort_by_key(|m| m.get("priority").and_then(Value::as_i64).unwrap_or(i64::MAX));
    for model in listed {
        let Some(slug) = model.get("slug").and_then(Value::as_str) else {
            continue;
        };
        let id = format!("{CODEX_PREFIX}{slug}");
        let name = model
            .get("display_name")
            .and_then(Value::as_str)
            .map_or_else(|| tidy_codex_name(slug), tidy_codex_name);
        if let Some(window) = model.get("context_window").and_then(Value::as_u64) {
            windows.insert(id.clone(), window.min(u64::from(u32::MAX)) as u32);
        }
        models.push(NamedModel { id, name });
    }
    (models, windows)
}

/// The `model = "…"` line of Codex's `config.toml`, outside any table.
fn codex_configured_model(raw: &str) -> Option<String> {
    for line in raw.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            break;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "model" {
            let value = value.trim().trim_matches('"').trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Names a model the way the rest of the picker does: "GPT-6.2-Sol" and
/// "gpt-6.2-sol" both become "GPT-6.2 Sol".
fn tidy_codex_name(raw: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for (at, part) in raw.split(['-', ' ']).filter(|p| !p.is_empty()).enumerate() {
        let lower = part.to_ascii_lowercase();
        let starts_number = part.starts_with(|c: char| c.is_ascii_digit());
        if at == 0 && lower == "gpt" {
            words.push("GPT".into());
        } else if starts_number && words.last().is_some_and(|w| w == "GPT") {
            // The version joins the family: GPT-6.2
            let family = words.pop().unwrap_or_default();
            words.push(format!("{family}-{part}"));
        } else {
            let mut chars = part.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            words.push(first.into_iter().chain(chars).collect());
        }
    }
    words.join(" ")
}

/// Zero-allocation fast path for `upgrade_saved_models`: only allocates when a
/// legacy alias actually appears in `raw`.
pub fn upgrade_saved_models_cow(raw: &str) -> std::borrow::Cow<'_, str> {
    let has_claude_alias = raw.contains(CLAUDE_CODE_PREFIX)
        && ["opus", "sonnet", "haiku"]
            .iter()
            .any(|alias| raw.contains(&format!("\"{CLAUDE_CODE_PREFIX}{alias}\"")));
    let old_codex = format!("\"{CODEX_PREFIX}default\"");
    let has_codex_alias = raw.contains(&old_codex);
    if !has_claude_alias && !has_codex_alias {
        return std::borrow::Cow::Borrowed(raw);
    }
    let mut out = raw.to_string();
    if has_claude_alias {
        for (alias, (id, _)) in ["opus", "sonnet", "haiku"].iter().zip(CLAUDE_CODE_MODELS) {
            out = out.replace(
                &format!("\"{CLAUDE_CODE_PREFIX}{alias}\""),
                &format!("\"{CLAUDE_CODE_PREFIX}{id}\""),
            );
        }
    }
    if has_codex_alias {
        let (listed, _) = program_models(ProviderKind::Codex);
        if let Some(first) = listed.first() {
            out = out.replace(&old_codex, &format!("\"{}\"", first.id));
        }
    }
    std::borrow::Cow::Owned(out)
}

/// Picker IDs saved before the programs' models were listed by name: Claude
/// Code's aliases, and Codex's "whatever it defaults to". Each becomes the model
/// it stood for, so saved chats, bots and settings keep working and show it.
#[cfg(test)]
pub fn upgrade_saved_models(raw: &str) -> String {
    upgrade_saved_models_cow(raw).into_owned()
}

// ---------- Checking ----------

/// Whether the program is there and signed in, from its own status commands.
pub async fn test(provider: &ProviderConfig) -> ConnectionCheck {
    let failed = |message: String| ConnectionCheck {
        ok: false,
        message,
        models: Vec::new(),
        latency_ms: None,
        named_models: Vec::new(),
        windows: Default::default(),
    };
    let Some(program) = find_program(provider) else {
        return failed(missing(provider).to_string());
    };
    let started = Instant::now();
    let version_fut = run_quiet(&program, &["--version"]);
    let auth_args: &[&str] = match provider.kind {
        ProviderKind::ClaudeCode => &["auth", "status"],
        _ => &["login", "status"],
    };
    let auth_fut = run_quiet(&program, auth_args);
    let (version_res, auth_res) = tokio::join!(version_fut, auth_fut);
    let version = match version_res {
        Ok(out) => out.lines().next().unwrap_or_default().trim().to_string(),
        Err(err) => return failed(format!("{} did not start: {err}", provider.name)),
    };
    let signed_in = match provider.kind {
        ProviderKind::ClaudeCode => auth_res
            .ok()
            .and_then(|out| serde_json::from_str::<Value>(&out).ok())
            .and_then(|v| v.get("loggedIn").and_then(Value::as_bool)),
        _ => auth_res
            .ok()
            .map(|out| out.to_ascii_lowercase().contains("logged in")),
    };
    let latency_ms = Some(started.elapsed().as_millis() as u64);
    match signed_in {
        Some(false) => ConnectionCheck {
            latency_ms,
            ..failed(format!(
                "Found {version}, but not signed in. Run `{} login` in a terminal.",
                program_name(provider.kind)
            ))
        },
        _ => {
            let (named_models, windows) = program_models(provider.kind);
            ConnectionCheck {
                ok: true,
                message: format!("Ready · {version}"),
                models: named_models.iter().map(|m| m.id.clone()).collect(),
                latency_ms,
                named_models,
                windows,
            }
        }
    }
}

async fn run_quiet(program: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = command(program, None);
    cmd.args(args).stdin(Stdio::null());
    let out = tokio::time::timeout(Duration::from_secs(20), cmd.output())
        .await
        .map_err(|_| anyhow!("timed out"))??;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text)
}

// ---------- Running a turn ----------

#[allow(clippy::too_many_arguments)]
pub async fn complete<F>(
    settings: &AppSettings,
    provider: &ProviderConfig,
    model: &str,
    messages: &[ChatMessage],
    cache_key: Option<&str>,
    turn: Option<&AgentTurn>,
    cancel: &mut watch::Receiver<bool>,
    mut on_delta: F,
) -> Result<ModelResponse>
where
    F: FnMut(StreamDelta) + Send,
{
    let program = find_program(provider).ok_or_else(|| missing(provider))?;
    // Only chat turns carry on a session; one-off jobs (titles, summaries) stand alone
    let session_key = turn.and(cache_key);
    let resume = resumable(provider.kind, session_key, messages);

    let job = Job {
        settings,
        provider,
        program: &program,
        model,
        messages,
        turn,
    };
    let said = AtomicBool::new(false);
    let mut sink = |delta: StreamDelta| {
        said.store(true, Ordering::Relaxed);
        on_delta(delta);
    };
    let mut run = match job.run(resume.as_deref(), cancel, &mut sink).await {
        // A session the program no longer has: start again with the whole chat,
        // unless some of a reply has already been shown
        Err(_) if resume.is_some() && !said.load(Ordering::Relaxed) && !*cancel.borrow() => {
            forget(provider.kind, session_key);
            job.run(None, cancel, &mut sink).await?
        }
        other => other?,
    };

    remember(provider.kind, session_key, run.session.take(), &run.text);
    Ok(ModelResponse {
        text: run.text,
        thinking: run.thinking,
        tool_calls: Vec::new(),
        usage: UsageStats {
            input_tokens: run.input_tokens,
            output_tokens: run.output_tokens,
            ..UsageStats::default()
        },
    })
}

/// One go of the program for a turn.
struct Job<'a> {
    settings: &'a AppSettings,
    provider: &'a ProviderConfig,
    program: &'a Path,
    model: &'a str,
    messages: &'a [ChatMessage],
    turn: Option<&'a AgentTurn>,
}

impl Job<'_> {
    async fn run<F>(
        &self,
        resume: Option<&str>,
        cancel: &mut watch::Receiver<bool>,
        on_delta: &mut F,
    ) -> Result<Run>
    where
        F: FnMut(StreamDelta) + Send,
    {
        let provider = self.provider;
        let prompt = prompt_for(self.messages, resume.is_some(), self.turn.is_none());
        let cwd = self.turn.map(|t| t.workspace.as_path());

        let mut cmd = command(self.program, cwd);
        let effort = self.settings.reasoning;
        match provider.kind {
            ProviderKind::ClaudeCode => {
                claude_args(&mut cmd, self.model, effort, self.turn, resume)
            }
            _ => codex_args(&mut cmd, self.model, effort, self.turn, resume),
        }

        let mut child = cmd.spawn().map_err(|err| {
            anyhow!(
                "{} did not start ({}): {err}",
                provider.name,
                self.program.display()
            )
        })?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("No output"))?;
        let mut stderr = child.stderr.take().ok_or_else(|| anyhow!("No output"))?;
        let errors = tokio::spawn(async move {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text).await;
            text
        });

        // Drain both output pipes while feeding a long prompt. Startup output
        // and cancellation need not wait for the program to consume all input.
        let send = async move {
            if let Some(mut stdin) = stdin {
                // A program that stops at once reports its error on stderr.
                let _ = stdin.write_all(prompt.as_bytes()).await;
                let _ = stdin.shutdown().await;
            }
            Ok::<_, anyhow::Error>(())
        };
        let receive = async {
            let mut stdout = BufReader::new(stdout);
            let mut line = Vec::new();
            let mut run = Run::default();
            loop {
                tokio::select! {
                    n = stdout.read_until(b'\n', &mut line) => {
                        if n? == 0 { break; }
                        let text = std::str::from_utf8(&line).map_err(|_| {
                            std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "stream did not contain valid UTF-8",
                            )
                        })?;
                        run.line(provider.kind, text.trim(), on_delta);
                        line.clear();
                        // Don't pin exceptionally large, one-off records until exit.
                        if line.capacity() > 64 * 1024 { line = Vec::new(); }
                    }
                    Ok(()) = cancel.changed() => {
                        if *cancel.borrow() {
                            let _ = child.kill().await;
                            return Err(anyhow!("Cancelled"));
                        }
                    }
                }
            }
            Ok(run)
        };
        let (_, mut run) = tokio::try_join!(send, receive)?;
        let status = child.wait().await?;
        let stderr_text = errors.await.unwrap_or_default();

        if let Some(err) = run.error.take() {
            return Err(anyhow!("{}: {err}", provider.name));
        }
        if run.text.trim().is_empty() {
            if let Some(result) = run.result.take() {
                on_delta(StreamDelta::Text(result.clone()));
                run.text = result;
            }
        }
        if !status.success() && run.text.trim().is_empty() {
            let detail = stderr_text.trim();
            return Err(anyhow!(
                "{} stopped ({status}){}",
                provider.name,
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {}", crate::tools::truncate_str(detail, 600))
                }
            ));
        }
        Ok(run)
    }
}

fn claude_args(
    cmd: &mut Command,
    model: &str,
    effort: ReasoningEffort,
    turn: Option<&AgentTurn>,
    resume: Option<&str>,
) {
    cmd.args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
    ]);
    if !model.is_empty() && model != "default" {
        cmd.args(["--model", model]);
    }
    let level = match effort {
        ReasoningEffort::Off | ReasoningEffort::Low => "low",
        ReasoningEffort::Medium => "medium",
        ReasoningEffort::High => "high",
    };
    cmd.args(["--effort", level]);
    match turn {
        None => {
            cmd.args(["--tools", "", "--no-session-persistence"]);
        }
        Some(turn) => {
            // Anything not allowed here is refused rather than asked about
            cmd.args(["--permission-mode", "dontAsk"]);
            let mut allowed: Vec<String> = Vec::new();
            if turn.edit_freely {
                allowed.extend(["Edit", "Write", "MultiEdit", "NotebookEdit"].map(String::from));
            }
            // Windows has a PowerShell tool beside Bash, under the same rules
            if turn.run_freely {
                allowed.extend(SHELLS.map(String::from));
            } else {
                allowed.extend(command_rules(&turn.allowed_commands));
            }
            if turn.web_freely {
                allowed.extend(["WebFetch", "WebSearch"].map(String::from));
            }
            if !allowed.is_empty() {
                cmd.arg("--allowedTools");
                cmd.args(&allowed);
            }
            let blocked = command_rules(&turn.blocked_commands);
            if !blocked.is_empty() {
                cmd.arg("--disallowedTools");
                cmd.args(&blocked);
            }
            if let Some(id) = resume {
                cmd.args(["--resume", id]);
            }
        }
    }
}

/// Claude Code's shell tools.
const SHELLS: [&str; 2] = ["Bash", "PowerShell"];

/// Rules for command prefixes, for each shell tool.
fn command_rules(prefixes: &[String]) -> Vec<String> {
    prefixes
        .iter()
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .flat_map(|c| SHELLS.map(|shell| format!("{shell}({c}:*)")))
        .collect()
}

fn codex_args(
    cmd: &mut Command,
    model: &str,
    effort: ReasoningEffort,
    turn: Option<&AgentTurn>,
    resume: Option<&str>,
) {
    cmd.args(["exec", "--json", "--skip-git-repo-check"]);
    if turn.is_none() {
        cmd.arg("--ephemeral");
    }
    if !model.is_empty() && model != "default" {
        cmd.args(["--model", model]);
    }
    let level = match effort {
        // Not every Codex model takes `minimal`, so off is as low as all go
        ReasoningEffort::Off | ReasoningEffort::Low => "low",
        ReasoningEffort::Medium => "medium",
        ReasoningEffort::High => "high",
    };
    let writes = turn.is_some_and(|t| t.edit_freely);
    let web = turn.is_some_and(|t| t.web_freely);
    let sandbox = if writes {
        "workspace-write"
    } else {
        "read-only"
    };
    for setting in [
        format!("model_reasoning_effort={level}"),
        "approval_policy=never".to_string(),
        format!("sandbox_mode={sandbox}"),
        format!("sandbox_workspace_write.network_access={}", writes && web),
        format!("web_search={}", if web { "live" } else { "disabled" }),
    ] {
        cmd.args(["-c", &setting]);
    }
    if let Some(id) = resume {
        cmd.args(["resume", id]);
    }
    cmd.arg("-");
}

// The common text events need just a handful of strings. Borrow them for
// the duration of this line; the complete parsers below handle other shapes.
#[derive(Deserialize)]
struct TextEvent<'a> {
    r#type: &'a str,
    session_id: Option<&'a str>,
    parent_tool_use_id: Option<serde::de::IgnoredAny>,
    #[serde(borrow)]
    event: Option<ClaudeEvent<'a>>,
    #[serde(borrow)]
    item: Option<TextItem<'a>>,
}

#[derive(Deserialize)]
struct ClaudeEvent<'a> {
    r#type: &'a str,
    #[serde(borrow)]
    delta: TextItem<'a>,
}

#[derive(Deserialize)]
struct TextItem<'a> {
    r#type: &'a str,
    #[serde(default, borrow)]
    text: Cow<'a, str>,
    #[serde(default, borrow)]
    thinking: Cow<'a, str>,
}

/// What has come back so far.
#[derive(Default)]
struct Run {
    text: String,
    thinking: String,
    session: Option<String>,
    result: Option<String>,
    error: Option<String>,
    input_tokens: u32,
    output_tokens: u32,
    /// A tool ran since the last words, so the next words start a new paragraph.
    after_tool: bool,
}

impl Run {
    fn line<F: FnMut(StreamDelta)>(&mut self, kind: ProviderKind, line: &str, emit: &mut F) {
        // Serde can read a struct from a positional array, but these events
        // are strictly objects. Route arrays and large tool records directly
        // to the full parser instead of interpreting them as text frames.
        let frame = (line.len() <= 4096 && !line.contains('['))
            .then(|| serde_json::from_str::<TextEvent>(line).ok())
            .flatten();
        if let Some(frame) = frame {
            match (kind, frame.r#type) {
                (ProviderKind::ClaudeCode, "stream_event") => {
                    if let Some(event) = frame.event {
                        self.session_id(frame.session_id);
                        if frame.parent_tool_use_id.is_none() && event.r#type == "content_block_delta" {
                            match event.delta.r#type {
                                "text_delta" => self.say(&event.delta.text, emit),
                                "thinking_delta" => self.think(&event.delta.thinking, emit),
                                _ => {}
                            }
                        }
                        return;
                    }
                }
                (ProviderKind::Codex, "item.completed") => {
                    if let Some(item) = frame.item.filter(|it| it.r#type == "agent_message") {
                        self.say(&item.text, emit);
                        self.after_tool = true;
                        return;
                    }
                }
                _ => {}
            }
        }
        // Preserve the original permissive handling of other fields, nested
        // tool events, malformed lines, errors and usage records.
        let Ok(event) = serde_json::from_str::<Value>(line) else { return };
        match kind {
            ProviderKind::ClaudeCode => self.claude_event(&event, emit),
            _ => self.codex_event(&event, emit),
        }
    }

    fn session_id(&mut self, id: Option<&str>) {
        if let Some(id) = id.filter(|id| self.session.as_deref() != Some(*id)) {
            self.session = Some(id.to_owned());
        }
    }

    fn say<F: FnMut(StreamDelta)>(&mut self, chunk: &str, on_delta: &mut F) {
        if chunk.is_empty() {
            return;
        }
        if self.after_tool && !self.text.trim().is_empty() {
            self.text.push_str("\n\n");
            on_delta(StreamDelta::Text("\n\n".into()));
        }
        self.after_tool = false;
        self.text.push_str(chunk);
        on_delta(StreamDelta::Text(chunk.to_string()));
    }

    fn think<F: FnMut(StreamDelta)>(&mut self, chunk: &str, on_delta: &mut F) {
        if chunk.is_empty() {
            return;
        }
        self.thinking.push_str(chunk);
        on_delta(StreamDelta::Thinking(chunk.to_string()));
    }

    /// A step the agent took, told as a line of its thinking.
    fn step<F: FnMut(StreamDelta)>(&mut self, line: &str, on_delta: &mut F) {
        let sep = if self.thinking.is_empty() || self.thinking.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        self.think(&format!("{sep}{line}\n"), on_delta);
        self.after_tool = true;
    }

    /// `claude -p --output-format stream-json --include-partial-messages`
    fn claude_event<F: FnMut(StreamDelta)>(&mut self, event: &Value, on_delta: &mut F) {
        self.session_id(event.get("session_id").and_then(Value::as_str));
        match event.get("type").and_then(Value::as_str) {
            Some("stream_event") => {
                // Only the agent's own words, not those of agents it starts
                if !event.get("parent_tool_use_id").is_none_or(Value::is_null) {
                    return;
                }
                let inner = &event["event"];
                if inner["type"] == "content_block_delta" {
                    let delta = &inner["delta"];
                    match delta["type"].as_str() {
                        Some("text_delta") => {
                            self.say(delta["text"].as_str().unwrap_or_default(), on_delta)
                        }
                        Some("thinking_delta") => {
                            self.think(delta["thinking"].as_str().unwrap_or_default(), on_delta)
                        }
                        _ => {}
                    }
                }
            }
            Some("assistant") => {
                if !event.get("parent_tool_use_id").is_none_or(Value::is_null) {
                    return;
                }
                let Some(blocks) = event["message"]["content"].as_array() else {
                    return;
                };
                for block in blocks {
                    if block["type"] == "tool_use" {
                        let line =
                            claude_step(block["name"].as_str().unwrap_or("Tool"), &block["input"]);
                        self.step(&line, on_delta);
                    }
                }
            }
            Some("result") => {
                let usage = &event["usage"];
                let num = |key: &str| usage[key].as_u64().unwrap_or(0) as u32;
                self.input_tokens = num("input_tokens")
                    + num("cache_read_input_tokens")
                    + num("cache_creation_input_tokens");
                self.output_tokens = num("output_tokens");
                let result = event["result"].as_str().map(str::to_string);
                if event["is_error"].as_bool().unwrap_or(false)
                    || event["subtype"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("error"))
                {
                    let detail = result
                        .clone()
                        .filter(|r| !r.trim().is_empty())
                        .or_else(|| {
                            event["errors"].as_array().map(|list| {
                                list.iter()
                                    .filter_map(Value::as_str)
                                    .collect::<Vec<_>>()
                                    .join("; ")
                            })
                        })
                        .unwrap_or_else(|| "the turn failed".into());
                    self.error = Some(detail);
                } else {
                    self.result = result;
                }
            }
            _ => {}
        }
    }

    /// `codex exec --json`
    fn codex_event<F: FnMut(StreamDelta)>(&mut self, event: &Value, on_delta: &mut F) {
        match event.get("type").and_then(Value::as_str) {
            Some("thread.started") => {
                if let Some(id) = event["thread_id"].as_str() {
                    self.session = Some(id.to_string());
                }
            }
            Some("item.started") => {
                let item = &event["item"];
                if item["type"] == "command_execution" {
                    let command = item["command"].as_str().unwrap_or_default();
                    self.step(&format!("Running `{}`", one_line(command)), on_delta);
                }
            }
            Some("item.completed") => {
                let item = &event["item"];
                match item["type"].as_str() {
                    Some("agent_message") => {
                        self.say(item["text"].as_str().unwrap_or_default(), on_delta);
                        self.after_tool = true;
                    }
                    Some("reasoning") => {
                        let text = item["text"].as_str().unwrap_or_default();
                        self.think(&format!("{}\n", text.trim_end()), on_delta);
                    }
                    Some("file_change") => {
                        for change in item["changes"].as_array().into_iter().flatten() {
                            let path = change["path"].as_str().unwrap_or_default();
                            let verb = match change["kind"].as_str() {
                                Some("add") => "Created",
                                Some("delete") => "Deleted",
                                _ => "Edited",
                            };
                            self.step(&format!("{verb} {path}"), on_delta);
                        }
                    }
                    Some("web_search") => {
                        let query = item["query"].as_str().unwrap_or_default();
                        self.step(
                            &format!("Searched the web for \"{}\"", one_line(query)),
                            on_delta,
                        );
                    }
                    Some("mcp_tool_call") => {
                        let tool = item["tool"].as_str().unwrap_or("a tool");
                        self.step(&format!("Used {tool}"), on_delta);
                    }
                    Some("error") => {
                        let message = item["message"].as_str().unwrap_or_default();
                        self.step(&format!("Problem: {}", one_line(message)), on_delta);
                    }
                    _ => {}
                }
            }
            Some("turn.completed") => {
                let usage = &event["usage"];
                self.input_tokens = usage["input_tokens"].as_u64().unwrap_or(0) as u32;
                self.output_tokens = usage["output_tokens"].as_u64().unwrap_or(0) as u32;
            }
            Some("turn.failed") => {
                let message = event["error"]["message"]
                    .as_str()
                    .unwrap_or("the turn failed");
                self.error = Some(message.to_string());
            }
            Some("error") => {
                if let Some(message) = event["message"].as_str() {
                    self.error = Some(message.to_string());
                }
            }
            _ => {}
        }
    }
}

fn one_line(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::tools::truncate_str(&flat, 160)
}

fn claude_step(name: &str, input: &Value) -> String {
    let field = |key: &str| input[key].as_str().map(one_line).unwrap_or_default();
    match name {
        "Bash" | "PowerShell" => format!("Running `{}`", field("command")),
        "Read" => format!("Read {}", field("file_path")),
        "Edit" | "MultiEdit" => format!("Edited {}", field("file_path")),
        "Write" => format!("Wrote {}", field("file_path")),
        "Glob" => format!("Looked for {}", field("pattern")),
        "Grep" => format!("Searched for \"{}\"", field("pattern")),
        "WebFetch" => format!("Read {}", field("url")),
        "WebSearch" => format!("Searched the web for \"{}\"", field("query")),
        "Task" | "Agent" => format!("Started a helper: {}", field("description")),
        "TodoWrite" => "Updated its to-do list".into(),
        other => format!("Used {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_list_their_models_by_name() {
        let (claude, _) = program_models(ProviderKind::ClaudeCode);
        assert_eq!(claude[0].id, "claude-code/claude-opus-5-5");
        assert_eq!(claude[0].name, "Claude Opus 5.5");

        let cache = r#"{"models":[
            {"slug":"gpt-6.2-astra","display_name":"GPT-6.2-Astra","visibility":"list","priority":2,"context_window":272000},
            {"slug":"gpt-reserve","display_name":"GPT-Reserve","visibility":"hide","priority":4},
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2-Sol","visibility":"list","priority":1,"context_window":500000}
        ]}"#;
        let (codex, windows) = parse_codex_models(cache);
        let names: Vec<_> = codex.iter().map(|m| (m.id.as_str(), m.name.as_str())).collect();
        assert_eq!(
            names,
            [("codex/gpt-6.2-sol", "GPT-6.2 Sol"), ("codex/gpt-6.2-astra", "GPT-6.2 Astra")]
        );
        assert_eq!(windows.get("codex/gpt-6.2-astra"), Some(&272_000));

        assert_eq!(tidy_codex_name("gpt-6.1-terra"), "GPT-6.1 Terra");
        assert_eq!(tidy_codex_name("GPT-6.1 Terra"), "GPT-6.1 Terra");
        assert_eq!(
            codex_configured_model("model = \"gpt-6.2-astra\"\n[profiles.x]\nmodel = \"other\""),
            Some("gpt-6.2-astra".into())
        );
    }

    #[test]
    fn saved_aliases_become_the_models_they_stood_for() {
        let saved = r#"{"default_model":"claude-code/opus","favorites":["claude-code/haiku","qwen4-35b"]}"#;
        let upgraded = upgrade_saved_models(saved);
        assert!(upgraded.contains(r#""claude-code/claude-opus-5-5""#));
        assert!(upgraded.contains(r#""claude-code/claude-haiku-5-5""#));
        assert!(upgraded.contains(r#""qwen4-35b""#));
        // Nothing to upgrade, nothing touched
        assert_eq!(upgrade_saved_models(r#"{"a":"b"}"#), r#"{"a":"b"}"#);
    }

    fn collect(kind: ProviderKind, lines: &[&str]) -> Run {
        let mut run = Run::default();
        let mut sink = |_d: StreamDelta| {};
        for line in lines {
            run.line(kind, line, &mut sink);
        }
        run
    }

    #[test]
    fn cli_text_frames_match_the_complete_parser_including_fallbacks() {
        for (kind, lines) in [
            (ProviderKind::ClaudeCode, &[
                r#"{"type":"stream_event","session_id":"s1","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"plan\n"}}}"#,
                r#"{"type":"stream_event","session_id":"s1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"青山"}}}"#,
                r#"{"type":"stream_event","session_id":"s2","parent_tool_use_id":"p1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"ignored"}}}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"\nMore."}}}"#,
                r#"{"type":"result","subtype":"success","usage":{"output_tokens":4}}"#,
            ]),
            (ProviderKind::Codex, &[
                r#"{"type":"item.completed","item":["agent_message","not an object",""]}"#,
                r#"{"type":"item.completed","item":{"type":"reasoning","text":"Plan"}} "#,
                r#"{"type":"item.completed","item":{"type":"agent_message","text":"青山\nclouds."}}"#,
                r#"{"type":"item.completed","item":{"type":"agent_message","text":"Next."}}"#,
                r#"{"type":"turn.completed","usage":{"input_tokens":30,"output_tokens":5}}"#,
            ]),
        ] {
            let mut actual = Run::default();
            let mut expected = Run::default();
            let mut observed = Vec::new();
            let mut reference = Vec::new();
            for line in lines {
                actual.line(kind, line, &mut |d| observed.push(format!("{d:?}")));
                let v: Value = serde_json::from_str(line).unwrap();
                let mut sink = |d: StreamDelta| reference.push(format!("{d:?}"));
                match kind {
                    ProviderKind::ClaudeCode => expected.claude_event(&v, &mut sink),
                    _ => expected.codex_event(&v, &mut sink),
                }
            }
            assert_eq!(observed, reference);
            assert_eq!(actual.text, expected.text);
            assert_eq!(actual.thinking, expected.thinking);
            assert_eq!(actual.session, expected.session);
            assert_eq!(actual.input_tokens, expected.input_tokens);
            assert_eq!(actual.output_tokens, expected.output_tokens);
        }
    }

    #[test]
    fn reads_claude_code_stream() {
        let run = collect(
            ProviderKind::ClaudeCode,
            &[
                r#"{"type":"system","subtype":"init","session_id":"s1"}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Looking."}},"parent_tool_use_id":null}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"git status"}}]},"parent_tool_use_id":null}"#,
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Clean."}},"parent_tool_use_id":null}"#,
                r#"{"type":"result","subtype":"success","is_error":false,"result":"Clean.","session_id":"s1","usage":{"input_tokens":2,"cache_read_input_tokens":10,"output_tokens":4}}"#,
            ],
        );
        assert_eq!(run.text, "Looking.\n\nClean.");
        assert_eq!(run.thinking, "Running `git status`\n");
        assert_eq!(run.session.as_deref(), Some("s1"));
        assert_eq!((run.input_tokens, run.output_tokens), (12, 4));
        assert!(run.error.is_none());
    }

    #[test]
    fn reads_codex_stream_and_failures() {
        let run = collect(
            ProviderKind::Codex,
            &[
                r#"{"type":"thread.started","thread_id":"t1"}"#,
                r#"{"type":"item.started","item":{"type":"command_execution","command":"ls -la"}}"#,
                r#"{"type":"item.completed","item":{"type":"agent_message","text":"Two files."}}"#,
                r#"{"type":"turn.completed","usage":{"input_tokens":30,"output_tokens":5}}"#,
            ],
        );
        assert_eq!(run.text, "Two files.");
        assert_eq!(run.session.as_deref(), Some("t1"));
        assert_eq!(run.output_tokens, 5);

        let failed = collect(
            ProviderKind::Codex,
            &[r#"{"type":"turn.failed","error":{"message":"You've hit your usage limit."}}"#],
        );
        assert_eq!(
            failed.error.as_deref(),
            Some("You've hit your usage limit.")
        );
    }

    /// Runs the real Claude Code program: `cargo test live_claude_code -- --ignored`.
    #[tokio::test]
    #[ignore = "runs the installed Claude Code program, which uses its plan"]
    async fn live_claude_code_turn_and_follow_up() {
        let mut settings = AppSettings::default();
        settings.reasoning = ReasoningEffort::Low;
        let provider = settings
            .providers
            .iter()
            .find(|p| p.kind == ProviderKind::ClaudeCode)
            .cloned()
            .unwrap();
        let turn = AgentTurn::new(
            std::env::temp_dir(),
            (false, false, false),
            &PermissionDefaults::default(),
        );
        let (_tx, mut rx) = watch::channel(false);
        let mut messages = vec![
            ChatMessage::System("ignored for turns".into()),
            ChatMessage::user("Remember the word lantern. Reply with just: ok".into()),
        ];
        let first = complete(
            &settings,
            &provider,
            "haiku",
            &messages,
            Some("live-test"),
            Some(&turn),
            &mut rx,
            |_| {},
        )
        .await
        .unwrap();
        println!("first: {:?}", first.text);
        messages.push(ChatMessage::Assistant {
            text: first.text.clone(),
            reasoning: None,
            tool_calls: Vec::new(),
        });
        messages.push(ChatMessage::user(
            "Which word did I ask you to remember? One word.".into(),
        ));
        assert!(resumable(ProviderKind::ClaudeCode, Some("live-test"), &messages).is_some());
        let second = complete(
            &settings,
            &provider,
            "haiku",
            &messages,
            Some("live-test"),
            Some(&turn),
            &mut rx,
            |_| {},
        )
        .await
        .unwrap();
        println!(
            "second: {:?} ({} in / {} out)",
            second.text, second.usage.input_tokens, second.usage.output_tokens
        );
        assert!(second.text.to_lowercase().contains("lantern"));
    }

    #[test]
    fn resume_matches_consecutive_reply_parts_and_unicode_whitespace_only() {
        let key = Some("nil-resume-parts");
        let kind = ProviderKind::Codex;
        let assistant = |text: &str| ChatMessage::Assistant {
            text: text.into(),
            reasoning: None,
            tool_calls: Vec::new(),
        };
        let next = ChatMessage::user("next".into());
        let mut messages = vec![
            assistant("earlier"),
            ChatMessage::user("first".into()),
            assistant("今天"),
            ChatMessage::System("sys".into()),
            assistant(" 很好"),
            next.clone(),
        ];
        for reply in ["今天 很好", "今\u{3000}天很\n好"] {
            remember(kind, key, Some("t1".into()), reply);
            assert_eq!(resumable(kind, key, &messages).as_deref(), Some("t1"));
        }
        messages[4] = assistant("很冷");
        assert!(resumable(kind, key, &messages).is_none());
        messages[4] = assistant("很好");
        messages[3] = ChatMessage::Tool {
            name: "example".into(),
            tool_call_id: "1".into(),
            content: "ok".into(),
        };
        assert!(resumable(kind, key, &messages).is_none());
        remember(kind, key, Some("t2".into()), "");
        assert!(resumable(kind, key, &[next.clone()]).is_none());
        assert!(resumable(kind, key, &[assistant(""), next]).is_some());
        forget(kind, key);
    }

    #[test]
    fn resumes_only_an_unedited_chat() {
        let key = Some("nil-agent-s-test");
        remember(ProviderKind::Codex, key, Some("t9".into()), "Hello there");
        let carry_on = vec![
            ChatMessage::System("sys".into()),
            ChatMessage::user("hi".into()),
            ChatMessage::Assistant {
                text: "Hello there".into(),
                reasoning: None,
                tool_calls: Vec::new(),
            },
            ChatMessage::user("next".into()),
        ];
        assert_eq!(
            resumable(ProviderKind::Codex, key, &carry_on).as_deref(),
            Some("t9")
        );
        assert!(matches!(prompt_for(&carry_on, true, false), Cow::Borrowed("next")));

        // The same reply saved in two parts is still the same reply
        let part = |text: &str| ChatMessage::Assistant {
            text: text.into(),
            reasoning: None,
            tool_calls: Vec::new(),
        };
        let in_parts = vec![
            ChatMessage::user("hi".into()),
            part("Hello"),
            part("there"),
            ChatMessage::user("next".into()),
        ];
        assert_eq!(
            resumable(ProviderKind::Codex, key, &in_parts).as_deref(),
            Some("t9")
        );

        let edited = vec![ChatMessage::user("hi again".into())];
        assert!(resumable(ProviderKind::Codex, key, &edited).is_none());
        let fresh = prompt_for(&carry_on, false, false);
        assert!(fresh.contains("User: hi") && fresh.ends_with("next") && !fresh.contains("sys"));
    }
}
