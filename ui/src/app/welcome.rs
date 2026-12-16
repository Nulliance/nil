//! First run: choose a connection, a default model and a workspace. Appearance
//! and naming are optional; skipping still opens the ordinary chat screen.

use leptos::{html, prelude::*};

use super::{
    cards::{AccessModes, Setting},
    models,
    settings::{bind_copy, bind_string},
    store::Store,
    Frame, View,
};
use crate::{
    backend::{
        self, AppSettings, CLAUDE_CODE_ID, CODEX_ID, OPENCODE_GO_ID, REASONING_EFFORTS,
        RESPONSE_STYLES,
    },
    components::{
        brand_choices, choices, icon_choices, swatch_choices, transition, Brand, BrandMark, Button,
        Glyph, Model, ModelPicker, Panel, Size, State, Status, TextField, Tone,
    },
    theme::{Appearance, PALETTES, SKIN_CHOICES, THEME_CHOICES},
};

/// Where in the welcome someone is, in order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Connect,
    Model,
    Workspace,
}

const STAGES: [Stage; 3] = [Stage::Connect, Stage::Model, Stage::Workspace];
const STEP_NAMES: [&str; 3] = ["Connection", "Model", "Workspace"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Apps,
    Local,
    Cloud,
}

const SOURCES: [(&str, Glyph, Source); 3] = [
    ("Apps", Glyph::Terminal, Source::Apps),
    ("Local", Glyph::Machine, Source::Local),
    ("API key", Glyph::Key, Source::Cloud),
];

fn place(stage: Stage) -> usize {
    STAGES.iter().position(|s| *s == stage).unwrap_or_default()
}

/// Cloud providers that need nothing but a key. A custom endpoint also needs an
/// address, so it is set up in Settings.
const CLOUD: [(&str, Brand, &str); 4] = [
    ("Anthropic", models::CLAUDE, "anthropic"),
    ("OpenAI", models::GPT, "openai"),
    ("Google", models::GEMINI, "google"),
    ("OpenCode Go", models::OPENCODE, OPENCODE_GO_ID),
];

/// Limit the next step to the chosen connection, even when another server
/// is discovered in the background. A failed or pending test is not a pass.
fn usable(store: Store, steps: Steps) -> Vec<Model> {
    let source = steps.source.get();
    let provider = steps.provider.get();
    let ready = |id: &str| {
        store
            .settings
            .with(|s| s.providers.iter().any(|p| p.id == id && p.is_configured()))
            && match store.check_status(id) {
                Some(check) => check.state == State::Idle,
                None => source == Source::Cloud && id != OPENCODE_GO_ID,
            }
    };
    let catalog = store.all_models().get();
    let local = store.discovered_local_models.get();
    catalog
        .iter()
        .filter(
            |model| match (source, models::provider_id_for(&catalog, &model.id)) {
                (Source::Local, None) => {
                    local.contains(&model.id)
                        && store
                            .check_status("local")
                            .is_none_or(|c| c.state == State::Idle)
                }
                (Source::Apps, Some(id)) if matches!(id, CODEX_ID | CLAUDE_CODE_ID) => ready(id),
                (Source::Cloud, Some(id)) if id == provider => ready(id),
                _ => false,
            },
        )
        .cloned()
        .collect()
}

/// Moving between steps, and which way, so that each arrives from that side.
#[derive(Clone, Copy)]
struct Steps {
    stage: RwSignal<Stage>,
    source: RwSignal<Source>,
    provider: RwSignal<&'static str>,
    forward: RwSignal<bool>,
}

impl Steps {
    fn go(&self, to: Stage) -> Callback<()> {
        let steps = *self;
        Callback::new(move |()| {
            steps
                .forward
                .set(place(to) > place(steps.stage.get_untracked()));
            steps.stage.set(to);
        })
    }
}

