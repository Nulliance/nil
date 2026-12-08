//! Full application settings: appearance, providers & API keys, local model
//! server, model & generation defaults, workspace & shell, permissions &
//! safety guardrails, MCP servers & tools, memory & schedule automation, and
//! diagnostics / backup / reset.

use leptos::prelude::*;

use super::{
    cards::{ModelPanel, PageHead, PermissionsPanel, Setting},
    layout::Layout,
    store::Store,
    Frame, View,
};
use crate::{
    backend::{
        self, commands, AppSettings, CustomModelConfig, MakerBrand, McpServerConfig, McpTransport,
        MessagingProvider, ProviderConfig, ProviderKind, WebSearchProvider, BUSY_SEND_MODES,
        LOCAL_PROTOCOLS, LOG_LEVELS, MAKER_BRANDS, MCP_TRANSPORTS, MESSAGING_PROVIDERS,
        REASONING_EFFORTS, RESPONSE_STYLES, SHELL_KINDS, WEB_SEARCH_PROVIDERS,
    },
    components::{
        choices, icon_choices, Button, Chip, Glyph, Panel, Size, State, Status, Switch, TextField,
        Tone,
    },
    theme::{Appearance, SKIN_CHOICES, THEME_CHOICES},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    General,
    Providers,
    Models,
    Workspace,
    Permissions,
    Tools,
    Automation,
    System,
}

const TABS: [(&str, Glyph, SettingsTab); 8] = [
    ("General", Glyph::Settings, SettingsTab::General),
    ("Providers", Glyph::Key, SettingsTab::Providers),
    ("Models", Glyph::Machine, SettingsTab::Models),
    ("Workspace", Glyph::Folder, SettingsTab::Workspace),
    ("Permissions", Glyph::Shield, SettingsTab::Permissions),
    ("Tools & MCP", Glyph::Plug, SettingsTab::Tools),
    ("Automation", Glyph::Clock, SettingsTab::Automation),
    ("Data & System", Glyph::Terminal, SettingsTab::System),
];

/// Bidirectional helper: creates a field signal kept in sync with `store.settings`.
pub(super) fn bind_string(
    settings: RwSignal<AppSettings>,
    get: fn(&AppSettings) -> String,
    set: fn(&mut AppSettings, String),
) -> RwSignal<String> {
    let sig = RwSignal::new(settings.with_untracked(get));
    Effect::new(move |_| {
        let external = settings.with(get);
        if sig.get_untracked() != external {
            sig.set(external);
        }
    });
    Effect::new(move |_| {
        let val = sig.get();
        if settings.with_untracked(get) != val {
            settings.update(|s| set(s, val));
        }
    });
    sig
}

pub(super) fn bind_bool(
    settings: RwSignal<AppSettings>,
    get: fn(&AppSettings) -> bool,
    set: fn(&mut AppSettings, bool),
) -> RwSignal<bool> {
    let sig = RwSignal::new(settings.with_untracked(get));
    Effect::new(move |_| {
        let external = settings.with(get);
        if sig.get_untracked() != external {
            sig.set(external);
        }
    });
    Effect::new(move |_| {
        let val = sig.get();
        if settings.with_untracked(get) != val {
            settings.update(|s| set(s, val));
        }
    });
    sig
}

pub(super) fn bind_copy<T>(
    settings: RwSignal<AppSettings>,
    get: fn(&AppSettings) -> T,
    set: fn(&mut AppSettings, T),
) -> RwSignal<T>
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    let sig = RwSignal::new(settings.with_untracked(get));
    Effect::new(move |_| {
        let external = settings.with(get);
        if sig.get_untracked() != external {
            sig.set(external);
        }
    });
    Effect::new(move |_| {
        let val = sig.get();
        if settings.with_untracked(get) != val {
            settings.update(|s| set(s, val));
        }
    });
    sig
}

fn bind_u32_text(
    settings: RwSignal<AppSettings>,
    get: fn(&AppSettings) -> u32,
    set: fn(&mut AppSettings, u32),
    min: u32,
    max: u32,
) -> (RwSignal<String>, Signal<Option<String>>) {
    let sig = RwSignal::new(settings.with_untracked(get).to_string());
    Effect::new(move |_| {
        let external = settings.with(get).to_string();
        if sig.get_untracked().trim() != external {
            sig.set(external);
        }
    });
    Effect::new(move |_| {
        let raw = sig.get();
        if let Ok(parsed) = raw.trim().parse::<u32>() {
            if (min..=max).contains(&parsed) && settings.with_untracked(get) != parsed {
                settings.update(|s| set(s, parsed));
            }
        }
    });
    let error = Signal::derive(move || {
        let raw = sig.get();
        match raw.trim().parse::<u32>() {
            Ok(v) if (min..=max).contains(&v) => None,
            _ => Some(format!("Enter a whole number between {min} and {max}.")),
        }
    });
    (sig, error)
}

#[component]
pub fn Settings(store: Store, frame: Frame, appearance: Appearance) -> impl IntoView {
    let tab = frame.settings_tab;
    let subtitle = Signal::derive(move || match tab.get() {
        SettingsTab::General => "Looks, composer behavior, profile and notifications",
        SettingsTab::Providers => "Cloud API keys and your local model server",
        SettingsTab::Models => "Default models, reasoning depth and custom entries",
        SettingsTab::Workspace => "Default project folder, allowed paths and shell",
        SettingsTab::Permissions => "What chats and new bots may do without asking",
        SettingsTab::Tools => "MCP tool servers and web search backends",
        SettingsTab::Automation => "How memory is kept and when schedules run",
        SettingsTab::System => "Backend status, logs, export and reset",
    }
    .to_string());

    view! {
        <div class="page">
            <PageHead
                title=Signal::stored("Settings".to_string())
                subtitle=subtitle
            />
            <div class="choice-row" role="tablist" aria-label="Settings sections">
                {icon_choices(&TABS, tab)}
            </div>
            {move || match tab.get() {
                SettingsTab::General => {
                    view! { <GeneralSection store=store appearance=appearance /> }.into_any()
                }
                SettingsTab::Providers => view! { <ProvidersSection store=store /> }.into_any(),
                SettingsTab::Models => view! { <ModelsSection store=store /> }.into_any(),
                SettingsTab::Workspace => view! { <WorkspaceSection store=store /> }.into_any(),
                SettingsTab::Permissions => view! { <PermissionsSection store=store /> }.into_any(),
                SettingsTab::Tools => view! { <ToolsSection store=store frame=frame /> }.into_any(),
                SettingsTab::Automation => {
                    view! { <AutomationSection store=store frame=frame /> }.into_any()
                }
                SettingsTab::System => {
                    view! { <SystemSection store=store frame=frame /> }.into_any()
                }
            }}
        </div>
    }
}

// ---------- 1. General ----------

