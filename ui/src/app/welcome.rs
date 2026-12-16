//! The first thing someone new sees: how the app looks, a model to talk to, how
//! it answers, what it may do on its own, and where it works. It stands in place
//! of the app until it is finished or skipped, and is not shown again.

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
        brand_choices, choices, icon_choices, swatch_choices, transition, Brand, Button, Glyph, Model,
        ModelPicker, Panel, Size, State, Status, TextField, Tone,
    },
    theme::{Appearance, PALETTES, SKIN_CHOICES, THEME_CHOICES},
};

/// Where in the welcome someone is, in order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Look,
    Connect,
    Model,
    Freedom,
    Folder,
}

const STAGES: [Stage; 5] = [
    Stage::Look,
    Stage::Connect,
    Stage::Model,
    Stage::Freedom,
    Stage::Folder,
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

/// The models that can answer now: local ones the server has, and those of
/// cloud providers with a key.
fn usable(store: Store) -> Vec<Model> {
    let catalog = store.all_models().get();
    let local = store.discovered_local_models.get();
    let providers = store.settings.with(|s| s.providers.clone());
    catalog
        .iter()
        .filter(|model| match models::provider_id_for(&catalog, &model.id) {
            None => local.contains(&model.id),
            Some(id) => providers.iter().any(|p| p.id == id && p.is_configured()),
        })
        .cloned()
        .collect()
}

/// Whether anything can answer yet.
fn connected(store: Store) -> bool {
    !store.discovered_local_models.with(Vec::is_empty)
        || store
            .settings
            .with(|s| s.providers.iter().any(|p| p.is_configured()))
}

/// Moving between steps, and which way, so that each arrives from that side.
#[derive(Clone, Copy)]
struct Steps {
    stage: RwSignal<Stage>,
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
        stage: RwSignal::new(Stage::Look),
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
                    <p class="welcome__lede">"Set up your workspace or skip ahead to chat."</p>
                </header>
                <div class="welcome__progress">
                    <div
                        class="welcome__bar"
                        node_ref=progress
                        tabindex="-1"
                        role="progressbar"
                        aria-label="Setup"
                        aria-valuemin="1"
                        aria-valuemax=STAGES.len().to_string()
                        aria-valuenow=move || (now.get() + 1).to_string()
                    >
                        {(0..STAGES.len())
                            .map(|index| view! {
                                <span
                                    class="welcome__seg"
                                    class:is-done=move || index < now.get()
                                    class:is-current=move || index == now.get()
                                ></span>
                            })
                            .collect_view()}
                    </div>
                    <span class="welcome__where">
                        {move || format!("Step {} of {}", now.get() + 1, STAGES.len())}
                    </span>
                </div>
                {move || {
                    let body = match steps.stage.get() {
                        Stage::Look => view! { <Look store=store appearance=appearance steps=steps finish=finish /> }.into_any(),
                        Stage::Connect => view! { <Connect store=store steps=steps /> }.into_any(),
                        Stage::Model => view! { <ChooseModel store=store steps=steps /> }.into_any(),
                        Stage::Freedom => view! { <Freedom store=store steps=steps /> }.into_any(),
                        Stage::Folder => view! { <ChooseFolder store=store steps=steps finish=finish /> }.into_any(),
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
fn Look(store: Store, appearance: Appearance, steps: Steps, finish: Callback<()>) -> impl IntoView {
    let name = bind_string(
        store.settings,
        |s| s.user_name.clone(),
        |s, v| s.user_name = v,
    );
    let next = steps.go(Stage::Connect);

    view! {
        <Panel
            title="Make it yours"
            subtitle="Preview your changes here. You can adjust them later in Settings."
            footer=move || view! {
                <Button label="Skip setup" tone=Tone::Quiet size=Size::Small on_press=finish />
                <Button label="Continue" tone=Tone::Primary size=Size::Small on_press=next />
            }
        >
            <div class="welcome__body">
                <section class="welcome__part" aria-label="Name">
                    <TextField
                        label="What should it call you?"
                        value=name
                        placeholder="Your name"
                        autofocus=true
                        on_submit=next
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
                    <p class="welcome__hint">"Each color works in both light and dark mode."</p>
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
        </Panel>
    }
}

/// A model on this machine, or a key for a cloud provider.
#[component]
fn Connect(store: Store, steps: Steps) -> impl IntoView {
    // Looks for a local server straight away, unless one has been found
    if store.discovered_local_models.with_untracked(Vec::is_empty) {
        store.test_local_server();
    }
    let local_count = Memo::new(move |_| store.discovered_local_models.with(Vec::len));
    let local_check = Memo::new(move |_| store.check_status("local"));
    let local_state = Signal::derive(move || match local_check.get() {
        Some(check) if check.state == State::Working => State::Working,
        _ if local_count.get() > 0 => State::Idle,
        Some(check) => check.state,
        None => State::Idle,
    });
    let local_label = Signal::derive(move || match (local_count.get(), local_check.get()) {
        (_, Some(check)) if check.state == State::Working => "Looking for a local server…".into(),
        (0, _) if !backend::is_tauri() => "Local models are found by the desktop app".into(),
        (0, _) => "No local server found at the usual address".into(),
        (1, _) => "Found 1 local model".into(),
        (n, _) => format!("Found {n} local models"),
    });
    let look_again = Callback::new(move |()| store.test_local_server());

    // The key shown is the chosen provider's, and what is typed is saved to it
    let provider = RwSignal::new(CLOUD[0].2);
    let key = RwSignal::new(String::new());
    Effect::new(move |_| {
        let id = provider.get();
        let saved = store.settings.with_untracked(|s| {
            s.providers
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.api_key.clone())
                .unwrap_or_default()
        });
        key.set(saved);
    });
    Effect::new(move |_| {
        let typed = key.get();
        let id = provider.get_untracked();
        let changed = store.settings.with_untracked(|s| {
            s.providers
                .iter()
                .find(|p| p.id == id)
                .is_some_and(|p| p.api_key != typed)
        });
        if changed {
            store.settings.update(|s| {
                if let Some(p) = s.providers.iter_mut().find(|p| p.id == id) {
                    p.enabled = !typed.trim().is_empty();
                    p.api_key = typed;
                }
            });
        }
    });
    let check = Memo::new(move |_| store.check_status(provider.get()));
    let key_state = Signal::derive(move || check.get().map_or(State::Idle, |c| c.state));
    let key_label = Signal::derive(move || match check.get() {
        Some(c) => c.message,
        None if key.with(|k| k.trim().is_empty()) => "Paste a key to use this provider".into(),
        None => "Key saved · test it to be sure".into(),
    });
    let has_key = Signal::derive(move || !key.with(|k| k.trim().is_empty()));
    let test = Callback::new(move |()| store.test_provider(provider.get_untracked().to_string()));

    let ready = Signal::derive(move || connected(store));
    let back = steps.go(Stage::Look);
    let later = steps.go(Stage::Freedom);
    let next = steps.go(Stage::Model);

    view! {
        <Panel
            title="Connect a model"
            subtitle="One on this machine, an app you already pay for, or a cloud API key"
            footer=move || view! {
                <Button label="Back" tone=Tone::Quiet size=Size::Small on_press=back />
                <Show when=move || !ready.get()>
                    <Button label="Set up later" tone=Tone::Quiet size=Size::Small on_press=later />
                </Show>
                <Button
                    label="Continue"
                    tone=Tone::Primary
                    size=Size::Small
                    disabled=Signal::derive(move || !ready.get())
                    on_press=next
                />
            }
        >
            <div class="welcome__body">
                <section class="welcome__part" aria-label="On this machine">
                    <h2 class="welcome__label">"On this machine"</h2>
                    <div class="welcome__row">
                        <Status state=local_state label=local_label />
                        <Button
                            label="Look again"
                            tone=Tone::Quiet
                            size=Size::Small
                            icon=Glyph::Refresh
                            on_press=look_again
                        />
                    </div>
                    <p class="welcome__hint">
                        "Free and private. Ollama is looked for at localhost:11434; LM Studio, vLLM and llama.cpp are set up in Settings."
                    </p>
                </section>
                <section class="welcome__part" aria-label="Apps you are signed in to">
                    <h2 class="welcome__label">"Apps you are signed in to"</h2>
                    <SignedInApp store=store id=CLAUDE_CODE_ID hint="Your Claude plan, through the Claude Code app" />
                    <SignedInApp store=store id=CODEX_ID hint="Your ChatGPT plan, through the Codex app" />
                    <p class="welcome__hint">
                        "Runs the official program under your own sign-in, which Nil Agent never reads or copies."
                    </p>
                </section>
                <section class="welcome__part" aria-label="In the cloud">
                    <h2 class="welcome__label">"In the cloud"</h2>
                    <div class="choice-row" role="group" aria-label="Provider">
                        {brand_choices(&CLOUD, provider)}
                    </div>
                    <TextField
                        label="API key"
                        value=key
                        icon=Glyph::Key
                        secret=true
                        mono=true
                        on_submit=test
                    />
                    <div class="welcome__row">
                        <Status state=key_state label=key_label />
                        <Button
                            label="Test"
                            size=Size::Small
                            disabled=Signal::derive(move || !has_key.get())
                            on_press=test
                        />
                    </div>
                    <p class="welcome__hint">"Keys stay on this machine and go only to their provider."</p>
                </section>
            </div>
        </Panel>
    }
}

/// The model new chats use, and how it answers.
#[component]
fn ChooseModel(store: Store, steps: Steps) -> impl IntoView {
    let models_memo = Memo::new(move |_| usable(store));
    let models: Signal<Vec<crate::components::Model>> = models_memo.into();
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
    let style = bind_copy(
        store.settings,
        |s| s.response_style,
        |s, v| s.response_style = v,
    );
    let back = steps.go(Stage::Connect);
    let next = steps.go(Stage::Freedom);

    view! {
        <Panel
            title="Choose a model"
            subtitle="New chats start with it. You can switch any time from the message box."
            footer=move || view! {
                <Button label="Back" tone=Tone::Quiet size=Size::Small on_press=back />
                <Button label="Continue" tone=Tone::Primary size=Size::Small on_press=next />
            }
        >
            <div class="welcome__body">
                <section class="welcome__part" aria-label="Default model">
                    <div class="welcome__row">
                        <h2 class="welcome__label">"Default model"</h2>
                        <ModelPicker choice=choice framed=true />
                    </div>
                    <p class="welcome__hint">
                        {move || match models.with(Vec::len) {
                            1 => "1 model is ready to use.".to_string(),
                            n => format!("{n} models are ready to use."),
                        }}
                    </p>
                </section>
                <section class="welcome__part" aria-label="Thinking">
                    <h2 class="welcome__label">"Thinking"</h2>
                    <div class="choice-row" role="group" aria-label="Thinking">
                        {choices(&REASONING_EFFORTS, reasoning)}
                    </div>
                    <p class="welcome__hint">"More thinking is slower, and better at hard problems. Models that cannot think ignore it."</p>
                </section>
                <section class="welcome__part" aria-label="Answers">
                    <h2 class="welcome__label">"Answers"</h2>
                    <div class="choice-row" role="group" aria-label="Answers">
                        {choices(&RESPONSE_STYLES, style)}
                    </div>
                    <p class="welcome__hint">"Focused keeps to the point; Creative tries more ideas."</p>
                </section>
            </div>
        </Panel>
    }
}

/// What it may do without asking first.
#[component]
fn Freedom(store: Store, steps: Steps) -> impl IntoView {
    let back = Callback::new(move |()| {
        let to = if connected(store) {
            Stage::Model
        } else {
            Stage::Connect
        };
        steps.go(to).run(());
    });
    let next = steps.go(Stage::Folder);

    view! {
        <Panel
            title="What it does on its own"
            subtitle="Anything else, it asks you first"
            footer=move || view! {
                <Button label="Back" tone=Tone::Quiet size=Size::Small on_press=back />
                <Button label="Continue" tone=Tone::Primary size=Size::Small on_press=next />
            }
        >
            <div class="welcome__body">
                <AccessModes
                    edit=store.chat_access.edit_freely
                    run=store.chat_access.run_freely
                    web=store.chat_access.web_freely
                />
                <p class="welcome__hint">
                    "Can be changed any time in Settings. Each bot has its own permissions too."
                </p>
            </div>
        </Panel>
    }
}

/// A program on this machine with its own sign-in, switched on here and looked
/// for at once.
#[component]
fn SignedInApp(store: Store, id: &'static str, hint: &'static str) -> impl IntoView {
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
            store.settings.update(|s| {
                if let Some(p) = s.providers.iter_mut().find(|p| p.id == id) {
                    p.enabled = want;
                }
            });
        }
    });
    Effect::new(move |was_on: Option<bool>| {
        let now = on.get();
        if now && was_on == Some(false) {
            store.test_provider(id.to_string());
        }
        now
    });
    let name = store.settings.with_untracked(|s| {
        s.providers
            .iter()
            .find(|p| p.id == id)
            .map_or_else(|| id.to_string(), |p| p.name.clone())
    });
    let check = Memo::new(move |_| store.check_status(id));
    view! {
        <Setting label=format!("Use {name}") hint=hint on=on />
        <Show when=move || on.get() && check.with(Option::is_some)>
            <Status
                state=Signal::derive(move || check.get().map_or(State::Idle, |c| c.state))
                label=Signal::derive(move || check.get().map(|c| c.message).unwrap_or_default())
            />
        </Show>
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
    let back = steps.go(Stage::Freedom);

    view! {
        <Panel
            title="Choose a folder"
            subtitle="New chats work here: it is where they read and write files"
            footer=move || view! {
                <Button label="Back" tone=Tone::Quiet size=Size::Small on_press=back />
                <Button
                    label="Start chatting"
                    tone=Tone::Primary
                    size=Size::Small
                    icon=Glyph::Send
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
                        autofocus=true
                        on_submit=start
                    />
                    <Show when=move || store.backend_connected.get()>
                        <Button label="Browse" size=Size::Small on_press=browse />
                    </Show>
                </div>
                <p class="welcome__hint">"Each chat can use a different folder from its Details."</p>
            </div>
        </Panel>
    }
}
