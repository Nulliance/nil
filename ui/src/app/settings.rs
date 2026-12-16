//! Full application settings: appearance, providers & API keys, local model
//! server, model & generation defaults, workspace & shell, permissions &
//! safety guardrails, MCP servers & tools, memory & schedule automation, and
//! diagnostics / backup / reset.

use leptos::prelude::*;

use super::{
    cards::{AccessModes, ModelPanel, PageHead, Setting},
    layout::Layout,
    models,
    store::Store,
    Frame, View,
};
use crate::{
    backend::{
        self, commands, AppSettings, CustomModelConfig, MakerBrand, McpServerConfig, McpTransport,
        MessagingProvider, ProviderConfig, ProviderKind, WebSearchProvider, BUSY_SEND_MODES,
        LocalProtocol, COMMAND_SECONDS, LOCAL_PROTOCOLS, LOG_LEVELS, MAKER_BRANDS, MCP_TRANSPORTS,
        MESSAGING_PROVIDERS, STEP_LIMITS,
        REASONING_EFFORTS, RESPONSE_STYLES, SHELL_KINDS, VOICE_PROVIDERS, VoiceProvider,
        WEB_SEARCH_PROVIDERS,
    },
    components::{
        choices, icon_choices, swatch_choices, Brand, Disclose, BrandMark, Button, Chip, Glyph, Icon, Panel, Size, State,
        Status, Switch, TextField, Tone,
    },
    theme::{read_backdrop, Appearance, PALETTES, SKIN_CHOICES, THEME_CHOICES, VEILS},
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

impl SettingsTab {
    pub(super) fn icon(self) -> Glyph {
        TABS.iter().find(|(_, _, tab)| *tab == self).map_or(Glyph::Settings, |t| t.1)
    }
}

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

fn next_tab(current: usize, key: &str) -> Option<usize> {
    let count = TABS.len();
    match key {
        "ArrowLeft" => Some((current + count - 1) % count),
        "ArrowRight" => Some((current + 1) % count),
        "Home" => Some(0),
        "End" => Some(count - 1),
        _ => None,
    }
}

#[component]
pub fn Settings(store: Store, frame: Frame, appearance: Appearance) -> impl IntoView {
    let tab = frame.settings_tab;
    let subtitle = Signal::derive(move || match tab.get() {
        SettingsTab::General => "Looks, you and your instructions, the composer, voice and notifications",
        SettingsTab::Providers => "Model servers, apps you are signed in to, and API keys",
        SettingsTab::Models => "Default models, reasoning depth and custom entries",
        SettingsTab::Workspace => "Default project folder, allowed paths and shell",
        SettingsTab::Permissions => "What happens on its own, and what waits for you",
        SettingsTab::Tools => "MCP tool servers and web search backends",
        SettingsTab::Automation => "How memory is kept and when schedules run",
        SettingsTab::System => "Backend status, logs, export and reset",
    }
    .to_string());

    // Direct activation avoids queuing page transitions when walking through
    // settings with the keyboard. Tabs remain mounted while the page is open.
    let tabs = TABS.iter().enumerate().map(|(index, &(name, icon, target))| {
        let keydown = move |event: leptos::ev::KeyboardEvent| {
            if event.is_composing() || event.alt_key() || event.ctrl_key() || event.meta_key() {
                return;
            }
            let Some(next) = next_tab(index, &event.key()) else { return };
            event.prevent_default();
            tab.set(TABS[next].2);
            if let Some(node) = document().get_element_by_id(&format!("settings-tab-{next}")) {
                use leptos::wasm_bindgen::JsCast;
                let _ = node.unchecked_into::<web_sys::HtmlElement>().focus();
            }
        };
        view! {
            <button
                type="button"
                class="settings__tab"
                role="tab"
                id=format!("settings-tab-{index}")
                aria-controls=format!("settings-section-{index}")
                aria-selected=move || (tab.get() == target).to_string()
                tabindex=move || if tab.get() == target { "0" } else { "-1" }
                on:keydown=keydown
                on:click=move |_| tab.set(target)
            >
                <Icon glyph=icon />
                {name}
            </button>
        }
    }).collect_view();
    let select_section = move |event| {
        if let Ok(index) = event_target_value(&event).parse::<usize>() {
            if let Some((_, _, section)) = TABS.get(index) {
                tab.set(*section);
            }
        }
    };

    // Lazily mount visited Settings sections and keep them alive so tab switches are <1ms instant
    let visited = RwSignal::new(0u8);
    let bit = |t: SettingsTab| -> u8 {
        match t {
            SettingsTab::General => 1 << 0,
            SettingsTab::Providers => 1 << 1,
            SettingsTab::Models => 1 << 2,
            SettingsTab::Workspace => 1 << 3,
            SettingsTab::Permissions => 1 << 4,
            SettingsTab::Tools => 1 << 5,
            SettingsTab::Automation => 1 << 6,
            SettingsTab::System => 1 << 7,
        }
    };
    visited.update(|mask| *mask |= bit(tab.get_untracked()));
    Effect::new(move |_| {
        let b = bit(tab.get());
        if (visited.get_untracked() & b) == 0 {
            visited.update(|mask| *mask |= b);
        }
    });

    let section_slot = move |which: SettingsTab, render: fn(Store, Frame, Appearance) -> AnyView| -> AnyView {
        let mask_bit = bit(which);
        let index = TABS.iter().position(|&(_, _, section)| section == which).unwrap();
        view! {
            <div
                class="page__slot"
                role="tabpanel"
                id=format!("settings-section-{index}")
                aria-labelledby=format!("settings-tab-{index}")
                tabindex="0"
                style:display=move || if tab.get() == which { "" } else { "none" }
            >
                <Show when=move || (visited.get() & mask_bit) != 0>
                    {render(store, frame, appearance)}
                </Show>
            </div>
        }
        .into_any()
    };

    let sections: Vec<AnyView> = vec![
        section_slot(SettingsTab::General, |s, _, a| {
            view! { <GeneralSection store=s appearance=a /> }.into_any()
        }),
        section_slot(SettingsTab::Providers, |s, _, _| {
            view! { <ProvidersSection store=s /> }.into_any()
        }),
        section_slot(SettingsTab::Models, |s, _, _| {
            view! { <ModelsSection store=s /> }.into_any()
        }),
        section_slot(SettingsTab::Workspace, |s, _, _| {
            view! { <WorkspaceSection store=s /> }.into_any()
        }),
        section_slot(SettingsTab::Permissions, |s, _, _| {
            view! { <PermissionsSection store=s /> }.into_any()
        }),
        section_slot(SettingsTab::Tools, |s, f, _| {
            view! { <ToolsSection store=s frame=f /> }.into_any()
        }),
        section_slot(SettingsTab::Automation, |s, f, _| {
            view! { <AutomationSection store=s frame=f /> }.into_any()
        }),
        section_slot(SettingsTab::System, |s, f, _| {
            view! { <SystemSection store=s frame=f /> }.into_any()
        }),
    ];

    view! {
        <div class="page settings">
            <PageHead title=Signal::stored("Settings".to_string()) subtitle=subtitle>
                <select class="settings__select" aria-label="Settings section" on:change=select_section>
                    {TABS.iter().enumerate().map(|(index, &(name, _, section))| view! {
                        <option value=index.to_string() prop:selected=move || tab.get() == section>
                            {name}
                        </option>
                    }).collect_view()}
                </select>
            </PageHead>
            <div class="settings__tabs" role="tablist" aria-label="Settings sections">
                {tabs}
            </div>
            {sections}
        </div>
    }
}

// ---------- 1. General ----------

/// The picture behind the main area: choosing one, and how strongly it shows.
#[component]
fn Backdrop(appearance: Appearance) -> impl IntoView {
    let input = NodeRef::<leptos::html::Input>::new();
    let failed = RwSignal::new(false);
    let has = Signal::derive(move || appearance.backdrop.with(Option::is_some));
    let choose = Callback::new(move |()| {
        if let Some(input) = input.get_untracked() {
            input.click();
        }
    });
    let remove = Callback::new(move |()| {
        appearance.set_backdrop(None);
        failed.set(false);
    });
    let picked = move |event: leptos::ev::Event| {
        let input = event_target::<web_sys::HtmlInputElement>(&event);
        let Some(file) = input.files().and_then(|files| files.get(0)) else {
            return;
        };
        // So that choosing the same file again still counts
        input.set_value("");
        wasm_bindgen_futures::spawn_local(async move {
            let kept = match read_backdrop(file).await {
                Some(picture) => appearance.set_backdrop(Some(picture)),
                None => false,
            };
            failed.set(!kept);
        });
    };

    view! {
        <div class="choice-row choice-row--next" role="group" aria-label="Background image">
            <Button label="Choose background image" icon=Glyph::File size=Size::Small on_press=choose />
            <Show when=move || has.get()>
                <Button label="Remove" tone=Tone::Quiet size=Size::Small on_press=remove />
            </Show>
        </div>
        <input type="file" accept="image/*" hidden node_ref=input on:change=picked />
        <Show when=move || has.get()>
            <div class="choice-row" role="group" aria-label="Background strength">
                {choices(&VEILS, appearance.veil)}
            </div>
        </Show>
        <p>
            {move || {
                if failed.get() {
                    "That picture couldn\u{2019}t be used. Try another one."
                } else {
                    "Shown behind the main area."
                }
            }}
        </p>
    }
}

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
    let voice_provider = bind_copy(
        store.settings,
        |s| s.voice.provider,
        |s, v| s.voice.provider = v,
    );
    let voice_model = bind_string(
        store.settings,
        |s| s.voice.model.clone(),
        |s, v| s.voice.model = v,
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
                attr:id="settings-appearance"
                attr:tabindex="-1"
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
                <p>"Modern uses fine borders. Classic adds depth and highlights."</p>
                <div class="choice-row choice-row--next" role="group" aria-label="Color">
                    {swatch_choices(&PALETTES, appearance.palette)}
                </div>
                <p>"Each color works in both light and dark mode."</p>
                <Backdrop appearance=appearance />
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

            <Panel title="Voice input" subtitle="Speaking into the composer, written down by a speech service">
                <div class="form">
                    <div class="choice-row choice-row--balanced" role="group" aria-label="Speech service">
                        {choices(&VOICE_PROVIDERS, voice_provider)}
                    </div>
                    {move || {
                        let (note, usual) = match voice_provider.get() {
                            VoiceProvider::Auto => (
                                "Uses the first service already set up: your OpenAI key, then your Google key, then the custom endpoint, then a local server that speaks OpenAI's API.",
                                "The service's usual model",
                            ),
                            VoiceProvider::OpenAi => (
                                "Sent to OpenAI with your key from Providers.",
                                "gpt-4o-mini-transcribe",
                            ),
                            VoiceProvider::Google => (
                                "Sent to Gemini with your Google key from Providers.",
                                "gemini-4-neon",
                            ),
                            VoiceProvider::Custom => (
                                "Sent to the custom endpoint from Providers, which needs an /audio/transcriptions route, as Whisper servers have.",
                                "whisper-1",
                            ),
                            VoiceProvider::Local => (
                                "Sent to your local server, which needs an /audio/transcriptions route, as Whisper servers have. Ollama has none.",
                                "whisper-1",
                            ),
                        };
                        view! {
                            <p>{note}</p>
                            <TextField
                                label="Speech model"
                                value=voice_model
                                placeholder=usual
                                hint="Leave blank for the service's usual model."
                                mono=true
                                clearable=true
                            />
                        }
                    }}
                </div>
            </Panel>

            <Panel
                title="Personalization"
                subtitle="Who you are, and how you like things done"
                attr:id="settings-personalization"
                attr:tabindex="-1"
            >
                <div class="form">
                    <TextField
                        label="Your name"
                        value=user_name
                        placeholder="How Nil Agent and your bots should address you"
                        clearable=true
                    />
                    <TextField
                        label="Instructions for everything"
                        value=global_instructions
                        multiline=true
                        placeholder="Prefer concise answers, idiomatic Rust, and run tests before finishing."
                        hint="Every chat, bot and group follows these, and so do the helpers they start. A bot's own instructions add to them."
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

/// Where a provider runs, which sets how it is grouped and set up.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// A program on this machine with its own sign-in (Claude Code, Codex).
    Program,
    /// A cloud API reached with a key.
    Cloud,
}

fn reach_of(kind: ProviderKind) -> Reach {
    if kind.is_program() {
        Reach::Program
    } else {
        Reach::Cloud
    }
}

/// The logo for a provider, if it has one.
fn brand_of(kind: ProviderKind) -> Option<Brand> {
    match kind {
        ProviderKind::Anthropic => Some(models::CLAUDE),
        ProviderKind::ClaudeCode => Some(models::CLAUDE_CODE),
        ProviderKind::OpenAi => Some(models::GPT),
        ProviderKind::Codex => Some(models::CODEX),
        ProviderKind::Google => Some(models::GEMINI),
        ProviderKind::OpenCodeGo => Some(models::OPENCODE),
        ProviderKind::OpenAiCompatible => None,
    }
}

/// One line on what a provider is.
fn blurb_of(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Anthropic => "Claude models, with your API key",
        ProviderKind::OpenAi => "GPT models, with your API key",
        ProviderKind::Google => "Gemini models, with your API key",
        ProviderKind::OpenCodeGo => "Open coding models on a monthly plan",
        ProviderKind::OpenAiCompatible => "Any OpenAI-compatible gateway, such as OpenRouter",
        ProviderKind::ClaudeCode => "Your Claude plan, through the Claude Code app",
        ProviderKind::Codex => "Your ChatGPT plan, through the Codex app",
    }
}