#[component]
pub fn Welcome(store: Store, frame: Frame, appearance: Appearance) -> impl IntoView {
    let steps = Steps {
        stage: RwSignal::new(Stage::Connect),
        source: RwSignal::new(Source::Apps),
        provider: RwSignal::new(CLOUD[0].2),
        forward: RwSignal::new(true),
    };
    // The welcome gives way to the app the way one page gives way to another
    let finish = Callback::new(move |()| {
        transition(move || {
            store.settings.update(|s| s.onboarded = true);
            store.welcoming.set(false);
            frame.show(View::Chats);
        });
    });
    let now = Memo::new(move |_| place(steps.stage.get()));
    let available = Memo::new(move |_| usable(store, steps));

    let setup = NodeRef::<html::Main>::new();
    let progress = NodeRef::<html::Div>::new();
    Effect::new(move |last: Option<Stage>| {
        let step = steps.stage.get();
        if last.is_some_and(|before| before != step) {
            if let Some(el) = progress.get_untracked() {
                let _ = el.focus();
            }
            if let Some(el) = setup.get_untracked() {
                el.set_scroll_top(0);
            }
        }
        step
    });

    view! {
        <main class="welcome" node_ref=setup>
            <div class="welcome__plate">
                <header class="welcome__head">
                    <h1 class="welcome__title">
                        <span class="welcome__hello">"Welcome to"</span>
                        <span class="logo__name">"Nil Agent"</span>
                    </h1>
                    <div
                        class="welcome__progress"
                        node_ref=progress
                        tabindex="-1"
                        role="progressbar"
                        aria-label="Setup"
                        aria-valuemin="1"
                        aria-valuemax=STAGES.len().to_string()
                        aria-valuenow=move || (now.get() + 1).to_string()
                        aria-valuetext=move || format!("Step {} of {}: {}", now.get() + 1, STAGES.len(), STEP_NAMES[now.get()])
                    >
                        {STEP_NAMES.into_iter().enumerate()
                            .map(|(index, name)| view! {
                                <span
                                    class="welcome__seg"
                                    class:is-done=move || index < now.get()
                                    class:is-current=move || index == now.get()
                                >{name}</span>
                            })
                            .collect_view()}
                    </div>
                </header>
                {move || {
                    let body = match steps.stage.get() {
                        Stage::Connect => view! { <Connect store=store steps=steps available=available finish=finish /> }.into_any(),
                        Stage::Model => view! { <ChooseModel store=store steps=steps available=available appearance=appearance /> }.into_any(),
                        Stage::Workspace => view! { <ChooseFolder store=store steps=steps finish=finish /> }.into_any(),
                    };
                    view! {
                        <div class="welcome__stage" class:is-back=move || !steps.forward.get_untracked()>
                            {body}
                        </div>
                    }
                }}
            </div>
        </main>
    }
}

/// What to be called, and how the app looks. Every choice shows at once.
#[component]
fn Look(store: Store, appearance: Appearance) -> impl IntoView {
    let name = bind_string(
        store.settings,
        |s| s.user_name.clone(),
        |s, v| s.user_name = v,
    );

    view! {
        <details class="welcome__more">
            <summary>"Name and appearance"</summary>
            <div class="welcome__body">
                <section class="welcome__part" aria-label="Name">
                    <TextField
                        label="What should Nil call you?"
                        value=name
                        placeholder="Your name"
                    />
                </section>
                <section class="welcome__part" aria-label="Theme">
                    <h2 class="welcome__label">"Theme"</h2>
                    <div class="choice-row" role="group" aria-label="Theme">
                        {icon_choices(&THEME_CHOICES, appearance.theme)}
                    </div>
                    <p class="welcome__hint">"System follows your computer’s appearance."</p>
                </section>
                <section class="welcome__part" aria-label="Color">
                    <h2 class="welcome__label">"Color"</h2>
                    <div class="choice-row" role="group" aria-label="Color">
                        {swatch_choices(&PALETTES, appearance.palette)}
                    </div>
                </section>
                <section class="welcome__part" aria-label="Skin">
                    <h2 class="welcome__label">"Skin"</h2>
                    <div class="choice-row" role="group" aria-label="Skin">
                        {icon_choices(&SKIN_CHOICES, appearance.skin)}
                    </div>
                    <p class="welcome__hint">
                        {move || match appearance.skin.get() {
                            crate::theme::Skin::Modern => "Neutral surfaces and hairline borders.",
                            crate::theme::Skin::Classic => "Lit plates and light along the edges.",
                        }}
                    </p>
                </section>
            </div>
        </details>
    }
}

