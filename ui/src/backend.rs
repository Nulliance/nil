//! Typed contract between the Leptos interface and the Tauri desktop backend.
//!
//! Every setting, provider configuration, MCP server definition, and runtime
//! event is defined here with `serde` serialization so the Rust backend can
//! implement the matching Tauri commands without changing the UI layer.
//! When running standalone in a browser (`trunk serve`), settings persist in
//! `localStorage` and commands fall back cleanly to preview responses.

use std::cell::{Cell, OnceCell, RefCell};

use leptos::{
    prelude::{request_animation_frame, window},
    wasm_bindgen::{closure::Closure, JsCast, JsValue},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use web_sys::js_sys::{ArrayBuffer, Function, Promise, Reflect, Uint8Array, JSON};

const SETTINGS_STORAGE_KEY: &str = "null-agent.settings.v1";

thread_local! {
    static CACHED_CORE: OnceCell<Option<JsValue>> = const { OnceCell::new() };
    static CACHED_INVOKE: OnceCell<Option<Function>> = const { OnceCell::new() };
    static CACHED_EVENT: OnceCell<Option<JsValue>> = const { OnceCell::new() };
    static CACHED_WINDOW: OnceCell<Option<JsValue>> = const { OnceCell::new() };
    static CACHED_ON_MAC: OnceCell<bool> = const { OnceCell::new() };
}

/// Whether the interface is hosted inside the Tauri desktop shell.
pub fn is_tauri() -> bool {
    tauri_core().is_some()
}

/// Invokes a named Tauri command with JSON-serialized arguments.
pub async fn invoke<Arg, Out>(command: &str, args: &Arg) -> Result<Out, String>
where
    Arg: Serialize,
    Out: DeserializeOwned,
{
    let Some(core) = tauri_core() else {
        return Err("Desktop backend is not connected (running in browser preview).".into());
    };
    let invoke_fn = CACHED_INVOKE
        .with(|cell| {
            cell.get_or_init(|| {
                Reflect::get(&core, &"invoke".into())
                    .ok()
                    .and_then(|v| v.dyn_into::<Function>().ok())
            })
            .clone()
        })
        .ok_or_else(|| "Tauri invoke function is unavailable.".to_string())?;

    let payload_str =
        serde_json::to_string(args).map_err(|e| format!("Failed to serialize arguments: {e}"))?;
    let payload_js = JSON::parse(&payload_str)
        .map_err(|_| "Failed to convert arguments to JS value.".to_string())?;

    let result = invoke_fn
        .call2(&core, &command.into(), &payload_js)
        .map_err(js_error_text)?;
    let promise: Promise = result
        .dyn_into()
        .map_err(|_| "Tauri invoke did not return a Promise.".to_string())?;
    let resolved = wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map_err(js_error_text)?;

    // Fast path for commands returning raw JSON bytes via `tauri::ipc::Response`:
    // skips Tauri's JS JSON.parse + JSON.stringify + UTF-16 string copy entirely.
    if let Ok(ab) = resolved.clone().dyn_into::<ArrayBuffer>() {
        let bytes = Uint8Array::new(&ab).to_vec();
        return serde_json::from_slice(&bytes)
            .map_err(|e| format!("Invalid backend response: {e}"));
    }

    let out_str = JSON::stringify(&resolved)
        .ok()
        .and_then(|s| s.as_string())
        .unwrap_or_else(|| "null".to_string());
    serde_json::from_str(&out_str).map_err(|e| format!("Invalid backend response: {e}"))
}

/// Subscribes to a Tauri backend event channel (`__TAURI__.event.listen`).
/// Returns `true` if a listener was registered.
pub fn listen<F>(event_name: &str, mut on_event: F) -> bool
where
    F: FnMut(BackendEvent) + 'static,
{
    let Some(event_api) = tauri_event() else {
        return false;
    };
    let Some(listen_fn) = Reflect::get(&event_api, &"listen".into())
        .ok()
        .and_then(|v| v.dyn_into::<Function>().ok())
    else {
        return false;
    };

    let cb = Closure::<dyn FnMut(JsValue)>::new(move |envelope: JsValue| {
        if let Ok(payload) = Reflect::get(&envelope, &"payload".into()) {
            if let Ok(json_str) = JSON::stringify(&payload) {
                if let Some(raw) = json_str.as_string() {
                    if let Ok(parsed) = serde_json::from_str::<BackendEvent>(&raw) {
                        on_event(parsed);
                    }
                }
            }
        }
    });

    let _ = listen_fn.call2(&event_api, &event_name.into(), cb.as_ref().unchecked_ref());
    cb.forget();
    true
}

/// The page event a file drop on the desktop window becomes. Its detail is
/// `{ paths, x, y }`, with the place in page pixels.
pub const FILE_DROP: &str = "nil-file-drop";
/// The page event for files carried over the window, with `{ x, y }`, or with
/// nothing once they leave.
pub const FILE_HOVER: &str = "nil-file-hover";

/// Passes the desktop window's file drops on to the page. The window takes
/// files dropped on it itself, which keeps their real paths, so the page never
/// sees them as a drop of its own.
pub fn forward_file_drops() {
    let Some(event_api) = tauri_event() else {
        return;
    };
    let Some(listen_fn) = Reflect::get(&event_api, &"listen".into())
        .ok()
        .and_then(|v| v.dyn_into::<Function>().ok())
    else {
        return;
    };
    // The window reports places in device pixels
    let place = |payload: &JsValue| -> Option<(f64, f64)> {
        let at = Reflect::get(payload, &"position".into()).ok()?;
        let x = Reflect::get(&at, &"x".into()).ok()?.as_f64()?;
        let y = Reflect::get(&at, &"y".into()).ok()?.as_f64()?;
        let ratio = window().device_pixel_ratio().max(1.0);
        Some((x / ratio, y / ratio))
    };
    let tell = |name: &str, detail: &JsValue| {
        let init = web_sys::CustomEventInit::new();
        init.set_detail(detail);
        if let Ok(event) = web_sys::CustomEvent::new_with_event_init_dict(name, &init) {
            let _ = window().dispatch_event(&event);
        }
    };
    // Coalesce high-frequency drag-over events to at most one CustomEvent per frame
    let hover_pending = std::rc::Rc::new(Cell::new(false));
    let hover_detail = std::rc::Rc::new(RefCell::new(None::<JsValue>));

    for (source, dropped) in [
        ("tauri://drag-enter", false),
        ("tauri://drag-over", false),
        ("tauri://drag-drop", true),
        ("tauri://drag-leave", false),
    ] {
        let leaving = source.ends_with("leave");
        let is_over = source.ends_with("over");
        let hover_pending = hover_pending.clone();
        let hover_detail = hover_detail.clone();
        let cb = Closure::<dyn FnMut(JsValue)>::new(move |envelope: JsValue| {
            let payload = Reflect::get(&envelope, &"payload".into()).unwrap_or(JsValue::NULL);
            let detail = web_sys::js_sys::Object::new();
            if let Some((x, y)) = place(&payload).filter(|_| !leaving) {
                let _ = Reflect::set(&detail, &"x".into(), &x.into());
                let _ = Reflect::set(&detail, &"y".into(), &y.into());
            }
            if dropped {
                *hover_detail.borrow_mut() = None;
                let paths = Reflect::get(&payload, &"paths".into()).unwrap_or(JsValue::NULL);
                let _ = Reflect::set(&detail, &"paths".into(), &paths);
                tell(FILE_HOVER, &JsValue::NULL);
                tell(FILE_DROP, &detail);
            } else if leaving {
                *hover_detail.borrow_mut() = None;
                tell(FILE_HOVER, &JsValue::NULL);
            } else if is_over {
                *hover_detail.borrow_mut() = Some(detail.into());
                if !hover_pending.replace(true) {
                    let pending = hover_pending.clone();
                    let slot = hover_detail.clone();
                    request_animation_frame(move || {
                        pending.set(false);
                        if let Some(d) = slot.borrow_mut().take() {
                            let init = web_sys::CustomEventInit::new();
                            init.set_detail(&d);
                            if let Ok(event) =
                                web_sys::CustomEvent::new_with_event_init_dict(FILE_HOVER, &init)
                            {
                                let _ = window().dispatch_event(&event);
                            }
                        }
                    });
                }
            } else {
                tell(FILE_HOVER, &detail);
            }
        });
        let _ = listen_fn.call2(&event_api, &source.into(), cb.as_ref().unchecked_ref());
        cb.forget();
    }
}

fn tauri_core() -> Option<JsValue> {
    CACHED_CORE.with(|cell| {
        cell.get_or_init(|| {
            let tauri = Reflect::get(&window(), &"__TAURI__".into()).ok()?;
            if tauri.is_undefined() || tauri.is_null() {
                return None;
            }
            let core = Reflect::get(&tauri, &"core".into()).ok()?;
            (!core.is_undefined() && !core.is_null()).then_some(core)
        })
        .clone()
    })
}

/// The desktop window this interface is drawn in (`__TAURI__.window`).
fn tauri_window() -> Option<JsValue> {
    CACHED_WINDOW.with(|cell| {
        cell.get_or_init(|| {
            let tauri = Reflect::get(&window(), &"__TAURI__".into()).ok()?;
            let module = Reflect::get(&tauri, &"window".into()).ok()?;
            let current = Reflect::get(&module, &"getCurrentWindow".into())
                .ok()?
                .dyn_into::<Function>()
                .ok()?;
            current
                .call0(&module)
                .ok()
                .filter(|win| !win.is_undefined() && !win.is_null())
        })
        .clone()
    })
}

fn call_window(method: &str) -> Option<Promise> {
    let win = tauri_window()?;
    let call = Reflect::get(&win, &method.into())
        .ok()?
        .dyn_into::<Function>()
        .ok()?;
    call.call0(&win).ok()?.dyn_into().ok()
}

/// What the title bar's buttons ask of the desktop window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Minimize,
    ToggleMaximize,
    Close,
}