/// Whether a name or line matches what is typed in the filter.
fn matches(filter: &str, name: &str, blurb: &str) -> bool {
    let needle = filter.trim().to_lowercase();
    needle.is_empty()
        || name.to_lowercase().contains(&needle)
        || blurb.to_lowercase().contains(&needle)
}

const LOCAL_NAME: &str = "Local model server";
const LOCAL_BLURB: &str = "Ollama, LM Studio, vLLM or llama.cpp; works offline";
const LOCAL_KEY: &str = "local";

#[component]
fn ProvidersSection(store: Store) -> impl IntoView {
    // One provider open at a time keeps a long list short
    let open = RwSignal::new(None::<String>);
    let filter = RwSignal::new(String::new());

    let listed = Memo::new(move |_| {
        store.settings.with(|s| {
            s.providers
                .iter()
                .map(|p| (p.id.clone(), p.name.clone(), p.kind))
                .collect::<Vec<_>>()
        })
    });
    let ids_for = move |reach: Reach| {
        Memo::new(move |_| {
            let typed = filter.get();
            listed.with(|all| {
                all.iter()
                    .filter(|(_, name, kind)| {
                        reach_of(*kind) == reach && matches(&typed, name, blurb_of(*kind))
                    })
                    .map(|(id, ..)| id.clone())
                    .collect::<Vec<_>>()
            })
        })
    };
    let program_ids = ids_for(Reach::Program);
    let cloud_ids = ids_for(Reach::Cloud);
    let local_shown = Memo::new(move |_| filter.with(|f| matches(f, LOCAL_NAME, LOCAL_BLURB)));
    let here_shown =
        Signal::derive(move || local_shown.get() || !program_ids.with(Vec::is_empty));
    let nothing = Signal::derive(move || !here_shown.get() && cloud_ids.with(Vec::is_empty));

    let summary = Signal::derive(move || {
        let (ready, total) = store.settings.with(|s| {
            let ready = s.providers.iter().filter(|p| p.is_configured()).count();
            (ready, s.providers.len())
        });
        let local = usize::from(!store.discovered_local_models.with(Vec::is_empty));
        match ready + local {
            0 => "Nothing is connected yet. Open a provider below to set it up.".to_string(),
            n => format!("{n} of {} connected", total + 1),
        }
    });

    view! {
        <div class="providers">
            <div class="providers__bar">
                <p class="providers__count">{summary}</p>
                <div class="providers__find">
                    <TextField
                        label="Find a provider"
                        hide_label=true
                        value=filter
                        placeholder="Find a provider"
                        icon=Glyph::Search
                        clearable=true
                    />
                </div>
            </div>

            <Show when=move || here_shown.get()>
                <Panel
                    title="On this machine"
                    subtitle="A model server here, or an app you are already signed in to"
                >
                    <div class="provider-list">
                        <Show when=move || local_shown.get()>
                            <LocalServerRow store=store open=open />
                        </Show>
                        <For each=move || program_ids.get() key=|id| id.clone() let:provider_id>
                            <ProviderRow store=store provider_id=provider_id open=open />
                        </For>
                    </div>
                </Panel>
            </Show>

            <Show when=move || !cloud_ids.with(Vec::is_empty)>
                <Panel title="In the cloud" subtitle="Your own API keys, each sent only to its provider">
                    <div class="provider-list">
                        <For each=move || cloud_ids.get() key=|id| id.clone() let:provider_id>
                            <ProviderRow store=store provider_id=provider_id open=open />
                        </For>
                    </div>
                </Panel>
            </Show>

            <Show when=move || nothing.get()>
                <p class="providers__none">"No provider matches that."</p>
            </Show>
        </div>
    }
}