#[component]
fn Connect(
    store: Store,
    steps: Steps,
    available: Memo<Vec<Model>>,
    finish: Callback<()>,
) -> impl IntoView {
    let next = steps.go(Stage::Model);
    view! {
        <Panel
            title="Connect a model"
            subtitle="Choose how you want to run your chats."
            footer=move || view! {
                <Button label="Skip setup" tone=Tone::Quiet on_press=finish />
                <Button
                    label="Continue"
                    tone=Tone::Primary
                    disabled=Signal::derive(move || available.with(Vec::is_empty))
                    on_press=next
                />
            }
        >
            <div class="welcome__body">
                <div class="choice-row welcome__sources" role="group" aria-label="Connection type">
                    {icon_choices(&SOURCES, steps.source)}
                </div>
                {move || match steps.source.get() {
                    Source::Apps => view! {
                        <section class="welcome__part" aria-label="Installed apps">
                            <SignedInApp store=store id=CODEX_ID brand=models::CODEX hint="Use your ChatGPT account." />
                            <SignedInApp store=store id=CLAUDE_CODE_ID brand=models::CLAUDE_CODE hint="Use your Claude account." />
                            <p class="welcome__hint">
                                "Sign in to the command-line app on this computer, then switch it on here."
                            </p>
                        </section>
                    }.into_any(),
                    Source::Local => view! { <LocalServer store=store /> }.into_any(),
                    Source::Cloud => view! {
                        <section class="welcome__part welcome__cloud" aria-label="Cloud provider">
                            <div class="choice-row welcome__providers" role="group" aria-label="Provider">
                                {brand_choices(&CLOUD, steps.provider)}
                            </div>
                            {move || view! { <CloudKey store=store id=steps.provider.get() /> }}
                        </section>
                    }.into_any(),
                }}
            </div>
        </Panel>
    }
}

#[component]
fn LocalServer(store: Store) -> impl IntoView {
    // Startup already probes the configured address if discovery is enabled.
    let check = Memo::new(move |_| store.check_status("local"));
    let state = Signal::derive(move || check.get().map_or(State::Idle, |c| c.state));
    let message = Signal::derive(move || match check.get() {
        Some(c) => c.message,
        None if !backend::is_tauri() => "Local discovery requires the desktop app.".into(),
        None => "Start your server, then check for models.".into(),
    });
    let test = Callback::new(move |()| store.test_local_server());
    view! {
        <section class="welcome__part" aria-label="Local server">
            <h3 class="welcome__label">"Server address"</h3>
            <code class="welcome__address">{move || store.settings.with(|s| s.local_server.base_url.clone())}</code>
            <div class="welcome__row">
                <Status state=state label=message />
                <Button
                    label="Check server"
                    size=Size::Small
                    icon=Glyph::Refresh
                    disabled=Signal::derive(move || state.get() == State::Working)
                    on_press=test
                />
            </div>
            <p class="welcome__hint">"Using a different address? Skip setup and open Settings → Providers."</p>
        </section>
    }
}

