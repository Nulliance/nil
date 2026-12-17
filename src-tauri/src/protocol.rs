//! Wire-compatible protocol types shared with the Leptos frontend (`ui/src/backend.rs`).
//! Every struct, enum tag, and field name matches the frontend's JSON contract exactly.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub const BACKEND_EVENT_CHANNEL: &str = "nil-agent://event";

// ---------- Settings Schema ----------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Anthropic,
    OpenAi,
    Google,
    #[default]
    OpenAiCompatible,
    /// OpenCode Go subscription (https://opencode.ai/docs/go/): OpenAI-compatible chat
    /// completions plus a required `x-opencode-session` header.
    #[serde(rename = "opencode_go")]
    OpenCodeGo,
    /// The Claude Code program on this machine, signed in by itself. `base_url`
    /// holds its path when it is not found on its own.
    ClaudeCode,
    /// The Codex program on this machine, signed in by itself. `base_url` holds
    /// its path when it is not found on its own.
    Codex,
}

impl ProviderKind {
    /// Runs as a program on this machine, which signs in by itself.
    pub fn is_program(self) -> bool {
        matches!(self, Self::ClaudeCode | Self::Codex)
    }
}

/// Provider ID of the built-in OpenCode Go entry.
pub const OPENCODE_GO_ID: &str = "opencode-go";
/// Go base URL from https://opencode.ai/docs/console/harnesses ("Base URLs").
pub const OPENCODE_GO_BASE_URL: &str = "https://opencode.ai/inference/go";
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalProtocol {
    #[default]
    Ollama,
    OpenAiCompatible,
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomModelConfig {
    pub id: String,
    pub name: String,
    pub provider_name: String,
    pub maker: MakerBrand,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    Off,
    Low,
    #[default]
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseStyle {
    Focused,
    #[default]
    Balanced,
    Creative,
}

impl ResponseStyle {
    pub fn temperature(self) -> f32 {
        match self {
            ResponseStyle::Focused => 0.2,
            ResponseStyle::Balanced => 0.6,
            ResponseStyle::Creative => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellKind {
    #[default]
    System,
    PowerShell,
    Bash,
    Zsh,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    #[default]
    Stdio,
    HttpSse,
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    pub provider: VoiceProvider,
    /// The speech model; empty means the service's usual one.
    pub model: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessagingProvider {
    #[default]
    Desktop,
    Slack,
    Discord,
    Telegram,
    Webhook,
}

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
    pub global_memory_enabled: bool,
    pub auto_remember_chats: bool,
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
#[serde(default)]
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiagnosticsConfig {
    pub log_level: LogLevel,
    pub data_dir: String,
    /// Looks once a day for a newer release.
    pub check_updates: bool,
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
    #[default]
    Queue,
    Steer,
}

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
                    base_url: OPENCODE_GO_BASE_URL.into(),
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
            default_workspace: default_user_workspace(),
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

fn default_user_workspace() -> String {
    std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "~/projects".into())
}

// ---------- Runtime DTOs & Events ----------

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
    QueuedConsumed {
        session_id: u32,
        queue_id: u32,
        steered: bool,
    },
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
    SessionUpdated {
        session_id: u32,
        title: Option<String>,
        workspace: Option<String>,
        usage: Option<UsageStats>,
    },
    MessageUpdated {
        session_id: u32,
        entry_id: u32,
        read: Option<bool>,
        add_reaction: Option<ReactionDto>,
    },
    SubagentSpawned {
        session_id: u32,
        subagent_id: String,
        role: String,
        prompt: String,
        model: String,
    },
    SubagentUpdated {
        session_id: u32,
        subagent_id: String,
        state: String,
        detail: String,
        step: Option<StepDto>,
    },
    SubagentMessage {
        session_id: u32,
        subagent_id: String,
        from_user: bool,
        text: String,
    },
    SubagentFinished {
        session_id: u32,
        subagent_id: String,
        summary: String,
        failed: bool,
    },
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
    /// Unix epoch seconds of the most recent activity in this session.
    #[serde(default)]
    pub updated_at: Option<i64>,
    pub files: Vec<String>,
    /// Disk saves, UI snapshots and branched chats share unchanged history.
    /// Arc::make_mut isolates later edits; serde still reads/writes plain entries.
    pub entries: Vec<Arc<EntryDto>>,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_and_events_roundtrip_json() {
        let state = BootstrapState::default();
        let raw = serde_json::to_string(&state).expect("serialize bootstrap");
        let back: BootstrapState = serde_json::from_str(&raw).expect("deserialize bootstrap");
        assert_eq!(back.settings.default_model, state.settings.default_model);

        let ev = BackendEvent::TokenChunk {
            session_id: 1,
            entry_id: 42,
            chunk: "hello".into(),
            bot_id: Some(2),
        };
        let ev_json = serde_json::to_string(&ev).expect("serialize event");
        assert!(ev_json.contains(r#""type":"token_chunk""#));
        assert!(ev_json.contains(r#""bot_id":2"#));
    }
}