/// A provider's line: its logo, what it is, how it stands and a switch. It
/// opens to show how it is set up.
#[component]
fn ProviderLine(
    id: String,
    #[prop(into)] name: String,
    blurb: &'static str,
    brand: Option<Brand>,
    #[prop(into)] state: Signal<State>,
    #[prop(into)] status: Signal<String>,
    /// Switches the provider on or off, where it can be.
    #[prop(optional)]
    on: Option<RwSignal<bool>>,
    open: RwSignal<Option<String>>,
    children: ChildrenFn,
) -> impl IntoView {
    let is_open = {
        let id = id.clone();
        Memo::new(move |_| open.with(|o| o.as_deref() == Some(id.as_str())))
    };
    let toggle = {
        let id = id.clone();
        move |_| {
            open.update(|o| {
                *o = if o.as_deref() == Some(id.as_str()) {
                    None
                } else {
                    Some(id.clone())
                };
            });
        }
    };
    let body_id = format!("provider-{id}");
    let switch_label = format!("Use {name}");
    let mark = match brand {
        Some(brand) => view! { <BrandMark brand=Some(brand) /> }.into_any(),
        None if id == LOCAL_KEY => view! { <BrandMark brand=None /> }.into_any(),
        None => view! {
            <span class="brand-mark" aria-hidden="true"><Icon glyph=Glyph::Plug /></span>
        }
        .into_any(),
    };

    view! {
        <div class="provider" class:is-open=move || is_open.get()>
            <div class="provider__head">
                <button
                    type="button"
                    class="provider__open"
                    aria-expanded=move || is_open.get().to_string()
                    aria-controls=body_id.clone()
                    on:click=toggle
                >
                    {mark}
                    <span class="provider__text">
                        <span class="provider__name">{name}</span>
                        <span class="provider__blurb">{blurb}</span>
                    </span>
                    <span class="provider__status">
                        <Status state=state label=status />
                    </span>
                    <Icon glyph=Glyph::Chevron />
                </button>
                {on.map(|on| view! { <Switch label=switch_label on=on /> })}
            </div>
            <Disclose when=is_open>
                <div class="provider__body" id=body_id.clone()>
                    {children()}
                </div>
            </Disclose>
        </div>
    }
}