#[component]
fn GeneralSection(store: Store, appearance: Appearance) -> impl IntoView {
    let layout = expect_context::<Layout>();
    let reset_sidebars = Callback::new(move |()| layout.reset());
    let sidebars_default = Signal::derive(move || layout.is_default());
    let sidebars_note = Signal::derive(move || {
        if layout.is_default() {
            "Sidebars at default width".to_string()
        } else {
            format!(
                "Left {:.0}px · Right {:.0}px",
                layout.rail.get(),
                layout.side.get()
            )
        }
    });

    let user_name = bind_string(
        store.settings,
        |s| s.user_name.clone(),
        |s, v| s.user_name = v,
    );
    let global_instructions = bind_string(
        store.settings,
        |s| s.global_instructions.clone(),
        |s, v| s.global_instructions = v,
    );
    let send_on_enter = bind_bool(
        store.settings,
        |s| s.send_on_enter,
        |s, v| s.send_on_enter = v,
    );
    let busy_chat_mode = bind_copy(
        store.settings,
        |s| s.busy_chat_mode,
        |s, v| s.busy_chat_mode = v,
    );
    let stream_replies = bind_bool(
        store.settings,
        |s| s.stream_replies,
        |s, v| s.stream_replies = v,
    );
    let show_usage = bind_bool(
        store.settings,
        |s| s.show_usage,
        |s, v| s.show_usage = v,
    );
    let notifications = bind_bool(
        store.settings,
        |s| s.notifications_enabled,
        |s, v| s.notifications_enabled = v,
    );
    let notify_permissions = bind_bool(
        store.settings,
        |s| s.notify_permissions,
        |s, v| s.notify_permissions = v,
    );
    let notify_schedules = bind_bool(
        store.settings,
        |s| s.notify_schedules,
        |s, v| s.notify_schedules = v,
    );
    let notify_faults = bind_bool(
        store.settings,
        |s| s.notify_faults,
        |s, v| s.notify_faults = v,
    );
    let launch_at_login = bind_bool(
        store.settings,
        |s| s.launch_at_login,
        |s, v| s.launch_at_login = v,
    );
    let run_in_tray = bind_bool(
        store.settings,
        |s| s.run_in_tray,
        |s, v| s.run_in_tray = v,
    );
    let notify_blocked = Signal::derive(move || {
        (!notifications.get()).then(|| "Desktop notifications are off".to_string())
    });

    view! {
        <div class="cards cards--wide">
            <Panel
                title="Appearance"
                footer=move || view! {
                    <span class="panel__foot-note">{move || sidebars_note.get()}</span>
                    <Button
                        label="Reset sidebars"
                        size=Size::Small
                        disabled=sidebars_default
                        on_press=reset_sidebars
                    />
                }
            >
                <div class="choice-row" role="group" aria-label="Mode">
                    {icon_choices(&THEME_CHOICES, appearance.theme)}
                </div>
                <p>"System follows your computer."</p>
                <div class="choice-row choice-row--next" role="group" aria-label="Skin">
                    {icon_choices(&SKIN_CHOICES, appearance.skin)}
                </div>
                <p>"The skin sets color, shape and type. Modern uses neutral surfaces, hairline borders and no light strips."</p>
            </Panel>

            <Panel title="Interface & composer" subtitle="How conversations feel">
                <Setting label="Send on Enter" on=send_on_enter />
                <p class="card__note">
                    {move || {
                        if send_on_enter.get() {
                            "Enter sends; Shift+Enter inserts a new line."
                        } else {
                            "Ctrl+Enter (or Cmd+Enter) sends; Enter inserts a new line."
                        }
                    }}
                </p>
                <Setting label="Stream chat replies" on=stream_replies />
                <Setting label="Show token usage and timing" on=show_usage />
                <div class="field choice-row--next">
                    <span class="field__label">"When sending while a chat is working"</span>
                    <div class="choice-row" role="group" aria-label="Busy chat behavior">
                        {choices(&BUSY_SEND_MODES, busy_chat_mode)}
                    </div>
                    <p class="field__note">
                        "Queued messages can always be switched to steer mid-run. Bots immediately interrupt ongoing work to answer direct messages."
                    </p>
                </div>
            </Panel>

            <Panel title="Profile & global instructions" subtitle="Shared across chats and bots">
                <div class="form">
                    <TextField
                        label="Your name"
                        value=user_name
                        placeholder="How bots should address you"
                        clearable=true
                    />
                    <TextField
                        label="Global instructions"
                        value=global_instructions
                        multiline=true
                        placeholder="Prefer concise answers, idiomatic Rust, and run tests before finishing."
                        hint="Appended to every chat and bot system prompt."
                    />
                </div>
            </Panel>

            <Panel title="Notifications & desktop" subtitle="Staying out of your way until needed">
                <Setting label="Desktop notifications" on=notifications />
                <Setting label="Permission requests" on=notify_permissions blocked=notify_blocked />
                <Setting label="Completed schedules" on=notify_schedules blocked=notify_blocked />
                <Setting label="Connection or run faults" on=notify_faults blocked=notify_blocked />
                <Setting label="Launch Nil Agent at login" on=launch_at_login />
                <Setting label="Keep running in system tray" on=run_in_tray />
            </Panel>
        </div>
    }
}

// ---------- 2. Providers ----------

#[component]
fn ProvidersSection(store: Store) -> impl IntoView {
    let protocol = bind_copy(
        store.settings,
        |s| s.local_server.protocol,
        |s, v| s.local_server.protocol = v,
    );
    let local_url = bind_string(
        store.settings,
        |s| s.local_server.base_url.clone(),
        |s, v| s.local_server.base_url = v,
    );
    let local_key = bind_string(
        store.settings,
        |s| s.local_server.api_key.clone(),
        |s, v| s.local_server.api_key = v,
    );
    let auto_discover = bind_bool(
        store.settings,
        |s| s.local_server.auto_discover,
        |s, v| s.local_server.auto_discover = v,
    );

    let local_url_error = Signal::derive(move || {
        local_url.with(|u| {
            let u = u.trim();
            (!u.is_empty() && !u.starts_with("http://") && !u.starts_with("https://"))
                .then(|| "Start the address with http:// or https://".to_string())
        })
    });

    let local_check = Memo::new(move |_| store.check_status("local"));
    let local_state = Signal::derive(move || {
        if let Some(check) = local_check.get() {
            check.state
        } else if store.server_unreached() {
            State::Fault
        } else {
            State::Idle
        }
    });
    let local_label = Signal::derive(move || {
        if let Some(check) = local_check.get() {
            check.message
        } else if store.server_unreached() {
            "Local server unreachable".to_string()
        } else if store.backend_connected.get() {
            "Not checked yet".to_string()
        } else {
            "Ready for desktop backend".to_string()
        }
    });
    let test_local = Callback::new(move |()| store.test_local_server());

    let provider_ids = Memo::new(move |_| {
        store
            .settings
            .with(|s| s.providers.iter().map(|p| p.id.clone()).collect::<Vec<_>>())
    });

    view! {
        <div class="cards cards--wide">
            <Panel
                title="Local model server"
                subtitle="Runs on this machine, works offline"
                fault=Signal::derive(move || local_state.get() == State::Fault)
                working=Signal::derive(move || local_state.get() == State::Working)
                footer=move || view! {
                    <Status state=local_state label=local_label />
                    <Button
                        label="Test & refresh models"
                        size=Size::Small
                        icon=Glyph::Refresh
                        on_press=test_local
                    />
                }
            >
                <div class="form">
                    <div class="field">
                        <span class="field__label">"Protocol"</span>
                        <div class="choice-row" role="group" aria-label="Local server protocol">
                            {choices(&LOCAL_PROTOCOLS, protocol)}
                        </div>
                    </div>
                    <TextField
                        label="Base URL"
                        value=local_url
                        placeholder="http://localhost:11434"
                        error=local_url_error
                        mono=true
                        clearable=true
                    />
                    <TextField
                        label="API key (optional)"
                        value=local_key
                        placeholder="Leave blank unless your server requires a bearer token"
                        icon=Glyph::Key
                        secret=true
                        mono=true
                        clearable=true
                    />
                    <Setting label="Discover local models on startup" on=auto_discover />
                    <Show when=move || !store.discovered_local_models.with(Vec::is_empty)>
                        <div class="files">
                            <For
                                each=move || store.discovered_local_models.get()
                                key=|m| m.clone()
                                let:model_id
                            >
                                <Chip label=model_id icon=Glyph::Machine />
                            </For>
                        </div>
                    </Show>
                </div>
            </Panel>

            <For each=move || provider_ids.get() key=|id| id.clone() let:provider_id>
                <ProviderCard store=store provider_id=provider_id />
            </For>
        </div>
        <p class="group__more">
            "API keys are stored securely on this machine and are sent only to their chosen provider."
        </p>
    }
}