/// Bind both the secret and its visibility to one provider. Switching providers
/// mounts a fresh, masked input instead of repurposing the previous one.
#[component]
fn CloudKey(store: Store, id: &'static str) -> impl IntoView {
    let key = RwSignal::new(store.settings.with_untracked(|s| {
        s.providers
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.api_key.clone())
            .unwrap_or_default()
    }));
    Effect::new(move |_| {
        let typed = key.get();
        let changed = store
            .settings
            .with_untracked(|s| s.providers.iter().any(|p| p.id == id && p.api_key != typed));
        if changed {
            store.invalidate_check(id);
            store.settings.update(|s| {
                if let Some(p) = s.providers.iter_mut().find(|p| p.id == id) {
                    p.enabled = !typed.trim().is_empty();
                    p.api_key = typed;
                }
            });
        }
    });
    let check = Memo::new(move |_| store.check_status(id));
    let state = Signal::derive(move || check.get().map_or(State::Idle, |c| c.state));
    let empty = Signal::derive(move || key.with(|k| k.trim().is_empty()));
    let message = Signal::derive(move || match check.get() {
        Some(c)
            if id == OPENCODE_GO_ID
                && c.state == State::Idle
                && store.go_models.with(Vec::is_empty) =>
        {
            "No models returned. Check the key and try again.".into()
        }
        Some(c) => c.message,
        None if empty.get() => "Use a key from this provider.".into(),
        None if id == OPENCODE_GO_ID => "Test the key to load your models.".into(),
        None => "Key entered. Test it or continue.".into(),
    });
    let blocked = Signal::derive(move || empty.get() || state.get() == State::Working);
    let test = Callback::new(move |()| {
        if !blocked.get_untracked() {
            store.test_provider(id.to_string());
        }
    });

    view! {
        <TextField label="API key" value=key icon=Glyph::Key secret=true mono=true on_submit=test />
        <div class="welcome__row">
            <p class="welcome__hint" role="status" class:is-fault=move || state.get() == State::Fault>{move || message.get()}</p>
            <Button label="Test key" size=Size::Small disabled=blocked on_press=test />
        </div>
    }
}

/// The model new chats use, and how it answers.
#[component]
fn ChooseModel(
    store: Store,
    steps: Steps,
    available: Memo<Vec<Model>>,
    appearance: Appearance,
) -> impl IntoView {
    let models: Signal<Vec<Model>> = available.into();
    // Starts on a model that can answer
    let chosen = store.chat_access.model;
    Effect::new(move |_| {
        let all = models.get();
        let current = chosen.get_untracked();
        if !all.iter().any(|m| m.id == current) {
            if let Some(first) = all.first() {
                chosen.set(first.id.clone());
            }
        }
    });
    let choice = store.choice_of(models, chosen);
    let reasoning = bind_copy(store.settings, |s| s.reasoning, |s, v| s.reasoning = v);
    // Keep the highlighted level consistent with the picker when switching
    // from an optional-reasoning model to one whose lowest level is Low.
    Effect::new(move |_| {
        let id = chosen.get();
        models.with(|all| {
            if let Some(model) = all.iter().find(|m| m.id == id) {
                if let Some(&first) = model.efforts.first() {
                    if !model.efforts.contains(&reasoning.get_untracked()) {
                        reasoning.set(first);
                    }
                }
            }
        });
    });
    let style = bind_copy(
        store.settings,
        |s| s.response_style,
        |s, v| s.response_style = v,
    );
    let back = steps.go(Stage::Connect);
    let next = steps.go(Stage::Workspace);

    view! {
        <Panel
            title="Choose a model"
            subtitle="You can switch models in any chat."
            footer=move || view! {
                <Button label="Back" tone=Tone::Quiet on_press=back />
                <Button label="Continue" tone=Tone::Primary disabled=Signal::derive(move || available.with(Vec::is_empty)) on_press=next />
            }
        >
            <div class="welcome__body">
                <section class="welcome__part welcome__line" aria-label="Default model">
                    <div>
                        <h2 class="welcome__label">"Default model"</h2>
                        <p class="welcome__hint">
                            {move || match models.with(Vec::len) {
                                0 => "Go back and check the connection.".to_string(),
                                1 => "1 model available".to_string(),
                                n => format!("{n} models available"),
                            }}
                        </p>
                    </div>
                    <ModelPicker choice=choice framed=true />
                </section>
                {move || {
                    let supported = models.with(|all| all.iter()
                        .find(|model| model.id == chosen.get())
                        .map_or(&[][..], |model| model.efforts));
                    let options = REASONING_EFFORTS.into_iter().filter(|(_, effort)| supported.contains(effort)).collect::<Vec<_>>();
                    (!options.is_empty()).then(|| view! {
                        <section class="welcome__part welcome__line" aria-label="Thinking">
                            <h2 class="welcome__label">"Thinking"</h2>
                            <div class="choice-row" role="group" aria-label="Thinking">
                                {choices(&options, reasoning)}
                            </div>
                        </section>
                    })
                }}
                <section class="welcome__part welcome__line" aria-label="Answers">
                    <h2 class="welcome__label">"Response style"</h2>
                    <div class="choice-row" role="group" aria-label="Answers">
                        {choices(&RESPONSE_STYLES, style)}
                    </div>
                </section>
                <Look store=store appearance=appearance />
            </div>
        </Panel>
    }
}