#[component]
fn LocalServerRow(store: Store, open: RwSignal<Option<String>>) -> impl IntoView {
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
    let (context_tokens, context_err) = bind_u32_text(
        store.settings,
        |s| s.local_server.context_tokens,
        |s, v| s.local_server.context_tokens = v,
        2_048,
        1_048_576,
    );
    // Each model's window is worked out from this, so once typing pauses the
    // models are looked at again and the context meter follows
    let typed = StoredValue::new(0u32);
    Effect::new(move |before: Option<u32>| {
        let cap = store.settings.with(|s| s.local_server.context_tokens);
        if before.is_some_and(|before| before != cap) {
            let at = typed.get_value() + 1;
            typed.set_value(at);
            set_timeout(
                move || {
                    if typed.get_value() == at {
                        store.refresh_local_windows();
                    }
                },
                std::time::Duration::from_millis(600),
            );
        }
        cap
    });
    let is_ollama = move || protocol.get() == LocalProtocol::Ollama;

    let local_url_error = Signal::derive(move || {
        local_url.with(|u| {
            let u = u.trim();
            (!u.is_empty() && !u.starts_with("http://") && !u.starts_with("https://"))
                .then(|| "Start the address with http:// or https://".to_string())
        })
    });

    Effect::new(move |previous: Option<()>| {
        protocol.track();
        local_url.track();
        local_key.track();
        if previous.is_some() {
            store.invalidate_check(LOCAL_KEY);
        }
    });
    let local_check = Memo::new(move |_| store.check_status(LOCAL_KEY));
    let state = Signal::derive(move || {
        if let Some(check) = local_check.get() {
            check.state
        } else if store.server_unreached() {
            State::Fault
        } else {
            State::Idle
        }
    });
    let status = Signal::derive(move || {
        if let Some(check) = local_check.get() {
            check.message
        } else if store.server_unreached() {
            "Unreachable".to_string()
        } else {
            "Not checked".to_string()
        }
    });
    let test_local = Callback::new(move |()| store.test_local_server());

    view! {
        <ProviderLine
            id=LOCAL_KEY.to_string()
            name=LOCAL_NAME
            blurb=LOCAL_BLURB
            brand=None
            state=state
            status=status
            open=open
        >
            <div class="form">
                <div class="field">
                    <span class="field__label">"Protocol"</span>
                    <div class="choice-row" role="group" aria-label="Local server protocol">
                        {choices(&LOCAL_PROTOCOLS, protocol)}
                    </div>
                </div>
                <TextField
                    label="Address"
                    value=local_url
                    placeholder="http://localhost:11434"
                    error=local_url_error
                    mono=true
                    clearable=true
                />
                <TextField
                    label="API key (optional)"
                    value=local_key
                    placeholder="Only if your server asks for one"
                    icon=Glyph::Key
                    secret=true
                    mono=true
                    clearable=true
                />
                <Show when=is_ollama>
                    <TextField
                        label="Context length, in tokens"
                        value=context_tokens
                        error=context_err
                        mono=true
                        hint="How much of a conversation a model holds at once, never more than its own limit. More needs more memory on this computer."
                    />
                </Show>
                <Setting label="Look for local models when the app starts" on=auto_discover />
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
            <div class="provider__actions">
                <Button
                    label="Test & refresh models"
                    size=Size::Small
                    icon=Glyph::Refresh
                    disabled=Signal::derive(move || state.get() == State::Working || local_url_error.get().is_some())
                    on_press=test_local
                />
            </div>
        </ProviderLine>
    }
}