#[component]
fn ProviderCard(store: Store, provider_id: String) -> impl IntoView {
    let initial = store
        .settings
        .with_untracked(|s| s.providers.iter().find(|p| p.id == provider_id).cloned())
        .unwrap_or(ProviderConfig {
            id: provider_id.clone(),
            name: provider_id.clone(),
            kind: ProviderKind::OpenAiCompatible,
            api_key: String::new(),
            base_url: String::new(),
            enabled: false,
        });

    let id_for_sync = provider_id.clone();
    let enabled = RwSignal::new(initial.enabled);
    let api_key = RwSignal::new(initial.api_key.clone());
    let base_url = RwSignal::new(initial.base_url.clone());

    // Keep fields synchronized on reset/import
    {
        let id = id_for_sync.clone();
        Effect::new(move |_| {
            if let Some(p) = store
                .settings
                .with(|s| s.providers.iter().find(|p| p.id == id).cloned())
            {
                if enabled.get_untracked() != p.enabled {
                    enabled.set(p.enabled);
                }
                if api_key.get_untracked() != p.api_key {
                    api_key.set(p.api_key);
                }
                if base_url.get_untracked() != p.base_url {
                    base_url.set(p.base_url);
                }
            }
        });
    }
    // Persist edits back into store.settings
    {
        let id = id_for_sync.clone();
        Effect::new(move |_| {
            let en = enabled.get();
            let key = api_key.get();
            let url = base_url.get();
            store.settings.update(|s| {
                if let Some(p) = s.providers.iter_mut().find(|p| p.id == id) {
                    if p.enabled != en || p.api_key != key || p.base_url != url {
                        p.enabled = en;
                        p.api_key = key;
                        p.base_url = url;
                    }
                }
            });
        });
    }

    let check_id = provider_id.clone();
    let check = Memo::new(move |_| store.check_status(&check_id));
    let state = Signal::derive(move || {
        if let Some(c) = check.get() {
            c.state
        } else {
            State::Idle
        }
    });
    let status_label = Signal::derive(move || {
        if let Some(c) = check.get() {
            c.message
        } else if !enabled.get() {
            "Disabled".to_string()
        } else if api_key.with(|k| k.trim().is_empty()) {
            "Not configured".to_string()
        } else {
            "Key saved".to_string()
        }
    });

    let url_error = Signal::derive(move || {
        base_url.with(|u| {
            let u = u.trim();
            (!u.is_empty() && !u.starts_with("http://") && !u.starts_with("https://"))
                .then(|| "Start the URL with http:// or https://".to_string())
        })
    });

    let key_placeholder = match initial.kind {
        ProviderKind::Anthropic => "sk-ant-…",
        ProviderKind::OpenAi => "sk-…",
        ProviderKind::Google => "AIza…",
        ProviderKind::OpenAiCompatible => "Bearer token or API key",
        ProviderKind::OpenCodeGo => "OpenCode API key",
    };
    let url_placeholder = match initial.kind {
        ProviderKind::Anthropic => "https://api.anthropic.com",
        ProviderKind::OpenAi => "https://api.openai.com/v1",
        ProviderKind::Google => "https://generativelanguage.googleapis.com",
        ProviderKind::OpenAiCompatible => "https://openrouter.ai/api/v1",
        ProviderKind::OpenCodeGo => "https://opencode.ai/inference/go",
    };
    let subtitle = match initial.kind {
        ProviderKind::Anthropic => "Claude models",
        ProviderKind::OpenAi => "GPT models",
        ProviderKind::Google => "Gemini models",
        ProviderKind::OpenAiCompatible => "OpenAI-compatible proxy or gateway",
        ProviderKind::OpenCodeGo => "Open coding models on a monthly plan",
    };

    let test_id = provider_id.clone();
    let test = Callback::new(move |()| store.test_provider(test_id.clone()));
    let clear_key = Callback::new(move |()| api_key.set(String::new()));
    let has_key = Signal::derive(move || !api_key.with(|k| k.trim().is_empty()));
    let name = initial.name.clone();
    let switch_label = format!("Enable {}", initial.name);

    view! {
        <Panel
            title=name
            subtitle=subtitle
            working=Signal::derive(move || state.get() == State::Working)
            fault=Signal::derive(move || state.get() == State::Fault)
            actions=move || view! { <Switch label=switch_label.clone() on=enabled /> }
            footer=move || view! {
                <Status state=state label=status_label />
                <Show when=move || has_key.get()>
                    <Button label="Clear key" tone=Tone::Quiet size=Size::Small on_press=clear_key />
                </Show>
                <Button
                    label="Test connection"
                    size=Size::Small
                    disabled=Signal::derive(move || !enabled.get() || !has_key.get())
                    on_press=test
                />
            }
        >
            <div class="form">
                <TextField
                    label="API key"
                    value=api_key
                    placeholder=key_placeholder
                    icon=Glyph::Key
                    secret=true
                    mono=true
                    disabled=false
                />
                <TextField
                    label="Base URL"
                    value=base_url
                    placeholder=url_placeholder
                    error=url_error
                    mono=true
                    clearable=true
                />
            </div>
        </Panel>
    }
}

// ---------- 3. Models & Generation ----------

#[component]
fn ModelsSection(store: Store) -> impl IntoView {
    let utility_model = bind_string(
        store.settings,
        |s| s.utility_model.clone(),
        |s, v| s.utility_model = v,
    );
    let reasoning = bind_copy(
        store.settings,
        |s| s.reasoning,
        |s, v| s.reasoning = v,
    );
    let response_style = bind_copy(
        store.settings,
        |s| s.response_style,
        |s, v| s.response_style = v,
    );
    let (max_context, context_err) = bind_u32_text(
        store.settings,
        |s| s.max_context_tokens,
        |s, v| s.max_context_tokens = v,
        4_096,
        2_000_000,
    );
    let (max_output, output_err) = bind_u32_text(
        store.settings,
        |s| s.max_output_tokens,
        |s, v| s.max_output_tokens = v,
        512,
        1_048_576,
    );

    // Inline form for adding a custom model ID
    let adding = RwSignal::new(false);
    let new_id = RwSignal::new(String::new());
    let new_name = RwSignal::new(String::new());
    let new_provider = RwSignal::new("This machine".to_string());
    let new_maker = RwSignal::new(MakerBrand::Local);
    let can_add = Signal::derive(move || !new_id.with(|v| v.trim().is_empty()));
    let save_custom = Callback::new(move |()| {
        let id = new_id.get_untracked().trim().to_string();
        if id.is_empty() {
            return;
        }
        let name = {
            let n = new_name.get_untracked();
            if n.trim().is_empty() {
                id.clone()
            } else {
                n.trim().to_string()
            }
        };
        let provider_name = {
            let p = new_provider.get_untracked();
            if p.trim().is_empty() {
                "Custom endpoint".to_string()
            } else {
                p.trim().to_string()
            }
        };
        let maker = new_maker.get_untracked();
        store.settings.update(|s| {
            if !s.custom_models.iter().any(|m| m.id == id) {
                s.custom_models.push(CustomModelConfig {
                    id,
                    name,
                    provider_name,
                    maker,
                });
            }
        });
        new_id.set(String::new());
        new_name.set(String::new());
        adding.set(false);
    });

    let custom_models = Memo::new(move |_| store.settings.with(|s| s.custom_models.clone()));

    view! {
        <div class="cards cards--wide">
            <ModelPanel choice=store.model_choice(None) />

            <Panel
                title="Utility model"
                subtitle="Used for chat titles and extracting durable facts at compaction"
            >
                <div class="form">
                    <TextField
                        label="Model ID (optional)"
                        value=utility_model
                        placeholder="Leave blank to follow the active model"
                        hint="Pick a fast, inexpensive model ID such as claude-haiku-5-5 or gemini-3.5-flash-lite."
                        mono=true
                        clearable=true
                    />
                </div>
            </Panel>

            <Panel title="Reasoning & style" subtitle="Default generation parameters">
                <div class="form">
                    <div class="field">
                        <span class="field__label">"Reasoning effort"</span>
                        <div class="choice-row" role="group" aria-label="Reasoning effort">
                            {choices(&REASONING_EFFORTS, reasoning)}
                        </div>
                        <p class="field__note">"Higher effort gives models more room to think on multi-step tasks."</p>
                    </div>
                    <div class="field">
                        <span class="field__label">"Response style"</span>
                        <div class="choice-row" role="group" aria-label="Response style">
                            {choices(&RESPONSE_STYLES, response_style)}
                        </div>
                        <p class="field__note">
                            {move || format!("Temperature {:.1}", response_style.get().temperature())}
                        </p>
                    </div>
                </div>
            </Panel>

            <Panel title="Token limits" subtitle="Context budget per request">
                <div class="form">
                    <TextField
                        label="Max context tokens"
                        value=max_context
                        error=context_err
                        mono=true
                        hint="Auto-compacts around 80% of this budget. Frontier models support 1M+; 256K avoids long-context surcharges."
                    />
                    <TextField
                        label="Max output tokens"
                        value=max_output
                        error=output_err
                        mono=true
                        hint="Includes reasoning/thinking tokens plus the reply. Modern models support 64K–128K+; 32K fits every provider."
                    />
                    <div class="field">
                        <span class="field__label">"Presets"</span>
                        <div class="choice-row" role="group" aria-label="Token limit presets">
                            {[
                                ("Local · 32K / 8K", 32_768u32, 8_192u32),
                                ("Standard · 256K / 32K", 256_000, 32_768),
                                ("Long · 400K / 64K", 400_000, 65_536),
                                ("Frontier · 1M / 128K", 1_000_000, 128_000),
                            ]
                            .into_iter()
                            .map(|(label, ctx, out)| {
                                let tone = Signal::derive(move || {
                                    let active = store.settings.with(|s| {
                                        s.max_context_tokens == ctx && s.max_output_tokens == out
                                    });
                                    if active { Tone::Secondary } else { Tone::Quiet }
                                });
                                view! {
                                    <Button
                                        label=label
                                        size=Size::Small
                                        tone=tone
                                        on_press=Callback::new(move |()| {
                                            store.settings.update(|s| {
                                                s.max_context_tokens = ctx;
                                                s.max_output_tokens = out;
                                            });
                                        })
                                    />
                                }
                            })
                            .collect_view()}
                        </div>
                    </div>
                </div>
            </Panel>
        </div>

        <Panel
            title="Custom models"
            subtitle="Add local, fine-tuned, or proxy model IDs to the picker"
            actions=move || view! {
                <Show when=move || !adding.get()>
                    <Button
                        label="Add model"
                        size=Size::Small
                        icon=Glyph::Plus
                        on_press=Callback::new(move |()| adding.set(true))
                    />
                </Show>
            }
        >
            <Show when=move || adding.get()>
                <div class="form settings-subform">
                    <TextField
                        label="Model ID"
                        value=new_id
                        placeholder="llama3.3:70b or anthropic/claude-sonnet"
                        mono=true
                        autofocus=true
                    />
                    <TextField
                        label="Display name"
                        value=new_name
                        placeholder="Llama 3.3 70B"
                    />
                    <TextField
                        label="Provider tab"
                        value=new_provider
                        placeholder="This machine, OpenAI, Custom endpoint…"
                    />
                    <div class="field">
                        <span class="field__label">"Icon"</span>
                        <div class="choice-row" role="group" aria-label="Model maker">
                            {choices(&MAKER_BRANDS, new_maker)}
                        </div>
                    </div>
                    <div class="fact__actions">
                        <Button
                            label="Cancel"
                            tone=Tone::Quiet
                            size=Size::Small
                            on_press=Callback::new(move |()| adding.set(false))
                        />
                        <Button
                            label="Save model"
                            tone=Tone::Primary
                            size=Size::Small
                            disabled=Signal::derive(move || !can_add.get())
                            on_press=save_custom
                        />
                    </div>
                </div>
            </Show>

            <Show
                when=move || !custom_models.with(Vec::is_empty)
                fallback=move || view! {
                    <p>"No custom models added yet. Any model you add appears immediately in every model picker."</p>
                }
            >
                <ul class="facts">
                    <For each=move || custom_models.get() key=|m| m.id.clone() let:model>
                        {
                            let remove_id = model.id.clone();
                            let remove = Callback::new(move |()| {
                                store.settings.update(|s| {
                                    s.custom_models.retain(|m| m.id != remove_id);
                                });
                            });
                            view! {
                                <li class="fact">
                                    <div class="fact__text">
                                        <p>{model.name}</p>
                                        <span>{format!("{} · {}", model.id, model.provider_name)}</span>
                                    </div>
                                    <div class="fact__actions">
                                        <Button label="Remove" tone=Tone::Quiet size=Size::Small on_press=remove />
                                    </div>
                                </li>
                            }
                        }
                    </For>
                </ul>
            </Show>
        </Panel>
    }
}