/// A program on this machine with its own sign-in, switched on here and looked
/// for at once.
#[component]
fn SignedInApp(store: Store, id: &'static str, brand: Brand, hint: &'static str) -> impl IntoView {
    let saved = move |s: &AppSettings| s.providers.iter().any(|p| p.id == id && p.enabled);
    let on = RwSignal::new(store.settings.with_untracked(saved));
    Effect::new(move |_| {
        let now = store.settings.with(saved);
        if on.get_untracked() != now {
            on.set(now);
        }
    });
    Effect::new(move |_| {
        let want = on.get();
        if store.settings.with_untracked(saved) != want {
            store.invalidate_check(id);
            store.settings.update(|s| {
                if let Some(p) = s.providers.iter_mut().find(|p| p.id == id) {
                    p.enabled = want;
                }
            });
            if want {
                store.test_provider(id.to_string());
            }
        }
    });
    let name = store.settings.with_untracked(|s| {
        s.providers
            .iter()
            .find(|p| p.id == id)
            .map_or_else(|| id.to_string(), |p| p.name.clone())
    });
    let check = Memo::new(move |_| store.check_status(id));
    let retry = Callback::new(move |()| store.test_provider(id.to_string()));
    view! {
        <div class="welcome__app">
            <BrandMark brand=Some(brand) />
            <Setting label=name hint=hint on=on />
            <Show when=move || on.get() && check.with(Option::is_some)>
                <div class="welcome__row">
                    <Status
                        state=Signal::derive(move || check.get().map_or(State::Idle, |c| c.state))
                        label=Signal::derive(move || check.get().map(|c| c.message).unwrap_or_default())
                    />
                    <Show when=move || check.get().is_some_and(|c| c.state == State::Fault)>
                        <Button label="Retry" size=Size::Small icon=Glyph::Refresh on_press=retry />
                    </Show>
                </div>
            </Show>
        </div>
    }
}

/// Where new chats work: the folder their files are read from and written to.
#[component]
fn ChooseFolder(store: Store, steps: Steps, finish: Callback<()>) -> impl IntoView {
    let folder = bind_string(
        store.settings,
        |s| s.default_workspace.clone(),
        |s, v| s.default_workspace = v,
    );
    let browse = Callback::new(move |()| {
        store.pick_folder_into(Callback::new(move |path| folder.set(path)));
    });
    let empty = Signal::derive(move || folder.with(|f| f.trim().is_empty()));
    let start = Callback::new(move |()| {
        if !empty.get_untracked() {
            finish.run(());
        }
    });
    let back = steps.go(Stage::Model);

    view! {
        <Panel
            title="Set up your workspace"
            subtitle="Choose a folder and what Nil can do without asking."
            footer=move || view! {
                <Button label="Back" tone=Tone::Quiet on_press=back />
                <Button
                    label="Start chatting"
                    tone=Tone::Primary
                    disabled=empty
                    on_press=start
                />
            }
        >
            <div class="welcome__body">
                <div class="inline-add">
                    <TextField
                        label="Workspace folder"
                        value=folder
                        icon=Glyph::Folder
                        mono=true
                    />
                    <Show when=move || store.backend_connected.get()>
                        <Button label="Browse" size=Size::Small on_press=browse />
                    </Show>
                </div>
                <AccessModes
                    edit=store.chat_access.edit_freely
                    run=store.chat_access.run_freely
                    web=store.chat_access.web_freely
                />
            </div>
        </Panel>
    }
}