#[component]
fn ProviderRow(
    store: Store,
    provider_id: String,
    open: RwSignal<Option<String>>,
) -> impl IntoView {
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
    let kind = initial.kind;
    let program = kind.is_program();

    let enabled = RwSignal::new(initial.enabled);
    let api_key = RwSignal::new(initial.api_key.clone());
    let base_url = RwSignal::new(initial.base_url.clone());

    // Keep fields in step with settings that change elsewhere (reset, import)
    {
        let id = provider_id.clone();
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
    // Write edits back into settings only when a field actually changed (avoids mount-time IPC storm)
    {
        let id = provider_id.clone();
        Effect::new(move |_| {
            let en = enabled.get();
            let key = api_key.get();
            let url = base_url.get();
            let changed = store.settings.with_untracked(|s| {
                s.providers
                    .iter()
                    .find(|p| p.id == id)
                    .is_some_and(|p| p.enabled != en || p.api_key != key || p.base_url != url)
            });
            if changed {
                store.invalidate_check(&id);
                store.settings.update(|s| {
                    if let Some(p) = s.providers.iter_mut().find(|p| p.id == id) {
                        p.enabled = en;
                        p.api_key = key;
                        p.base_url = url;
                    }
                });
            }
        });
    }

    let test_id = provider_id.clone();
    let test = Callback::new(move |()| store.test_provider(test_id.clone()));
    // A program is looked for as soon as it is switched on
    if program {
        Effect::new(move |was_on: Option<bool>| {
            let on = enabled.get();
            if on && was_on == Some(false) {
                test.run(());
            }
            on
        });
    }

    let check_id = provider_id.clone();
    let check = Memo::new(move |_| store.check_status(&check_id));
    let has_key = Signal::derive(move || !api_key.with(|k| k.trim().is_empty()));
    let state = Signal::derive(move || {
        if !enabled.get() {
            State::Idle
        } else {
            check.get().map_or(State::Idle, |c| c.state)
        }
    });
    let status = Signal::derive(move || {
        if !enabled.get() {
            "Off".to_string()
        } else if let Some(c) = check.get() {
            c.message
        } else if program {
            "Not checked".to_string()
        } else if has_key.get() {
            "Key saved".to_string()
        } else {
            "Needs a key".to_string()
        }
    });

    let url_error = Signal::derive(move || {
        base_url.with(|u| {
            let u = u.trim();
            (!program && !u.is_empty() && !u.starts_with("http://") && !u.starts_with("https://"))
                .then(|| "Start the address with http:// or https://".to_string())
        })
    });

    let key_placeholder = match kind {
        ProviderKind::Anthropic => "sk-ant-…",
        ProviderKind::OpenAi => "sk-…",
        ProviderKind::Google => "AIza…",
        ProviderKind::OpenCodeGo => "OpenCode API key",
        _ => "Bearer token or API key",
    };
    let url_placeholder = match kind {
        ProviderKind::Anthropic => "https://api.anthropic.com",
        ProviderKind::OpenAi => "https://api.openai.com/v1",
        ProviderKind::Google => "https://generativelanguage.googleapis.com",
        ProviderKind::OpenCodeGo => "https://opencode.ai/inference/go",
        ProviderKind::ClaudeCode | ProviderKind::Codex => "Found on its own",
        ProviderKind::OpenAiCompatible => "https://openrouter.ai/api/v1",
    };
    let program_name = if kind == ProviderKind::ClaudeCode {
        "claude"
    } else {
        "codex"
    };
    let clear_key = Callback::new(move |()| api_key.set(String::new()));

    view! {
        <ProviderLine
            id=provider_id.clone()
            name=initial.name.clone()
            blurb=blurb_of(kind)
            brand=brand_of(kind)
            state=state
            status=status
            on=enabled
            open=open
        >
            {if program {
                view! {
                    <p class="provider__note">
                        "Runs the official "<code>{program_name}</code>
                        " program on this computer, signed in as you. Sign in once by running "
                        <code>{program_name}</code>
                        " in a terminal. Nil Agent never reads or copies that sign-in, which is what keeps your account safe."
                    </p>
                    <p class="provider__note">
                        "It works in the chat's folder with its own tools, under the chat's permissions. It can't stop to ask, so anything that would need asking is declined."
                    </p>
                    <TextField
                        label="Program path (optional)"
                        value=base_url
                        placeholder=url_placeholder
                        icon=Glyph::Terminal
                        mono=true
                        clearable=true
                    />
                }
                .into_any()
            } else {
                view! {
                    <div class="form">
                        <TextField
                            label="API key"
                            value=api_key
                            placeholder=key_placeholder
                            icon=Glyph::Key
                            secret=true
                            mono=true
                        />
                        <TextField
                            label="Address"
                            value=base_url
                            placeholder=url_placeholder
                            error=url_error
                            mono=true
                            clearable=true
                        />
                    </div>
                }
                .into_any()
            }}
            <div class="provider__actions">
                <Show when=move || has_key.get()>
                    <Button label="Clear key" tone=Tone::Quiet size=Size::Small on_press=clear_key />
                </Show>
                <Button
                    label=if program { "Check" } else { "Test connection" }
                    size=Size::Small
                    icon=Glyph::Refresh
                    disabled=Signal::derive(move || !enabled.get() || state.get() == State::Working || url_error.get().is_some() || (!program && !has_key.get()))
                    on_press=test
                />
            </div>
        </ProviderLine>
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

            <Panel title="Token limits" subtitle="How much each request can hold">
                <div class="form">
                    <TextField
                        label="Context window when unknown"
                        value=max_context
                        error=context_err
                        mono=true
                        hint="Each model uses the window its provider reports (OpenCode Go, OpenRouter, Google and LM Studio say). This is for models whose provider does not, like OpenAI's. Chats compact around 80% of the window."
                    />
                    <p class="field__note">{move || {
                        let model = store.chat_access.model.get();
                        let name = store.model_name(&model);
                        let window = super::store::short_tokens(store.context_window(&model));
                        if store.settings.with(|s| s.model_windows.contains_key(&model)) {
                            format!("Chats use {name}, which holds {window}, as its provider reports.")
                        } else {
                            format!("Chats use {name}, whose provider does not say, so it gets {window}.")
                        }
                    }}</p>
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
                <div class="choice-row choice-row--balanced" role="group" aria-label="Shell">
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
        STEP_LIMITS.0,
        STEP_LIMITS.1,
    );
    let (timeout_secs, timeout_err) = bind_u32_text(
        store.settings,
        |s| s.permissions.command_timeout_secs,
        |s, v| s.permissions.command_timeout_secs = v,
        COMMAND_SECONDS.0,
        COMMAND_SECONDS.1,
    );

    view! {
        <div class="permissions">
            <Panel
                title="Without asking"
                subtitle="For chats, and what new bots start with. Each bot can be changed on its own page."
            >
                <AccessModes
                    edit=store.chat_access.edit_freely
                    run=store.chat_access.run_freely
                    web=store.chat_access.web_freely
                />
            </Panel>

            <Panel
                title="Commands"
                subtitle="Lists that hold whatever mode is chosen above"
            >
                <div class="command-lists">
                    <CommandList
                        store=store
                        title="Always allowed"
                        line="Runs without asking when the command starts with one of these."
                        glyph=Glyph::Check
                        placeholder="npm test"
                        allowed=true
                    />
                    <CommandList
                        store=store
                        title="Never run"
                        line="Refused when the command has one of these, even in Full auto."
                        glyph=Glyph::Shield
                        placeholder="git push --force"
                        allowed=false
                    />
                </div>
            </Panel>

            <Panel title="Limits" subtitle="Hard lines the app holds to, whatever the mode">
                <div class="form">
                    <Setting
                        label="Keep edits inside allowed folders"
                        hint="The chat's folder and those listed on the Workspace tab."
                        on=workspace_only
                    />
                    <Setting
                        label="Send messages to people without asking"
                        hint="Email, chat and other messages sent in your name."
                        on=external_freely
                    />
                    <TextField
                        label="Steps before checking in"
                        value=max_steps
                        error=steps_err
                        mono=true
                        hint="It stops and asks whether to go on once a task takes this many steps."
                    />
                    <TextField
                        label="Command time limit, in seconds"
                        value=timeout_secs
                        error=timeout_err
                        mono=true
                        hint="A command still running after this is stopped."
                    />
                </div>
            </Panel>
        </div>
    }
}

/// A list of command patterns, with a field to add one.
#[component]
fn CommandList(
    store: Store,
    title: &'static str,
    line: &'static str,
    glyph: Glyph,
    placeholder: &'static str,
    /// The always-allowed list, or else the never-run one.
    allowed: bool,
) -> impl IntoView {
    let list = Memo::new(move |_| {
        store.settings.with(|s| {
            if allowed {
                s.permissions.allowed_commands.clone()
            } else {
                s.permissions.blocked_commands.clone()
            }
        })
    });
    let draft = RwSignal::new(String::new());
    let add = Callback::new(move |()| {
        let cmd = draft.get_untracked().trim().to_string();
        if cmd.is_empty() {
            return;
        }
        store.settings.update(|s| {
            let list = if allowed {
                &mut s.permissions.allowed_commands
            } else {
                &mut s.permissions.blocked_commands
            };
            if !list.contains(&cmd) {
                list.push(cmd);
            }
        });
        draft.set(String::new());
    });
    let field_label = if allowed {
        "Allow commands starting with"
    } else {
        "Never run commands with"
    };

    view! {
        <section class="command-list" aria-label=title>
            <h3 class="command-list__title">{title}</h3>
            <p class="command-list__line">{line}</p>
            <div class="files">
                <For each=move || list.get() key=|c| c.clone() let:cmd>
                    {
                        let remove_cmd = cmd.clone();
                        view! {
                            <Chip
                                label=cmd
                                icon=glyph
                                on_remove=Callback::new(move |()| {
                                    store.settings.update(|s| {
                                        let list = if allowed {
                                            &mut s.permissions.allowed_commands
                                        } else {
                                            &mut s.permissions.blocked_commands
                                        };
                                        list.retain(|c| c != &remove_cmd);
                                    });
                                })
                            />
                        }
                    }
                </For>
                <Show when=move || list.with(Vec::is_empty)>
                    <span class="command-list__empty">"None yet"</span>
                </Show>
            </div>
            <div class="inline-add">
                <TextField
                    label=field_label
                    hide_label=true
                    value=draft
                    placeholder=placeholder
                    icon=Glyph::Terminal
                    mono=true
                    on_submit=add
                />
                <Button
                    label="Add"
                    size=Size::Small
                    disabled=Signal::derive(move || draft.with(|v| v.trim().is_empty()))
                    on_press=add
                />
            </div>
        </section>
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
                    <div class="choice-row choice-row--balanced" role="group" aria-label="Web search provider">
                        {choices(&WEB_SEARCH_PROVIDERS, search_provider)}
                    </div>
                    {move || match search_provider.get() {
                        WebSearchProvider::Parallel => view! {
                            <p>"Free keyless web search via Parallel — no API key required."</p>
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
                                hint="Free daily tier at agent.tinyfish.ai/api-keys (powers TinySearch)."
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
                    <div class="choice-row choice-row--balanced" role="group" aria-label="Messaging channel">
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
            let changed = store.settings.with_untracked(|s| {
                s.mcp_servers
                    .iter()
                    .find(|m| m.id == id)
                    .is_some_and(|m| m.enabled != on)
            });
            if changed {
                store.settings.update(|s| {
                    if let Some(m) = s.mcp_servers.iter_mut().find(|m| m.id == id) {
                        m.enabled = on;
                    }
                });
            }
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
            <Disclose when=editing>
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
            </Disclose>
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
    let copied_note = crate::clipboard::CopyFeedback::new();
    let import_draft = RwSignal::new(String::new());
    let import_status = RwSignal::new(None::<Result<String, String>>);

    let copy_export = Callback::new(move |()| {
        let json = store
            .settings
            .with_untracked(|s| backend::export_settings_json(s, include_secrets.get_untracked()));
        copied_note.write(&json);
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
        store.clear_facts(super::store::MemorySelection::All);
        sure_memory.set(false);
    });

    let components = Callback::new(move |()| frame.go(View::Components));

    let updates = expect_context::<super::updates::Updates>();
    let check_updates = bind_bool(
        store.settings,
        |s| s.diagnostics.check_updates,
        |s, v| s.diagnostics.check_updates = v,
    );
    let look_now = Callback::new(move |()| updates.look(store, true));
    let get_update = Callback::new(move |()| updates.open());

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
                subtitle=format!("Nil Agent {}", super::updates::VERSION)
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
                title="Updates"
                subtitle=format!("This is Nil Agent {}", super::updates::VERSION)
                footer=move || view! {
                    <span class="panel__foot-note">{move || updates.said.get()}</span>
                    <Button
                        label=Signal::derive(move || {
                            if updates.looking.get() { "Looking…" } else { "Check now" }.to_string()
                        })
                        size=Size::Small
                        icon=Glyph::Refresh
                        disabled=Signal::derive(move || updates.looking.get())
                        on_press=look_now
                    />
                    {move || updates.found.get().map(|update| view! {
                        <Button
                            label=format!("Get {}", update.version)
                            tone=Tone::Primary
                            size=Size::Small
                            icon=Glyph::Download
                            on_press=get_update
                        />
                    })}
                }
            >
                <div class="form">
                    <Setting
                        label="Look for updates"
                        on=check_updates
                        hint="Once a day, asks GitHub for the newest release. Nothing about you is sent."
                    />
                </div>
            </Panel>

            <Panel
                title="Backup & portability"
                subtitle="Export or import settings as JSON"
                footer=move || view! {
                    <span class="panel__foot-note" role="status">
                        {move || copied_note.label("", "Copied settings JSON to clipboard.")}
                    </span>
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

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn settings_keys_wrap_while_unrelated_keys_pass_through() {
        let last = TABS.len() - 1;
        assert_eq!(next_tab(0, "ArrowLeft"), Some(last));
        assert_eq!(next_tab(last, "ArrowRight"), Some(0));
        assert_eq!(next_tab(3, "Home"), Some(0));
        assert_eq!(next_tab(4, "End"), Some(last));
        assert_eq!(next_tab(1, "Tab"), None);
    }
}