// ---------- 4. Workspace & Paths ----------

#[component]
fn WorkspaceSection(store: Store) -> impl IntoView {
    let default_ws = bind_string(
        store.settings,
        |s| s.default_workspace.clone(),
        |s, v| s.default_workspace = v,
    );
    let shell = bind_copy(store.settings, |s| s.shell, |s, v| s.shell = v);

    let ws_error = Signal::derive(move || {
        default_ws
            .with(|w| w.trim().is_empty())
            .then(|| "Choose a default folder for new chats.".to_string())
    });

    let browse_default = Callback::new(move |()| {
        store.pick_folder_into(Callback::new(move |path| default_ws.set(path)));
    });

    // Additional allowed folders
    let new_folder = RwSignal::new(String::new());
    let add_folder = Callback::new(move |()| {
        let path = new_folder.get_untracked().trim().to_string();
        if path.is_empty() {
            return;
        }
        store.settings.update(|s| {
            if !s.allowed_folders.contains(&path) {
                s.allowed_folders.push(path);
            }
        });
        new_folder.set(String::new());
    });
    let browse_extra = Callback::new(move |()| {
        store.pick_folder_into(Callback::new(move |path| new_folder.set(path)));
    });

    // Ignored patterns
    let new_pattern = RwSignal::new(String::new());
    let add_pattern = Callback::new(move |()| {
        let pat = new_pattern.get_untracked().trim().to_string();
        if pat.is_empty() {
            return;
        }
        store.settings.update(|s| {
            if !s.ignored_patterns.contains(&pat) {
                s.ignored_patterns.push(pat);
            }
        });
        new_pattern.set(String::new());
    });

    let folders = Memo::new(move |_| store.settings.with(|s| s.allowed_folders.clone()));
    let patterns = Memo::new(move |_| store.settings.with(|s| s.ignored_patterns.clone()));

    view! {
        <div class="cards cards--wide">
            <Panel
                title="Default workspace"
                subtitle="Where new chats and bots start"
                footer=move || view! {
                    <span class="panel__foot-note">
                        {move || if store.backend_connected.get() { "Folder dialog ready" } else { "Type any path" }}
                    </span>
                    <Button
                        label="Browse…"
                        size=Size::Small
                        icon=Glyph::Folder
                        disabled=Signal::derive(move || !store.backend_connected.get())
                        on_press=browse_default
                    />
                }
            >
                <div class="form">
                    <TextField
                        label="Folder path"
                        value=default_ws
                        placeholder="~/projects/my-app"
                        icon=Glyph::Folder
                        error=ws_error
                        mono=true
                        clearable=true
                    />
                    <p>"Individual chats and bots can still override this with their own workspace."</p>
                </div>
            </Panel>

            <Panel title="Terminal shell" subtitle="Used when running commands">
                <div class="choice-row" role="group" aria-label="Shell">
                    {choices(&SHELL_KINDS, shell)}
                </div>
                <p>"System default uses PowerShell on Windows and your login shell on macOS and Linux."</p>
            </Panel>

            <Panel title="Additional allowed folders" subtitle="Extra paths agents may read outside the active workspace">
                <div class="form">
                    <div class="files">
                        <For each=move || folders.get() key=|p| p.clone() let:path>
                            {
                                let remove_path = path.clone();
                                view! {
                                    <Chip
                                        label=path
                                        icon=Glyph::Folder
                                        on_remove=Callback::new(move |()| {
                                            store.settings.update(|s| {
                                                s.allowed_folders.retain(|p| p != &remove_path);
                                            });
                                        })
                                    />
                                }
                            }
                        </For>
                    </div>
                    <div class="inline-add">
                        <TextField
                            label="Add folder"
                            hide_label=true
                            value=new_folder
                            placeholder="~/notes or D:/datasets"
                            icon=Glyph::Folder
                            mono=true
                        />
                        <Show when=move || store.backend_connected.get()>
                            <Button label="Browse" tone=Tone::Quiet size=Size::Small on_press=browse_extra />
                        </Show>
                        <Button
                            label="Add"
                            size=Size::Small
                            disabled=Signal::derive(move || new_folder.with(|v| v.trim().is_empty()))
                            on_press=add_folder
                        />
                    </div>
                </div>
            </Panel>

            <Panel title="Ignored paths" subtitle="Skipped during search and file indexing">
                <div class="form">
                    <div class="files">
                        <For each=move || patterns.get() key=|p| p.clone() let:pattern>
                            {
                                let remove_pat = pattern.clone();
                                view! {
                                    <Chip
                                        label=pattern
                                        icon=Glyph::File
                                        on_remove=Callback::new(move |()| {
                                            store.settings.update(|s| {
                                                s.ignored_patterns.retain(|p| p != &remove_pat);
                                            });
                                        })
                                    />
                                }
                            }
                        </For>
                    </div>
                    <div class="inline-add">
                        <TextField
                            label="Add pattern"
                            hide_label=true
                            value=new_pattern
                            placeholder="*.pem or dist/"
                            mono=true
                        />
                        <Button
                            label="Add"
                            size=Size::Small
                            disabled=Signal::derive(move || new_pattern.with(|v| v.trim().is_empty()))
                            on_press=add_pattern
                        />
                    </div>
                </div>
            </Panel>
        </div>
    }
}

// ---------- 5. Permissions & Safety ----------