/// Asks the desktop window to minimize, maximize or restore, or close. Closing
/// goes through the usual close, so a window kept in the tray hides instead.
pub fn window_action(action: WindowAction) {
    let method = match action {
        WindowAction::Minimize => "minimize",
        WindowAction::ToggleMaximize => "toggleMaximize",
        WindowAction::Close => "close",
    };
    let _ = call_window(method);
}

/// Whether the desktop window fills the screen; never so in a browser.
pub async fn window_is_maximized() -> bool {
    let Some(promise) = call_window("isMaximized") else {
        return false;
    };
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

/// Whether this runs on a Mac, where the window keeps its own traffic lights.
pub fn on_mac() -> bool {
    CACHED_ON_MAC.with(|cell| {
        *cell.get_or_init(|| {
            window()
                .navigator()
                .user_agent()
                .is_ok_and(|agent| agent.contains("Mac"))
        })
    })
}

fn tauri_event() -> Option<JsValue> {
    CACHED_EVENT.with(|cell| {
        cell.get_or_init(|| {
            let tauri = Reflect::get(&window(), &"__TAURI__".into()).ok()?;
            if tauri.is_undefined() || tauri.is_null() {
                return None;
            }
            let event = Reflect::get(&tauri, &"event".into()).ok()?;
            (!event.is_undefined() && !event.is_null()).then_some(event)
        })
        .clone()
    })
}

fn js_error_text(value: JsValue) -> String {
    if let Some(s) = value.as_string() {
        return s;
    }
    if let Ok(msg) = Reflect::get(&value, &"message".into()) {
        if let Some(s) = msg.as_string() {
            return s;
        }
    }
    JSON::stringify(&value)
        .ok()
        .and_then(|s| s.as_string())
        .unwrap_or_else(|| "Unknown backend error".into())
}

// ---------- Settings Schema ----------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Anthropic,
    OpenAi,
    Google,
    #[default]
    OpenAiCompatible,
    /// OpenCode Go subscription: OpenAI-compatible chat completions.
    #[serde(rename = "opencode_go")]
    OpenCodeGo,
    /// The Claude Code program on this machine, signed in by itself.
    ClaudeCode,
    /// The Codex program on this machine, signed in by itself.
    Codex,
}