#[component]
fn PermissionsSection(store: Store) -> impl IntoView {
    let external_freely = bind_bool(
        store.settings,
        |s| s.permissions.external_freely,
        |s, v| s.permissions.external_freely = v,
    );
    let workspace_only = bind_bool(
        store.settings,
        |s| s.permissions.workspace_only,
        |s, v| s.permissions.workspace_only = v,
    );
    let (max_steps, steps_err) = bind_u32_text(
        store.settings,
        |s| s.permissions.max_steps_per_turn,
        |s, v| s.permissions.max_steps_per_turn = v,
        1,
        200,
    );
    let (timeout_secs, timeout_err) = bind_u32_text(
        store.settings,
        |s| s.permissions.command_timeout_secs,
        |s, v| s.permissions.command_timeout_secs = v,
        5,
        3600,
    );

    let new_allowed = RwSignal::new(String::new());
    let add_allowed = Callback::new(move |()| {
        let cmd = new_allowed.get_untracked().trim().to_string();
        if cmd.is_empty() {
            return;
        }
        store.settings.update(|s| {
            if !s.permissions.allowed_commands.contains(&cmd) {
                s.permissions.allowed_commands.push(cmd);
            }
        });
        new_allowed.set(String::new());
    });

    let new_blocked = RwSignal::new(String::new());
    let add_blocked = Callback::new(move |()| {
        let cmd = new_blocked.get_untracked().trim().to_string();
        if cmd.is_empty() {
            return;
        }
        store.settings.update(|s| {
            if !s.permissions.blocked_commands.contains(&cmd) {
                s.permissions.blocked_commands.push(cmd);
            }
        });
        new_blocked.set(String::new());
    });

    let allowed = Memo::new(move |_| store.settings.with(|s| s.permissions.allowed_commands.clone()));
    let blocked = Memo::new(move |_| store.settings.with(|s| s.permissions.blocked_commands.clone()));

    view! {
        <div class="cards cards--wide">
            <PermissionsPanel
                edit=store.chat_access.edit_freely
                run=store.chat_access.run_freely
                web=store.chat_access.web_freely
            />

            <Panel title="Safety guardrails" subtitle="Hard boundaries enforced by the runtime">
                <div class="form">
                    <Setting label="Send external messages without asking" on=external_freely />
                    <Setting label="Keep file edits inside allowed folders" on=workspace_only />
                    <TextField
                        label="Max tool steps per turn"
                        value=max_steps
                        error=steps_err
                        mono=true
                        hint="Pauses and checks in with you if a task takes more steps than this."
                    />
                    <TextField
                        label="Command timeout (seconds)"
                        value=timeout_secs
                        error=timeout_err
                        mono=true
                    />
                </div>
            </Panel>

            <Panel
                title="Always-allowed commands"
                subtitle="Safe command prefixes that never prompt"
            >
                <div class="form">
                    <div class="files">
                        <For each=move || allowed.get() key=|c| c.clone() let:cmd>
                            {
                                let remove_cmd = cmd.clone();
                                view! {
                                    <Chip
                                        label=cmd
                                        icon=Glyph::Terminal
                                        on_remove=Callback::new(move |()| {
                                            store.settings.update(|s| {
                                                s.permissions
                                                    .allowed_commands
                                                    .retain(|c| c != &remove_cmd);
                                            });
                                        })
                                    />
                                }
                            }
                        </For>
                    </div>
                    <div class="inline-add">
                        <TextField
                            label="Allow command prefix"
                            hide_label=true
                            value=new_allowed
                            placeholder="npm test or pytest"
                            icon=Glyph::Terminal
                            mono=true
                        />
                        <Button
                            label="Add"
                            size=Size::Small
                            disabled=Signal::derive(move || new_allowed.with(|v| v.trim().is_empty()))
                            on_press=add_allowed
                        />
                    </div>
                </div>
            </Panel>

            <Panel
                title="Blocked commands"
                subtitle="Patterns that always require explicit approval or are refused"
            >
                <div class="form">
                    <div class="files">
                        <For each=move || blocked.get() key=|c| c.clone() let:cmd>
                            {
                                let remove_cmd = cmd.clone();
                                view! {
                                    <Chip
                                        label=cmd
                                        icon=Glyph::Shield
                                        on_remove=Callback::new(move |()| {
                                            store.settings.update(|s| {
                                                s.permissions
                                                    .blocked_commands
                                                    .retain(|c| c != &remove_cmd);
                                            });
                                        })
                                    />
                                }
                            }
                        </For>
                    </div>
                    <div class="inline-add">
                        <TextField
                            label="Block command pattern"
                            hide_label=true
                            value=new_blocked
                            placeholder="git push --force"
                            icon=Glyph::Shield
                            mono=true
                        />
                        <Button
                            label="Add"
                            size=Size::Small
                            disabled=Signal::derive(move || new_blocked.with(|v| v.trim().is_empty()))
                            on_press=add_blocked
                        />
                    </div>
                </div>
            </Panel>
        </div>
        <p class="group__more">
            "Permissions here are what chats use, and what new bots start with."
        </p>
    }
}

// ---------- 6. Tools & MCP ----------