impl ProviderKind {
    /// Runs as a program on this machine, which signs in by itself, so it needs
    /// no key.
    pub fn is_program(self) -> bool {
        matches!(self, Self::ClaudeCode | Self::Codex)
    }
}

/// Provider ID of the built-in OpenCode Go entry.
pub const OPENCODE_GO_ID: &str = "opencode-go";
/// Provider ID of the built-in Claude Code entry.
pub const CLAUDE_CODE_ID: &str = "claude-code";
/// Provider ID of the built-in Codex entry.
pub const CODEX_ID: &str = "codex";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub api_key: String,
    pub base_url: String,
    pub enabled: bool,
}

impl ProviderConfig {
    pub fn is_configured(&self) -> bool {
        self.enabled && (self.kind.is_program() || !self.api_key.trim().is_empty())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalProtocol {
    #[default]
    Ollama,
    OpenAiCompatible,
}

pub const LOCAL_PROTOCOLS: [(&str, LocalProtocol); 2] = [
    ("Ollama", LocalProtocol::Ollama),
    ("OpenAI-compatible", LocalProtocol::OpenAiCompatible),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalServerConfig {
    pub protocol: LocalProtocol,
    pub base_url: String,
    pub api_key: String,
    pub auto_discover: bool,
    /// The most an Ollama model holds at once, sent with every request, since
    /// a model's full window can need more memory than the computer has.
    #[serde(default = "default_local_context")]
    pub context_tokens: u32,
}

/// What a local model holds unless set otherwise: enough for real work, and
/// within reach of most graphics cards.
pub const LOCAL_CONTEXT_DEFAULT: u32 = 32_768;

fn default_local_context() -> u32 {
    LOCAL_CONTEXT_DEFAULT
}

impl Default for LocalServerConfig {
    fn default() -> Self {
        Self {
            protocol: LocalProtocol::Ollama,
            base_url: "http://localhost:11434".into(),
            api_key: String::new(),
            auto_discover: true,
            context_tokens: LOCAL_CONTEXT_DEFAULT,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MakerBrand {
    Claude,
    OpenAi,
    Gemini,
    Meta,
    Qwen,
    #[default]
    Local,
}

pub const MAKER_BRANDS: [(&str, MakerBrand); 6] = [
    ("Local", MakerBrand::Local),
    ("Claude", MakerBrand::Claude),
    ("OpenAI", MakerBrand::OpenAi),
    ("Gemini", MakerBrand::Gemini),
    ("Meta", MakerBrand::Meta),
    ("Qwen", MakerBrand::Qwen),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomModelConfig {
    pub id: String,
    pub name: String,
    /// Provider name as shown in the model picker (e.g. "This machine", "OpenAI", "Custom").
    pub provider_name: String,
    pub maker: MakerBrand,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    Off,
    Low,
    #[default]
    Medium,
    High,
}

pub const REASONING_EFFORTS: [(&str, ReasoningEffort); 4] = [
    ("Off", ReasoningEffort::Off),
    ("Low", ReasoningEffort::Low),
    ("Medium", ReasoningEffort::Medium),
    ("High", ReasoningEffort::High),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseStyle {
    Focused,
    #[default]
    Balanced,
    Creative,
}

pub const RESPONSE_STYLES: [(&str, ResponseStyle); 3] = [
    ("Focused", ResponseStyle::Focused),
    ("Balanced", ResponseStyle::Balanced),
    ("Creative", ResponseStyle::Creative),
];

impl ResponseStyle {
    pub fn temperature(self) -> f32 {
        match self {
            ResponseStyle::Focused => 0.2,
            ResponseStyle::Balanced => 0.6,
            ResponseStyle::Creative => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellKind {
    #[default]
    System,
    PowerShell,
    Bash,
    Zsh,
}

pub const SHELL_KINDS: [(&str, ShellKind); 4] = [
    ("System default", ShellKind::System),
    ("PowerShell", ShellKind::PowerShell),
    ("Bash", ShellKind::Bash),
    ("Zsh", ShellKind::Zsh),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionDefaults {
    pub edit_freely: bool,
    pub run_freely: bool,
    pub web_freely: bool,
    pub external_freely: bool,
    pub workspace_only: bool,
    pub max_steps_per_turn: u32,
    pub command_timeout_secs: u32,
    pub allowed_commands: Vec<String>,
    pub blocked_commands: Vec<String>,
}

/// The fewest and most steps an agent may take before it checks in, and the
/// shortest and longest a command may run, in seconds. The settings fields
/// accept exactly these, and the agent holds to them.
pub const STEP_LIMITS: (u32, u32) = (1, 50);
pub const COMMAND_SECONDS: (u32, u32) = (5, 600);

impl Default for PermissionDefaults {
    fn default() -> Self {
        Self {
            edit_freely: false,
            run_freely: false,
            web_freely: true,
            external_freely: false,
            workspace_only: true,
            max_steps_per_turn: 25,
            command_timeout_secs: 120,
            allowed_commands: vec![
                "git status".into(),
                "git diff".into(),
                "cargo test".into(),
                "cargo check".into(),
            ],
            blocked_commands: vec!["rm -rf".into(), "sudo".into(), "format".into()],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    #[default]
    Stdio,
    HttpSse,
}

pub const MCP_TRANSPORTS: [(&str, McpTransport); 2] = [
    ("Stdio command", McpTransport::Stdio),
    ("HTTP / SSE", McpTransport::HttpSse),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    pub transport: McpTransport,
    pub command: String,
    pub args: String,
    pub url: String,
    pub env: String,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSearchProvider {
    #[default]
    Parallel,
    TinyFish,
    BuiltIn,
    Brave,
    Tavily,
    Searxng,
}

pub const WEB_SEARCH_PROVIDERS: [(&str, WebSearchProvider); 6] = [
    ("Parallel", WebSearchProvider::Parallel),
    ("TinyFish", WebSearchProvider::TinyFish),
    ("Built-in", WebSearchProvider::BuiltIn),
    ("Brave", WebSearchProvider::Brave),
    ("Tavily", WebSearchProvider::Tavily),
    ("SearXNG", WebSearchProvider::Searxng),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSearchConfig {
    pub provider: WebSearchProvider,
    pub api_key: String,
    pub base_url: String,
}

impl Default for WebSearchConfig {
    fn default() -> Self {
        Self {
            provider: WebSearchProvider::Parallel,
            api_key: String::new(),
            base_url: String::new(),
        }
    }
}

/// The speech service that writes down what is said into the composer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceProvider {
    /// The first one already set up: OpenAI, then Google, then the custom
    /// endpoint, then an OpenAI-compatible local server.
    #[default]
    Auto,
    OpenAi,
    Google,
    Custom,
    Local,
}

pub const VOICE_PROVIDERS: [(&str, VoiceProvider); 5] = [
    ("Automatic", VoiceProvider::Auto),
    ("OpenAI", VoiceProvider::OpenAi),
    ("Google", VoiceProvider::Google),
    ("Custom endpoint", VoiceProvider::Custom),
    ("Local server", VoiceProvider::Local),
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    pub provider: VoiceProvider,
    /// The speech model; empty means the service's usual one.
    pub model: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessagingProvider {
    #[default]
    Desktop,
    Slack,
    Discord,
    Telegram,
    Webhook,
}

pub const MESSAGING_PROVIDERS: [(&str, MessagingProvider); 5] = [
    ("Desktop", MessagingProvider::Desktop),
    ("Slack", MessagingProvider::Slack),
    ("Discord", MessagingProvider::Discord),
    ("Telegram", MessagingProvider::Telegram),
    ("Webhook", MessagingProvider::Webhook),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessagingConfig {
    pub provider: MessagingProvider,
    pub webhook_url: String,
    pub bot_token: String,
    pub chat_id: String,
}

impl Default for MessagingConfig {
    fn default() -> Self {
        Self {
            provider: MessagingProvider::Desktop,
            webhook_url: String::new(),
            bot_token: String::new(),
            chat_id: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubagentConfig {
    pub enabled: bool,
    pub max_concurrent: u32,
    /// Optional worker model ID; blank inherits the active chat/bot model.
    pub default_model: String,
    pub inherit_permissions: bool,
}

impl Default for SubagentConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_concurrent: 4,
            default_model: String::new(),
            inherit_permissions: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    /// Whether global memory is injected into every chat and every bot.
    pub global_memory_enabled: bool,
    /// Automatically extract global facts/preferences from ordinary chats.
    pub auto_remember_chats: bool,
    /// Automatically extract bot-specific facts from bot conversations.
    pub auto_remember_bots: bool,
    pub auto_work_log: bool,
    pub max_facts: u32,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            global_memory_enabled: true,
            auto_remember_chats: true,
            auto_remember_bots: true,
            auto_work_log: true,
            max_facts: 500,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleConfig {
    pub run_in_background: bool,
    pub catch_up_missed: bool,
    pub quiet_hours: bool,
    pub quiet_start: String,
    pub quiet_end: String,
    pub max_concurrent: u32,
}

impl Default for ScheduleConfig {
    fn default() -> Self {
        Self {
            run_in_background: true,
            catch_up_missed: false,
            quiet_hours: false,
            quiet_start: "22:00".into(),
            quiet_end: "08:00".into(),
            max_concurrent: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
}

pub const LOG_LEVELS: [(&str, LogLevel); 4] = [
    ("Error", LogLevel::Error),
    ("Warn", LogLevel::Warn),
    ("Info", LogLevel::Info),
    ("Debug", LogLevel::Debug),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsConfig {
    pub log_level: LogLevel,
    pub data_dir: String,
    /// Looks once a day for a newer release.
    #[serde(default = "looks_for_updates")]
    pub check_updates: bool,
}

fn looks_for_updates() -> bool {
    true
}

impl Default for DiagnosticsConfig {
    fn default() -> Self {
        Self {
            log_level: LogLevel::Info,
            data_dir: "~/.nil-agent".into(),
            check_updates: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusySendMode {
    /// Wait until the current turn finishes, then send next.
    #[default]
    Queue,
    /// Inject right after the active reasoning block, tool call, or step.
    Steer,
}

pub const BUSY_SEND_MODES: [(&str, BusySendMode); 2] = [
    ("Queue for next turn", BusySendMode::Queue),
    ("Steer after next step", BusySendMode::Steer),
];

/// Complete persisted application configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub user_name: String,
    pub global_instructions: String,
    pub send_on_enter: bool,
    pub busy_chat_mode: BusySendMode,
    pub stream_replies: bool,
    pub show_usage: bool,
    pub notifications_enabled: bool,
    pub notify_permissions: bool,
    pub notify_schedules: bool,
    pub notify_faults: bool,
    pub launch_at_login: bool,
    pub run_in_tray: bool,
    pub providers: Vec<ProviderConfig>,
    pub local_server: LocalServerConfig,
    pub custom_models: Vec<CustomModelConfig>,
    pub favorites: Vec<String>,
    /// Provider names in the order the model picker's rail shows them. Providers
    /// not listed follow in their natural order.
    pub provider_order: Vec<String>,
    /// Whether the welcome, which connects a first model, was finished or
    /// skipped.
    pub onboarded: bool,
    pub default_model: String,
    pub utility_model: String,
    pub reasoning: ReasoningEffort,
    pub response_style: ResponseStyle,
    /// The context window for models whose provider does not say how large
    /// theirs is. Models that do are in `model_windows`.
    pub max_context_tokens: u32,
    /// Each model's context window, in tokens, as its provider reported it when
    /// its models were last listed. Keyed by the model's id in the picker.
    pub model_windows: std::collections::BTreeMap<String, u32>,
    pub max_output_tokens: u32,
    pub default_workspace: String,
    pub allowed_folders: Vec<String>,
    pub ignored_patterns: Vec<String>,
    pub shell: ShellKind,
    pub permissions: PermissionDefaults,
    pub mcp_servers: Vec<McpServerConfig>,
    pub web_search: WebSearchConfig,
    pub messaging: MessagingConfig,
    pub voice: VoiceConfig,
    pub memory: MemoryConfig,
    pub schedules: ScheduleConfig,
    pub subagents: SubagentConfig,
    pub diagnostics: DiagnosticsConfig,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            user_name: String::new(),
            global_instructions: String::new(),
            send_on_enter: true,
            busy_chat_mode: BusySendMode::Queue,
            stream_replies: true,
            show_usage: true,
            notifications_enabled: true,
            notify_permissions: true,
            notify_schedules: true,
            notify_faults: true,
            launch_at_login: false,
            run_in_tray: true,
            providers: vec![
                ProviderConfig {
                    id: "anthropic".into(),
                    name: "Anthropic".into(),
                    kind: ProviderKind::Anthropic,
                    api_key: String::new(),
                    base_url: "https://api.anthropic.com".into(),
                    enabled: true,
                },
                ProviderConfig {
                    id: "openai".into(),
                    name: "OpenAI".into(),
                    kind: ProviderKind::OpenAi,
                    api_key: String::new(),
                    base_url: "https://api.openai.com/v1".into(),
                    enabled: true,
                },
                ProviderConfig {
                    id: "google".into(),
                    name: "Google".into(),
                    kind: ProviderKind::Google,
                    api_key: String::new(),
                    base_url: "https://generativelanguage.googleapis.com".into(),
                    enabled: true,
                },
                ProviderConfig {
                    id: OPENCODE_GO_ID.into(),
                    name: "OpenCode Go".into(),
                    kind: ProviderKind::OpenCodeGo,
                    api_key: String::new(),
                    base_url: "https://opencode.ai/inference/go".into(),
                    enabled: true,
                },
                ProviderConfig {
                    id: CLAUDE_CODE_ID.into(),
                    name: "Claude Code".into(),
                    kind: ProviderKind::ClaudeCode,
                    api_key: String::new(),
                    base_url: String::new(),
                    enabled: false,
                },
                ProviderConfig {
                    id: CODEX_ID.into(),
                    name: "Codex".into(),
                    kind: ProviderKind::Codex,
                    api_key: String::new(),
                    base_url: String::new(),
                    enabled: false,
                },
                ProviderConfig {
                    id: "custom".into(),
                    name: "Custom endpoint".into(),
                    kind: ProviderKind::OpenAiCompatible,
                    api_key: String::new(),
                    base_url: String::new(),
                    enabled: false,
                },
            ],
            local_server: LocalServerConfig::default(),
            custom_models: Vec::new(),
            favorites: vec!["qwen4-35b".into(), "claude-sonnet-5-5".into()],
            provider_order: Vec::new(),
            onboarded: false,
            default_model: "qwen4-35b".into(),
            utility_model: String::new(),
            reasoning: ReasoningEffort::Medium,
            response_style: ResponseStyle::Balanced,
            max_context_tokens: 256_000,
            model_windows: std::collections::BTreeMap::new(),
            max_output_tokens: 32_768,
            default_workspace: "~/projects".into(),
            allowed_folders: Vec::new(),
            ignored_patterns: vec![
                ".git".into(),
                "node_modules".into(),
                "target".into(),
                ".env".into(),
            ],
            shell: ShellKind::System,
            permissions: PermissionDefaults::default(),
            mcp_servers: Vec::new(),
            web_search: WebSearchConfig::default(),
            messaging: MessagingConfig::default(),
            voice: VoiceConfig::default(),
            memory: MemoryConfig::default(),
            schedules: ScheduleConfig::default(),
            subagents: SubagentConfig::default(),
            diagnostics: DiagnosticsConfig::default(),
        }
    }
}

/// Loads persisted settings from `localStorage`, falling back to defaults.
pub fn load_local_settings() -> AppSettings {
    window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|storage| storage.get_item(SETTINGS_STORAGE_KEY).ok().flatten())
        .and_then(|raw| serde_json::from_str::<AppSettings>(&raw).ok())
        .map(|mut settings| {
            settings.add_missing_providers();
            settings
        })
        .unwrap_or_default()
}

/// Saves settings to `localStorage`, and forwards them to the Tauri backend when connected.
pub fn save_local_settings(settings: &AppSettings) {
    if let Ok(raw) = serde_json::to_string(settings) {
        if let Some(storage) = window().local_storage().ok().flatten() {
            let _ = storage.set_item(SETTINGS_STORAGE_KEY, &raw);
        }
    }
    if is_tauri() {
        let snapshot = settings.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = invoke::<_, serde_json::Value>(
                commands::SAVE_SETTINGS,
                &serde_json::json!({ "settings": snapshot }),
            )
            .await;
        });
    }
}

impl AppSettings {
    /// How many tokens `model` can hold: what its provider reported, or the
    /// fallback for models whose provider does not say.
    pub fn context_window(&self, model: &str) -> u32 {
        self.model_windows
            .get(model)
            .copied()
            .filter(|tokens| *tokens > 0)
            .unwrap_or(self.max_context_tokens)
            .max(1)
    }


    /// Appends built-in providers added after these settings were saved (e.g. OpenCode Go),
    /// keeping the user's own entries and their order untouched.
    pub fn add_missing_providers(&mut self) {
        for provider in Self::default().providers {
            if !self.providers.iter().any(|p| p.id == provider.id) {
                let at = self
                    .providers
                    .iter()
                    .position(|p| p.id == "custom")
                    .unwrap_or(self.providers.len());
                self.providers.insert(at, provider);
            }
        }
    }
}

/// Exports settings as pretty JSON (redacting secret API keys by default).
pub fn export_settings_json(settings: &AppSettings, include_secrets: bool) -> String {
    let mut copy = settings.clone();
    if !include_secrets {
        for provider in &mut copy.providers {
            if !provider.api_key.is_empty() {
                provider.api_key.clear();
            }
        }
        copy.local_server.api_key.clear();
        copy.web_search.api_key.clear();
        copy.messaging.webhook_url.clear();
        copy.messaging.bot_token.clear();
    }
    serde_json::to_string_pretty(&copy).unwrap_or_else(|_| "{}".into())
}

/// Parses imported settings JSON, preserving existing secrets if the import omitted them.
pub fn import_settings_json(raw: &str, current: &AppSettings) -> Result<AppSettings, String> {
    let mut parsed: AppSettings =
        serde_json::from_str(raw).map_err(|e| format!("Could not read settings JSON: {e}"))?;
    parsed.add_missing_providers();
    for provider in &mut parsed.providers {
        if provider.api_key.is_empty() {
            if let Some(prev) = current.providers.iter().find(|p| p.id == provider.id) {
                provider.api_key = prev.api_key.clone();
            }
        }
    }
    if parsed.local_server.api_key.is_empty() {
        parsed.local_server.api_key = current.local_server.api_key.clone();
    }
    if parsed.web_search.api_key.is_empty() {
        parsed.web_search.api_key = current.web_search.api_key.clone();
    }
    if parsed.messaging.webhook_url.is_empty() {
        parsed.messaging.webhook_url = current.messaging.webhook_url.clone();
    }
    if parsed.messaging.bot_token.is_empty() {
        parsed.messaging.bot_token = current.messaging.bot_token.clone();
    }
    Ok(parsed)
}

// ---------- Runtime DTOs & Streaming Event Protocol ----------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageStats {
    pub model: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
    #[serde(default)]
    pub cached_tokens: u32,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionCheck {
    pub ok: bool,
    pub message: String,
    pub models: Vec<String>,
    pub latency_ms: Option<u64>,
    /// Display names for `models`, when the provider's list carries them (OpenCode Go).
    #[serde(default)]
    pub named_models: Vec<NamedModel>,
    /// Context windows the provider reported, keyed by the model's picker id.
    #[serde(default)]
    pub windows: std::collections::BTreeMap<String, u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedModel {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackgroundTaskDto {
    pub id: u32,
    pub routine_id: Option<u32>,
    pub label: String,
}

/// Events pushed from the Rust/Tauri backend to the reactive UI store.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BackendEvent {
    ThinkingChunk {
        session_id: u32,
        entry_id: u32,
        chunk: String,
        #[serde(default)]
        bot_id: Option<u32>,
    },
    ThinkingCompleted {
        session_id: u32,
        entry_id: u32,
        elapsed_ms: Option<u64>,
    },
    TokenChunk {
        session_id: u32,
        entry_id: u32,
        chunk: String,
        #[serde(default)]
        bot_id: Option<u32>,
    },
    ReplyCompleted {
        session_id: u32,
        entry_id: u32,
        text: String,
        bot_id: Option<u32>,
        usage: Option<UsageStats>,
        /// Text written before the model went on to use tools. The run carries
        /// on, so the chat is still working.
        #[serde(default)]
        interim: bool,
    },
    PlanUpdated {
        session_id: u32,
        steps: Vec<PlanStepDto>,
    },
    StepUpdated {
        session_id: u32,
        title: String,
        detail: String,
        working: bool,
        fault: bool,
        #[serde(default)]
        input: String,
        output: String,
        /// The tool that ran, such as `run_command` or `web_search`.
        #[serde(default)]
        tool: String,
    },
    FileChanged {
        session_id: u32,
        file: String,
        removed: Vec<String>,
        added: Vec<String>,
    },
    PermissionRequested {
        session_id: u32,
        request_id: String,
        bot_id: Option<u32>,
        question: String,
        command: Option<String>,
        edits: bool,
        runs: bool,
        web: bool,
        #[serde(default)]
        external: bool,
    },
    BotTyping {
        session_id: u32,
        bot_id: Option<u32>,
    },
    FactRemembered {
        session_id: u32,
        bot_id: Option<u32>,
        text: String,
        source: String,
    },
    RunFault {
        session_id: u32,
        message: String,
    },
    ScheduleStatus {
        routine_id: u32,
        last_run: String,
        last_error: Option<String>,
        next: String,
    },
    /// Authoritative schedule list pushed whenever a bot creates or toggles a routine via tool.
    RoutinesUpdated {
        routines: Vec<RoutineDto>,
    },
    /// Backend consumed a queued/steered chat message (either injected mid-run or started next turn).
    QueuedConsumed {
        session_id: u32,
        queue_id: u32,
        steered: bool,
    },
    /// Bot interrupted an ongoing turn or background task to handle a direct user message.
    BotInterrupted {
        session_id: u32,
        paused_task: Option<String>,
    },
    /// Authoritative list of queued background tasks (schedules/handoffs) waiting behind user turns.
    BackgroundQueueUpdated {
        session_id: u32,
        tasks: Vec<BackgroundTaskDto>,
    },
    /// Another bot handed work off into this bot's conversation.
    HandoffReceived {
        session_id: u32,
        from_bot: u32,
        to_bot: u32,
        message: String,
    },
    /// Backend updated a session's auto-generated title, workspace, or usage stats.
    SessionUpdated {
        session_id: u32,
        title: Option<String>,
        workspace: Option<String>,
        usage: Option<UsageStats>,
    },
    /// Backend marked a user message as read or added a bot reaction.
    MessageUpdated {
        session_id: u32,
        entry_id: u32,
        read: Option<bool>,
        add_reaction: Option<ReactionDto>,
    },
    /// A task-scoped subagent was spawned by the active session.
    SubagentSpawned {
        session_id: u32,
        subagent_id: String,
        role: String,
        prompt: String,
        model: String,
    },
    /// Progress or tool-step update from a running subagent.
    SubagentUpdated {
        session_id: u32,
        subagent_id: String,
        state: String,
        detail: String,
        step: Option<StepDto>,
    },
    /// Direct message exchanged with a subagent.
    SubagentMessage {
        session_id: u32,
        subagent_id: String,
        from_user: bool,
        text: String,
    },
    /// Subagent completed or failed its task.
    SubagentFinished {
        session_id: u32,
        subagent_id: String,
        summary: String,
        failed: bool,
    },
    /// Transient global status or error toast from the backend.
    Notice {
        message: String,
        #[serde(default)]
        fault: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlanStepDto {
    pub title: String,
    pub state: String,
}

// ---------- Full State Hydration DTOs ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BootstrapState {
    pub settings: AppSettings,
    pub bots: Vec<BotDto>,
    pub sessions: Vec<SessionDto>,
    pub routines: Vec<RoutineDto>,
    pub facts: Vec<FactDto>,
    pub log: Vec<WorkDto>,
    pub skills: Vec<SkillDto>,
    pub primary_bot: Option<u32>,
    /// The backend's id counter when this was read. The interface starts its
    /// own above it, and above every id here, so that the two never hand out
    /// an id already in use.
    pub next_id: u32,
    /// Sessions with an active backend run at bootstrap time so a reloaded UI
    /// restores their working state and Stop controls immediately.
    #[serde(default)]
    pub active_sessions: Vec<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BotDto {
    pub id: u32,
    pub name: String,
    pub job: String,
    pub instructions: String,
    pub workspace: String,
    pub color: Option<String>,
    pub session: u32,
    pub model: String,
    pub edit_freely: bool,
    pub run_freely: bool,
    pub web_freely: bool,
    pub skill_enabled: Vec<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubagentMessageDto {
    pub from_user: bool,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubagentDto {
    pub id: String,
    pub role: String,
    pub prompt: String,
    pub model: String,
    pub state: String,
    pub detail: String,
    #[serde(default)]
    pub steps: Vec<StepDto>,
    #[serde(default)]
    pub messages: Vec<SubagentMessageDto>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionDto {
    pub id: u32,
    pub bot: Option<u32>,
    pub group_name: Option<String>,
    pub group_members: Vec<u32>,
    pub title: String,
    pub workspace: String,
    pub when: String,
    #[serde(default)]
    pub updated_at: Option<i64>,
    pub files: Vec<String>,
    pub entries: Vec<EntryDto>,
    pub plan: Vec<PlanStepDto>,
    #[serde(default)]
    pub subagents: Vec<SubagentDto>,
    pub fault: Option<String>,
    pub usage: Option<UsageStats>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub category: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StepDto {
    pub title: String,
    pub detail: String,
    pub state: String,
    #[serde(default)]
    pub input: String,
    pub output: String,
    /// The tool that ran, such as `run_command` or `web_search`.
    #[serde(default)]
    pub tool: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReactionDto {
    pub emoji: String,
    pub by: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntryKindDto {
    Said {
        text: String,
        files: Vec<String>,
    },
    Reply {
        text: String,
    },
    Thinking {
        text: String,
        elapsed_ms: Option<u64>,
    },
    Steps {
        steps: Vec<StepDto>,
    },
    Change {
        file: String,
        removed: Vec<String>,
        added: Vec<String>,
        #[serde(default)]
        reverted: bool,
    },
    Subagent {
        subagent_id: String,
        role: String,
    },
    Ask {
        request_id: String,
        question: String,
        command: Option<String>,
        edits: bool,
        runs: bool,
        web: bool,
        answer: Option<String>,
    },
    Handoff {
        from: u32,
    },
    Routine {
        name: String,
    },
    Note {
        text: String,
    },
    Remembered {
        fact_id: u32,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntryDto {
    pub id: u32,
    pub body: EntryKindDto,
    pub at: Option<String>,
    pub read: bool,
    pub from: Option<u32>,
    #[serde(default)]
    pub reactions: Vec<ReactionDto>,
    pub reply_to: Option<u32>,
    pub edited: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoutineDto {
    pub id: u32,
    pub bot: u32,
    pub name: String,
    pub when: String,
    pub cron: String,
    pub about: String,
    pub next: String,
    pub on: bool,
    pub ran_in: Option<u32>,
    pub last_run: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FactDto {
    pub id: u32,
    pub text: String,
    pub source: String,
    pub bot: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkDto {
    pub bot: u32,
    pub day: String,
    pub at: String,
    pub what: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkillDto {
    pub id: String,
    pub name: String,
    pub about: String,
    pub on: bool,
}

/// Standard Tauri command names expected when implementing the backend.
#[allow(dead_code)]
pub mod commands {
    pub const BOOTSTRAP: &str = "bootstrap";
    pub const LOAD_SETTINGS: &str = "load_settings";
    pub const SAVE_SETTINGS: &str = "save_settings";
    pub const TEST_PROVIDER: &str = "test_provider";
    pub const DISCOVER_LOCAL_MODELS: &str = "discover_local_models";
    pub const TEST_MCP_SERVER: &str = "test_mcp_server";
    pub const TEST_MESSAGING: &str = "test_messaging";
    pub const PICK_FOLDER: &str = "pick_folder";
    pub const PICK_FILES: &str = "pick_files";
    pub const TRANSCRIBE: &str = "transcribe";
    pub const SET_ZOOM: &str = "set_zoom";
    pub const CHECK_UPDATE: &str = "check_update";
    pub const OPEN_RELEASE: &str = "open_release";
    pub const OPEN_LINK: &str = "open_link";
    pub const SAVE_ATTACHMENT: &str = "save_attachment";
    pub const READ_IMAGE: &str = "read_image";
    pub const OPEN_DATA_DIR: &str = "open_data_dir";
    pub const OPEN_FILE: &str = "open_file";

    pub const CREATE_CHAT: &str = "create_chat";
    pub const RENAME_CHAT: &str = "rename_chat";
    pub const BRANCH_CHAT: &str = "branch_chat";
    pub const SET_CHAT_WORKSPACE: &str = "set_chat_workspace";
    pub const PIN_CHAT: &str = "pin_chat";
    pub const SET_CHAT_CATEGORY: &str = "set_chat_category";
    pub const DELETE_CHAT: &str = "delete_chat";
    pub const CLEAR_CHATS: &str = "clear_chats";

    pub const SEND_MESSAGE: &str = "send_message";
    pub const QUEUE_MESSAGE: &str = "queue_message";
    pub const STEER_MESSAGE: &str = "steer_message";
    pub const CANCEL_QUEUED_MESSAGE: &str = "cancel_queued_message";
    pub const DISMISS_BACKGROUND_TASK: &str = "dismiss_background_task";
    pub const STOP_RUN: &str = "stop_run";
    pub const RETRY_RUN: &str = "retry_run";
    pub const REGENERATE_REPLY: &str = "regenerate_reply";
    pub const EDIT_MESSAGE: &str = "edit_message";
    pub const DELETE_MESSAGE: &str = "delete_message";
    pub const REACT_MESSAGE: &str = "react_message";
    pub const ANSWER_PERMISSION: &str = "answer_permission";
    pub const COMPACT_SESSION: &str = "compact_session";
    pub const REVERT_CHANGE: &str = "revert_change";
    pub const MESSAGE_SUBAGENT: &str = "message_subagent";
    pub const STOP_SUBAGENT: &str = "stop_subagent";

    pub const CREATE_BOT: &str = "create_bot";
    pub const UPDATE_BOT: &str = "update_bot";
    pub const DELETE_BOT: &str = "delete_bot";
    pub const SET_PRIMARY_BOT: &str = "set_primary_bot";

    pub const CREATE_GROUP: &str = "create_group";
    pub const UPDATE_GROUP: &str = "update_group";
    pub const DELETE_GROUP: &str = "delete_group";

    pub const CREATE_SCHEDULE: &str = "create_schedule";
    pub const UPDATE_SCHEDULE: &str = "update_schedule";
    pub const TOGGLE_SCHEDULE: &str = "toggle_schedule";
    pub const DELETE_SCHEDULE: &str = "delete_schedule";
    pub const RUN_SCHEDULE: &str = "run_schedule";

    pub const TOGGLE_SKILL: &str = "toggle_skill";

    pub const REMEMBER_FACT: &str = "remember_fact";
    pub const CORRECT_FACT: &str = "correct_fact";
    pub const SET_FACT_SCOPE: &str = "set_fact_scope";
    pub const FORGET_FACT: &str = "forget_fact";
    pub const CLEAR_FACTS: &str = "clear_facts";

    pub const BACKEND_EVENT_CHANNEL: &str = "nil-agent://event";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_redacted_export() {
        let mut settings = AppSettings::default();
        settings.user_name = "Ada".into();
        settings.providers[0].api_key = "sk-ant-secret".into();
        settings.local_server.api_key = "local-secret".into();

        let exported = export_settings_json(&settings, false);
        assert!(!exported.contains("sk-ant-secret"));
        assert!(!exported.contains("local-secret"));

        let imported = import_settings_json(&exported, &settings).expect("valid settings JSON");
        assert_eq!(imported.user_name, "Ada");
        // Preserves existing local secrets when redacted export is re-imported
        assert_eq!(imported.providers[0].api_key, "sk-ant-secret");
        assert_eq!(imported.local_server.api_key, "local-secret");
    }

    #[test]
    fn backend_event_deserializes() {
        let raw = r#"{"type":"run_fault","session_id":14,"message":"Connection refused"}"#;
        let event: BackendEvent = serde_json::from_str(raw).expect("valid event");
        match event {
            BackendEvent::RunFault {
                session_id,
                message,
            } => {
                assert_eq!(session_id, 14);
                assert_eq!(message, "Connection refused");
            }
            _ => panic!("wrong variant"),
        }
    }
}