#[component]
fn ToolsSection(store: Store, frame: Frame) -> impl IntoView {
    let search_provider = bind_copy(
        store.settings,
        |s| s.web_search.provider,
        |s, v| s.web_search.provider = v,
    );
    let search_key = bind_string(
        store.settings,
        |s| s.web_search.api_key.clone(),
        |s, v| s.web_search.api_key = v,
    );
    let search_url = bind_string(
        store.settings,
        |s| s.web_search.base_url.clone(),
        |s, v| s.web_search.base_url = v,
    );
    let msg_provider = bind_copy(
        store.settings,
        |s| s.messaging.provider,
        |s, v| s.messaging.provider = v,
    );
    let msg_webhook = bind_string(
        store.settings,
        |s| s.messaging.webhook_url.clone(),
        |s, v| s.messaging.webhook_url = v,
    );
    let msg_bot_token = bind_string(
        store.settings,
        |s| s.messaging.bot_token.clone(),
        |s, v| s.messaging.bot_token = v,
    );
    let msg_chat_id = bind_string(
        store.settings,
        |s| s.messaging.chat_id.clone(),
        |s, v| s.messaging.chat_id = v,
    );
    let msg_check = Memo::new(move |_| store.check_status("messaging"));
    let msg_state = Signal::derive(move || msg_check.get().map_or(State::Idle, |c| c.state));
    let msg_label = Signal::derive(move || {
        msg_check
            .get()
            .map(|c| c.message)
            .unwrap_or_else(|| "Ready".to_string())
    });
    let test_msg = Callback::new(move |()| store.test_messaging());

    let adding_mcp = RwSignal::new(false);
    let mcp_name = RwSignal::new(String::new());
    let mcp_transport = RwSignal::new(McpTransport::Stdio);
    let mcp_command = RwSignal::new(String::new());
    let mcp_args = RwSignal::new(String::new());
    let mcp_url = RwSignal::new(String::new());
    let mcp_env = RwSignal::new(String::new());

    let mcp_incomplete = Signal::derive(move || {
        let no_name = mcp_name.with(|v| v.trim().is_empty());
        let no_target = match mcp_transport.get() {
            McpTransport::Stdio => mcp_command.with(|v| v.trim().is_empty()),
            McpTransport::HttpSse => mcp_url.with(|v| v.trim().is_empty()),
        };
        no_name || no_target
    });

    let save_mcp = Callback::new(move |()| {
        let name = mcp_name.get_untracked().trim().to_string();
        if name.is_empty() {
            return;
        }
        let id = name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        let server = McpServerConfig {
            id: format!("{id}-{}", store.settings.with_untracked(|s| s.mcp_servers.len() + 1)),
            name,
            transport: mcp_transport.get_untracked(),
            command: mcp_command.get_untracked().trim().to_string(),
            args: mcp_args.get_untracked().trim().to_string(),
            url: mcp_url.get_untracked().trim().to_string(),
            env: mcp_env.get_untracked().trim().to_string(),
            enabled: true,
        };
        store.settings.update(|s| s.mcp_servers.push(server));
        mcp_name.set(String::new());
        mcp_command.set(String::new());
        mcp_args.set(String::new());
        mcp_url.set(String::new());
        mcp_env.set(String::new());
        adding_mcp.set(false);
    });

    let server_ids = Memo::new(move |_| {
        store
            .settings
            .with(|s| s.mcp_servers.iter().map(|m| m.id.clone()).collect::<Vec<_>>())
    });
    let open_skills = Callback::new(move |()| frame.go(View::Skills));

    view! {
        <Panel
            title="MCP servers"
            subtitle="Connect external tools via the Model Context Protocol"
            actions=move || view! {
                <Show when=move || !adding_mcp.get()>
                    <Button
                        label="Add server"
                        size=Size::Small
                        icon=Glyph::Plus
                        on_press=Callback::new(move |()| adding_mcp.set(true))
                    />
                </Show>
            }
        >
            <Show when=move || adding_mcp.get()>
                <div class="form settings-subform">
                    <TextField
                        label="Name"
                        value=mcp_name
                        placeholder="GitHub, Postgres, Linear…"
                        autofocus=true
                    />
                    <div class="field">
                        <span class="field__label">"Transport"</span>
                        <div class="choice-row" role="group" aria-label="MCP transport">
                            {choices(&MCP_TRANSPORTS, mcp_transport)}
                        </div>
                    </div>
                    {move || match mcp_transport.get() {
                        McpTransport::Stdio => view! {
                            <TextField
                                label="Command"
                                value=mcp_command
                                placeholder="npx or uvx"
                                mono=true
                            />
                            <TextField
                                label="Arguments"
                                value=mcp_args
                                placeholder="-y @modelcontextprotocol/server-github"
                                mono=true
                            />
                            <TextField
                                label="Environment variables"
                                value=mcp_env
                                multiline=true
                                mono=true
                                placeholder="GITHUB_TOKEN=ghp_…"
                                hint="One KEY=VALUE pair per line."
                            />
                        }
                        .into_any(),
                        McpTransport::HttpSse => view! {
                            <TextField
                                label="Endpoint URL"
                                value=mcp_url
                                placeholder="https://mcp.example.com/sse"
                                mono=true
                            />
                            <TextField
                                label="Headers or env (optional)"
                                value=mcp_env
                                multiline=true
                                mono=true
                                placeholder="AUTHORIZATION=Bearer …"
                            />
                        }
                        .into_any(),
                    }}
                    <div class="fact__actions">
                        <Button
                            label="Cancel"
                            tone=Tone::Quiet
                            size=Size::Small
                            on_press=Callback::new(move |()| adding_mcp.set(false))
                        />
                        <Button
                            label="Add MCP server"
                            tone=Tone::Primary
                            size=Size::Small
                            disabled=mcp_incomplete
                            on_press=save_mcp
                        />
                    </div>
                </div>
            </Show>

            <Show
                when=move || !server_ids.with(Vec::is_empty)
                fallback=move || view! {
                    <p>"No MCP servers configured yet. Add one to give chats and bots external tools."</p>
                }
            >
                <div class="mcp-list">
                    <For each=move || server_ids.get() key=|id| id.clone() let:id>
                        <McpServerRow store=store server_id=id />
                    </For>
                </div>
            </Show>
        </Panel>

        <div class="cards cards--wide">
            <Panel title="Web search" subtitle="Search provider used by the Web search capability">
                <div class="form">
                    <div class="choice-row" role="group" aria-label="Web search provider">
                        {choices(&WEB_SEARCH_PROVIDERS, search_provider)}
                    </div>
                    {move || match search_provider.get() {
                        WebSearchProvider::Parallel => view! {
                            <p>"Free keyless web search and page extraction via Parallel — no API key required."</p>
                            <TextField
                                label="Parallel API key (optional)"
                                value=search_key
                                placeholder="Leave blank for free keyless Parallel, or add a key for higher rate limits"
                                icon=Glyph::Key
                                secret=true
                                mono=true
                                clearable=true
                            />
                        }
                        .into_any(),
                        WebSearchProvider::TinyFish => view! {
                            <TextField
                                label="TinyFish API key"
                                value=search_key
                                placeholder="Enter your TinyFish API key"
                                hint="Free daily tier at agent.tinyfish.ai/api-keys (powers TinySearch & TinyFetch)."
                                icon=Glyph::Key
                                secret=true
                                mono=true
                                clearable=true
                            />
                        }
                        .into_any(),
                        WebSearchProvider::BuiltIn => view! {
                            <p>"Uses the built-in DuckDuckGo instant lookup without requiring an external key."</p>
                        }
                        .into_any(),
                        WebSearchProvider::Brave | WebSearchProvider::Tavily => view! {
                            <TextField
                                label="API key"
                                value=search_key
                                placeholder="Enter search API key"
                                icon=Glyph::Key
                                secret=true
                                mono=true
                                clearable=true
                            />
                        }
                        .into_any(),
                        WebSearchProvider::Searxng => view! {
                            <TextField
                                label="SearXNG instance URL"
                                value=search_url
                                placeholder="http://localhost:8080"
                                mono=true
                                clearable=true
                            />
                        }
                        .into_any(),
                    }}
                </div>
            </Panel>

            <Panel
                title="Messaging & updates"
                subtitle="Delivery target used by the Messages capability"
                working=Signal::derive(move || msg_state.get() == State::Working)
                fault=Signal::derive(move || msg_state.get() == State::Fault)
                footer=move || view! {
                    <Status state=msg_state label=msg_label />
                    <Button label="Send test" size=Size::Small on_press=test_msg />
                }
            >
                <div class="form">
                    <div class="choice-row" role="group" aria-label="Messaging channel">
                        {choices(&MESSAGING_PROVIDERS, msg_provider)}
                    </div>
                    {move || match msg_provider.get() {
                        MessagingProvider::Desktop => view! {
                            <p>"Sends native OS desktop notifications without requiring external keys."</p>
                        }
                        .into_any(),
                        MessagingProvider::Slack => view! {
                            <TextField
                                label="Slack Incoming Webhook URL"
                                value=msg_webhook
                                placeholder="https://hooks.slack.com/services/…"
                                icon=Glyph::Key
                                secret=true
                                mono=true
                                clearable=true
                            />
                        }
                        .into_any(),
                        MessagingProvider::Discord => view! {
                            <TextField
                                label="Discord Webhook URL"
                                value=msg_webhook
                                placeholder="https://discord.com/api/webhooks/…"
                                icon=Glyph::Key
                                secret=true
                                mono=true
                                clearable=true
                            />
                        }
                        .into_any(),
                        MessagingProvider::Telegram => view! {
                            <TextField
                                label="Telegram Bot Token"
                                value=msg_bot_token
                                placeholder="123456:ABC-DEF…"
                                icon=Glyph::Key
                                secret=true
                                mono=true
                                clearable=true
                            />
                            <TextField
                                label="Chat ID"
                                value=msg_chat_id
                                placeholder="Your numeric user or group chat ID"
                                mono=true
                                clearable=true
                            />
                        }
                        .into_any(),
                        MessagingProvider::Webhook => view! {
                            <TextField
                                label="Webhook URL"
                                value=msg_webhook
                                placeholder="https://example.com/hooks/nil-agent"
                                icon=Glyph::Key
                                secret=true
                                mono=true
                                clearable=true
                            />
                        }
                        .into_any(),
                    }}
                </div>
            </Panel>

            <Panel
                title="Agent capabilities"
                subtitle="Files, Terminal, Web search, Browser, Messages and Schedules"
                footer=move || view! {
                    <Button label="Open Capabilities" size=Size::Small icon=Glyph::Skill on_press=open_skills />
                }
            >
                <p>"Switch individual capabilities on or off globally, or per bot in each bot’s details."</p>
            </Panel>
        </div>
    }
}

#[component]
fn McpServerRow(store: Store, server_id: String) -> impl IntoView {
    let initial = store
        .settings
        .with_untracked(|s| s.mcp_servers.iter().find(|m| m.id == server_id).cloned());
    let Some(initial) = initial else {
        return ().into_any();
    };
    let enabled = RwSignal::new(initial.enabled);
    let sure = RwSignal::new(false);
    let editing = RwSignal::new(false);

    let edit_name = RwSignal::new(initial.name.clone());
    let edit_transport = RwSignal::new(initial.transport);
    let edit_command = RwSignal::new(initial.command.clone());
    let edit_args = RwSignal::new(initial.args.clone());
    let edit_url = RwSignal::new(initial.url.clone());
    let edit_env = RwSignal::new(initial.env.clone());

    {
        let id = server_id.clone();
        Effect::new(move |_| {
            let on = enabled.get();
            store.settings.update(|s| {
                if let Some(m) = s.mcp_servers.iter_mut().find(|m| m.id == id) {
                    if m.enabled != on {
                        m.enabled = on;
                    }
                }
            });
        });
    }

    let check_key = format!("mcp:{server_id}");
    let check = Memo::new(move |_| store.check_status(&check_key));
    let state = Signal::derive(move || check.get().map_or(State::Idle, |c| c.state));
    let status_text = Signal::derive(move || {
        if let Some(c) = check.get() {
            c.message
        } else if enabled.get() {
            "Ready".to_string()
        } else {
            "Off".to_string()
        }
    });

    let live_name = Signal::derive({
        let id = server_id.clone();
        let fallback = initial.name.clone();
        move || {
            store.settings.with(|s| {
                s.mcp_servers
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| fallback.clone())
            })
        }
    });
    let live_summary = Signal::derive({
        let id = server_id.clone();
        move || {
            store.settings.with(|s| {
                s.mcp_servers
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| match m.transport {
                        McpTransport::Stdio => format!("Stdio · {} {}", m.command, m.args)
                            .trim()
                            .to_string(),
                        McpTransport::HttpSse => format!("HTTP / SSE · {}", m.url),
                    })
                    .unwrap_or_default()
            })
        }
    });

    let edit_incomplete = Signal::derive(move || {
        let no_name = edit_name.with(|v| v.trim().is_empty());
        let no_target = match edit_transport.get() {
            McpTransport::Stdio => edit_command.with(|v| v.trim().is_empty()),
            McpTransport::HttpSse => edit_url.with(|v| v.trim().is_empty()),
        };
        no_name || no_target
    });

    let save_id = server_id.clone();
    let save_edit = Callback::new(move |()| {
        store.settings.update(|s| {
            if let Some(m) = s.mcp_servers.iter_mut().find(|m| m.id == save_id) {
                m.name = edit_name.get_untracked().trim().to_string();
                m.transport = edit_transport.get_untracked();
                m.command = edit_command.get_untracked().trim().to_string();
                m.args = edit_args.get_untracked().trim().to_string();
                m.url = edit_url.get_untracked().trim().to_string();
                m.env = edit_env.get_untracked().trim().to_string();
            }
        });
        editing.set(false);
    });

    let test_id = server_id.clone();
    let test = Callback::new(move |()| store.test_mcp_server(test_id.clone()));
    let del_id = server_id.clone();
    let remove = Callback::new(move |()| {
        store
            .settings
            .update(|s| s.mcp_servers.retain(|m| m.id != del_id));
    });
    let switch_label = format!("Enable {}", initial.name);

    view! {
        <div class="mcp-item">
            <div class="mcp-item__head">
                <div class="mcp-item__info">
                    <strong>{move || live_name.get()}</strong>
                    <span class="mcp-item__spec">{move || live_summary.get()}</span>
                </div>
                <Switch label=switch_label on=enabled />
            </div>
            <Show when=move || editing.get()>
                <div class="form settings-subform">
                    <TextField label="Name" value=edit_name autofocus=true />
                    <div class="field">
                        <span class="field__label">"Transport"</span>
                        <div class="choice-row" role="group" aria-label="MCP transport">
                            {choices(&MCP_TRANSPORTS, edit_transport)}
                        </div>
                    </div>
                    {move || match edit_transport.get() {
                        McpTransport::Stdio => view! {
                            <TextField label="Command" value=edit_command mono=true />
                            <TextField label="Arguments" value=edit_args mono=true />
                            <TextField
                                label="Environment variables"
                                value=edit_env
                                multiline=true
                                mono=true
                                hint="One KEY=VALUE pair per line."
                            />
                        }
                        .into_any(),
                        McpTransport::HttpSse => view! {
                            <TextField label="Endpoint URL" value=edit_url mono=true />
                            <TextField label="Headers or env (optional)" value=edit_env multiline=true mono=true />
                        }
                        .into_any(),
                    }}
                    <div class="fact__actions">
                        <Button
                            label="Cancel"
                            tone=Tone::Quiet
                            size=Size::Small
                            on_press=Callback::new(move |()| editing.set(false))
                        />
                        <Button
                            label="Save"
                            tone=Tone::Primary
                            size=Size::Small
                            disabled=edit_incomplete
                            on_press=save_edit
                        />
                    </div>
                </div>
            </Show>
            <div class="mcp-item__foot">
                <Status state=state label=status_text />
                <div class="fact__actions">
                    <Show when=move || !editing.get()>
                        <Button
                            label="Edit"
                            tone=Tone::Quiet
                            size=Size::Small
                            on_press=Callback::new(move |()| {
                                sure.set(false);
                                editing.set(true);
                            })
                        />
                    </Show>
                    {move || {
                        if sure.get() {
                            view! {
                                <Button
                                    label="Keep"
                                    tone=Tone::Quiet
                                    size=Size::Small
                                    on_press=Callback::new(move |()| sure.set(false))
                                />
                                <Button label="Delete for good" size=Size::Small on_press=remove />
                            }
                            .into_any()
                        } else {
                            view! {
                                <Button
                                    label="Delete…"
                                    tone=Tone::Quiet
                                    size=Size::Small
                                    on_press=Callback::new(move |()| sure.set(true))
                                />
                            }
                            .into_any()
                        }
                    }}
                    <Button
                        label="Test"
                        size=Size::Small
                        disabled=Signal::derive(move || !enabled.get())
                        on_press=test
                    />
                </div>
            </div>
        </div>
    }
    .into_any()
}

// ---------- 7. Automation (Memory & Schedules) ----------

#[component]
fn AutomationSection(store: Store, frame: Frame) -> impl IntoView {
    let global_enabled = bind_bool(
        store.settings,
        |s| s.memory.global_memory_enabled,
        |s, v| s.memory.global_memory_enabled = v,
    );
    let auto_remember_chats = bind_bool(
        store.settings,
        |s| s.memory.auto_remember_chats,
        |s, v| s.memory.auto_remember_chats = v,
    );
    let auto_remember_bots = bind_bool(
        store.settings,
        |s| s.memory.auto_remember_bots,
        |s, v| s.memory.auto_remember_bots = v,
    );
    let auto_work_log = bind_bool(
        store.settings,
        |s| s.memory.auto_work_log,
        |s, v| s.memory.auto_work_log = v,
    );
    let (max_facts, facts_err) = bind_u32_text(
        store.settings,
        |s| s.memory.max_facts,
        |s, v| s.memory.max_facts = v,
        20,
        10_000,
    );
    let global_blocked = Signal::derive(move || {
        (!global_enabled.get()).then(|| "Global memory is off".to_string())
    });
    let memory_counts = Signal::derive(move || {
        let total = store.facts.with(Vec::len);
        let global = store.global_fact_count();
        format!("Global {global} · Bots {}", total.saturating_sub(global))
    });
    let open_memory = Callback::new(move |()| frame.go(View::Memory));

    let run_bg = bind_bool(
        store.settings,
        |s| s.schedules.run_in_background,
        |s, v| s.schedules.run_in_background = v,
    );
    let catch_up = bind_bool(
        store.settings,
        |s| s.schedules.catch_up_missed,
        |s, v| s.schedules.catch_up_missed = v,
    );
    let quiet_hours = bind_bool(
        store.settings,
        |s| s.schedules.quiet_hours,
        |s, v| s.schedules.quiet_hours = v,
    );
    let quiet_start = bind_string(
        store.settings,
        |s| s.schedules.quiet_start.clone(),
        |s, v| s.schedules.quiet_start = v,
    );
    let quiet_end = bind_string(
        store.settings,
        |s| s.schedules.quiet_end.clone(),
        |s, v| s.schedules.quiet_end = v,
    );
    let (max_concurrent, conc_err) = bind_u32_text(
        store.settings,
        |s| s.schedules.max_concurrent,
        |s, v| s.schedules.max_concurrent = v,
        1,
        10,
    );

    let subagents_enabled = bind_bool(
        store.settings,
        |s| s.subagents.enabled,
        |s, v| s.subagents.enabled = v,
    );
    let subagents_inherit = bind_bool(
        store.settings,
        |s| s.subagents.inherit_permissions,
        |s, v| s.subagents.inherit_permissions = v,
    );
    let subagent_model = bind_string(
        store.settings,
        |s| s.subagents.default_model.clone(),
        |s, v| s.subagents.default_model = v,
    );
    let (subagents_max, sub_max_err) = bind_u32_text(
        store.settings,
        |s| s.subagents.max_concurrent,
        |s, v| s.subagents.max_concurrent = v,
        1,
        12,
    );
    let subagents_blocked = Signal::derive(move || {
        (!subagents_enabled.get()).then(|| "Subagents are switched off".to_string())
    });

    view! {
        <div class="cards cards--wide">
            <Panel
                title="Memory"
                subtitle="Global memory across chats & bots, plus each bot’s own memory"
                footer=move || view! {
                    <span class="panel__foot-note">{move || memory_counts.get()}</span>
                    <Button
                        label="Manage memory"
                        size=Size::Small
                        icon=Glyph::Memory
                        on_press=open_memory
                    />
                }
            >
                <div class="form">
                    <Setting label="Use global memory in chats and bots" on=global_enabled />
                    <Setting
                        label="Remember from chats into global memory"
                        on=auto_remember_chats
                        blocked=global_blocked
                    />
                    <Setting label="Remember from bot conversations" on=auto_remember_bots />
                    <Setting label="Write a daily work log" on=auto_work_log />
                    <TextField
                        label="Maximum remembered items"
                        value=max_facts
                        error=facts_err
                        mono=true
                        hint="Oldest unused memories are archived beyond this limit."
                    />
                </div>
            </Panel>

            <Panel title="Schedules" subtitle="Autonomous background runs">
                <div class="form">
                    <Setting label="Run schedules while app is in tray" on=run_bg />
                    <Setting label="Catch up missed schedules on launch" on=catch_up />
                    <Setting label="Quiet hours" on=quiet_hours />
                    <Show when=move || quiet_hours.get()>
                        <div class="pair-fields">
                            <TextField label="From" value=quiet_start placeholder="22:00" mono=true />
                            <TextField label="Until" value=quiet_end placeholder="08:00" mono=true />
                        </div>
                    </Show>
                    <TextField
                        label="Max concurrent scheduled runs"
                        value=max_concurrent
                        error=conc_err
                        mono=true
                    />
                </div>
            </Panel>

            <Panel
                title="Subagents"
                subtitle="Parallel workers spawned during complex tasks"
            >
                <div class="form">
                    <Setting label="Allow agents to spawn subagents" on=subagents_enabled />
                    <Setting
                        label="Inherit parent permissions"
                        on=subagents_inherit
                        blocked=subagents_blocked
                    />
                    <TextField
                        label="Max concurrent subagents"
                        value=subagents_max
                        error=sub_max_err
                        mono=true
                    />
                    <TextField
                        label="Default worker model (optional)"
                        value=subagent_model
                        placeholder="Leave blank to inherit the active model"
                        hint="Pick a fast model ID for background research and verification workers."
                        mono=true
                        clearable=true
                    />
                </div>
            </Panel>
        </div>
    }
}

// ---------- 8. Data & System ----------

#[component]
fn SystemSection(store: Store, frame: Frame) -> impl IntoView {
    let log_level = bind_copy(
        store.settings,
        |s| s.diagnostics.log_level,
        |s, v| s.diagnostics.log_level = v,
    );
    let data_dir = bind_string(
        store.settings,
        |s| s.diagnostics.data_dir.clone(),
        |s, v| s.diagnostics.data_dir = v,
    );

    let include_secrets = RwSignal::new(false);
    let copied_note = RwSignal::new(String::new());
    let import_draft = RwSignal::new(String::new());
    let import_status = RwSignal::new(None::<Result<String, String>>);

    let copy_export = Callback::new(move |()| {
        let json = store
            .settings
            .with_untracked(|s| backend::export_settings_json(s, include_secrets.get_untracked()));
        let _ = window().navigator().clipboard().write_text(&json);
        copied_note.set("Copied settings JSON to clipboard.".into());
    });

    let apply_import = Callback::new(move |()| {
        let raw = import_draft.get_untracked();
        let current = store.settings.get_untracked();
        match backend::import_settings_json(&raw, &current) {
            Ok(parsed) => {
                store.apply_settings(parsed);
                import_draft.set(String::new());
                import_status.set(Some(Ok("Settings imported and saved.".into())));
            }
            Err(err) => import_status.set(Some(Err(err))),
        }
    });

    let open_data_dir = Callback::new(move |()| {
        if backend::is_tauri() {
            let dir = data_dir.get_untracked();
            wasm_bindgen_futures::spawn_local(async move {
                let _ = backend::invoke::<_, serde_json::Value>(
                    commands::OPEN_DATA_DIR,
                    &serde_json::json!({ "path": dir }),
                )
                .await;
            });
        }
    });

    let sure_reset = RwSignal::new(false);
    let sure_chats = RwSignal::new(false);
    let sure_memory = RwSignal::new(false);

    let reset_settings = Callback::new(move |()| {
        store.reset_settings();
        sure_reset.set(false);
    });
    let clear_chats = Callback::new(move |()| {
        store.clear_chats();
        sure_chats.set(false);
    });
    let clear_memory = Callback::new(move |()| {
        store.clear_facts(None);
        sure_memory.set(false);
    });

    let components = Callback::new(move |()| frame.go(View::Components));

    let runtime_state = Signal::derive(move || {
        if store.backend_ready.get() {
            State::Idle
        } else {
            State::Waiting
        }
    });
    let runtime_label = Signal::derive(move || {
        if store.backend_ready.get() {
            "Live Rust backend connected".to_string()
        } else if store.backend_connected.get() {
            "Tauri shell · awaiting backend commands".to_string()
        } else {
            "Browser preview mode (localStorage)".to_string()
        }
    });

    let import_error = Signal::derive(move || match import_status.get() {
        Some(Err(e)) => Some(e),
        _ => None,
    });

    view! {
        <div class="cards cards--wide">
            <Panel
                title="Runtime & storage"
                subtitle="Nil Agent 0.1.0"
                footer=move || view! {
                    <Status state=runtime_state label=runtime_label />
                    <Button
                        label="Open folder"
                        size=Size::Small
                        icon=Glyph::Folder
                        disabled=Signal::derive(move || !store.backend_connected.get())
                        on_press=open_data_dir
                    />
                }
            >
                <div class="form">
                    <TextField
                        label="Data directory"
                        value=data_dir
                        hint="Where conversations, settings, memory and logs live."
                        mono=true
                        read_only=true
                    />
                    <div class="field">
                        <span class="field__label">"Log level"</span>
                        <div class="choice-row" role="group" aria-label="Log level">
                            {choices(&LOG_LEVELS, log_level)}
                        </div>
                    </div>
                </div>
            </Panel>

            <Panel
                title="Backup & portability"
                subtitle="Export or import settings as JSON"
                footer=move || view! {
                    <span class="panel__foot-note">{move || copied_note.get()}</span>
                    <Button
                        label="Copy export"
                        size=Size::Small
                        icon=Glyph::Download
                        on_press=copy_export
                    />
                }
            >
                <div class="form">
                    <Setting label="Include API keys in export" on=include_secrets />
                    <TextField
                        label="Import settings JSON"
                        value=import_draft
                        multiline=true
                        mono=true
                        placeholder="Paste exported settings JSON here…"
                        error=import_error
                    />
                    <div class="fact__actions">
                        <Show when=move || matches!(import_status.get(), Some(Ok(_)))>
                            <span class="panel__foot-note">
                                {move || match import_status.get() {
                                    Some(Ok(msg)) => msg,
                                    _ => String::new(),
                                }}
                            </span>
                        </Show>
                        <Button
                            label="Import"
                            tone=Tone::Primary
                            size=Size::Small
                            icon=Glyph::Upload
                            disabled=Signal::derive(move || import_draft.with(|v| v.trim().is_empty()))
                            on_press=apply_import
                        />
                    </div>
                </div>
            </Panel>

            <Panel title="Reset & clear data" subtitle="Every destructive action takes two presses">
                <div class="form">
                    <div class="setting">
                        <span class="setting__name">
                            "Reset settings to defaults"
                            <small>"Restores appearance, providers, permissions and limits."</small>
                        </span>
                        {move || {
                            if sure_reset.get() {
                                view! {
                                    <div class="fact__actions">
                                        <Button
                                            label="Cancel"
                                            tone=Tone::Quiet
                                            size=Size::Small
                                            on_press=Callback::new(move |()| sure_reset.set(false))
                                        />
                                        <Button label="Reset for good" size=Size::Small on_press=reset_settings />
                                    </div>
                                }
                                .into_any()
                            } else {
                                view! {
                                    <Button
                                        label="Reset…"
                                        tone=Tone::Quiet
                                        size=Size::Small
                                        on_press=Callback::new(move |()| sure_reset.set(true))
                                    />
                                }
                                .into_any()
                            }
                        }}
                    </div>

                    <div class="setting">
                        <span class="setting__name">
                            "Clear all chats"
                            <small>"Removes every chat session. Bots and groups stay."</small>
                        </span>
                        {move || {
                            if sure_chats.get() {
                                view! {
                                    <div class="fact__actions">
                                        <Button
                                            label="Cancel"
                                            tone=Tone::Quiet
                                            size=Size::Small
                                            on_press=Callback::new(move |()| sure_chats.set(false))
                                        />
                                        <Button label="Clear for good" size=Size::Small on_press=clear_chats />
                                    </div>
                                }
                                .into_any()
                            } else {
                                view! {
                                    <Button
                                        label="Clear…"
                                        tone=Tone::Quiet
                                        size=Size::Small
                                        on_press=Callback::new(move |()| sure_chats.set(true))
                                    />
                                }
                                .into_any()
                            }
                        }}
                    </div>

                    <div class="setting">
                        <span class="setting__name">
                            "Forget all memory"
                            <small>"Erases shared and bot-specific remembered items."</small>
                        </span>
                        {move || {
                            if sure_memory.get() {
                                view! {
                                    <div class="fact__actions">
                                        <Button
                                            label="Cancel"
                                            tone=Tone::Quiet
                                            size=Size::Small
                                            on_press=Callback::new(move |()| sure_memory.set(false))
                                        />
                                        <Button label="Forget for good" size=Size::Small on_press=clear_memory />
                                    </div>
                                }
                                .into_any()
                            } else {
                                view! {
                                    <Button
                                        label="Forget…"
                                        tone=Tone::Quiet
                                        size=Size::Small
                                        on_press=Callback::new(move |()| sure_memory.set(true))
                                    />
                                }
                                .into_any()
                            }
                        }}
                    </div>
                </div>
            </Panel>

            <Panel
                title="Component reference"
                subtitle="Design system catalog"
                footer=move || view! { <Button label="Open" size=Size::Small on_press=components /> }
            >
                <p>"Every part of the interface, each in all of its states, in both skins and modes."</p>
            </Panel>
        </div>
    }
}
