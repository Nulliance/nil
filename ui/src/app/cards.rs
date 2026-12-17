//! Pieces that more than one screen is built from.

use leptos::prelude::*;

use super::{
    models,
    rail::{ContextMenu, Target},
    settings::SettingsTab,
    store::{Answer, Store, Talk},
    Frame,
};
use crate::components::{
    option_cards, Button, Glyph, Mark, MarkdownLine, ModelChoice, ModelPicker, Panel, Row, Size, State, Switch,
    Tone,
};

/// The heading of a tab. Every one is set the same way, at the top of the page
/// and flush with what is under it.
#[component]
pub fn PageHead(
    #[prop(into)] title: Signal<String>,
    #[prop(into)] subtitle: Signal<String>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <header class="page-head">
            <div class="page-head__titles">
                <h1>{move || title.get()}</h1>
                <p role="status">{move || subtitle.get()}</p>
            </div>
            {children.map(|children| children())}
        </header>
    }
}

/// The bar across the top of an open conversation.
#[component]
pub fn Header(
    #[prop(into)] title: Signal<String>,
    #[prop(into)] subtitle: Signal<String>,
    /// Leads with a bot's mark, or a group's.
    #[prop(optional_no_strip)]
    mark: Option<Mark>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <header class="head">
            {mark.map(|mark| mark.draw(true, Signal::stored(State::Idle)))}
            <div class="head__titles">
                <h1 title=move || title.get()>{move || title.get()}</h1>
                <p title=move || subtitle.get()>{move || subtitle.get()}</p>
            </div>
            {children.map(|children| children())}
        </header>
    }
}

/// A heading over a group of things.
#[component]
pub fn Group(#[prop(into)] name: String, children: Children) -> impl IntoView {
    view! {
        <section class="group" aria-label=name.clone()>
            <h2 class="group__heading">{name.clone()}</h2>
            {children()}
        </section>
    }
}

/// What a conversation is up to, in a word or three.
pub fn state_word(state: State) -> &'static str {
    match state {
        State::Idle => "Ready",
        State::Working => "Working",
        State::Waiting => "Waiting for you",
        State::Fault => "Needs fixing",
    }
}

/// One chat or bot: what it is, where it stands, and what can be done about it.
/// Cards are redrawn when the state changes, so give them it as part of the key.
#[component]
pub fn SessionCard(store: Store, frame: Frame, id: u32, state: State) -> impl IntoView {
    let (bot, group) = untrack(|| store.read(id, |s| (s.bot, s.group.is_some())));
    let when = Memo::new(move |_| store.session_when(id));
    // A bot or group goes by its name; a chat by what it is about (reactive to live renames)
    let title = Signal::derive(move || match bot {
        Some(bot) => store.bot_name(bot),
        None if group => store.group_name(id),
        None => store.read(id, |s| s.title.clone()),
    });
    let about = Signal::derive(move || match bot {
        Some(bot) => store.bot_kind(bot).to_string(),
        None if group => format!("Group · {}", store.names(id)),
        None => format!("Chat · {}", store.read(id, |s| s.place().to_string())),
    });
    let standing = Memo::new(move |_| store.standing(id));
    // More than one pending request may remain in the same Waiting state.
    // Bind buttons to the same current entry as the displayed question.
    let request = Memo::new(move |_| {
        store.read(id, |s| s.request().map(|(entry, request)| (entry, request.edits)))
    });
    let open = Callback::new(move |()| frame.open_session(store, id));
    // Right-clicked, a card offers what its row in the sidebar does
    let target = match bot {
        Some(bot) => Target::Bot(bot),
        None if group => Target::Group(id),
        None => Target::Chat(id),
    };
    let menu = Callback::new(move |at| frame.menu.set(Some(ContextMenu { target, at })));

    let action = move || match state {
        State::Waiting => match request.get() {
            // A change to files is allowed where the change can be seen
            Some((_, true)) => view! {
                <Button label="Review" tone=Tone::Primary size=Size::Small on_press=open />
            }
            .into_any(),
            // Anything else is shown whole on the card, so it can be answered here
            Some((entry, false)) => {
                let deny = Callback::new(move |()| store.answer(id, entry, Answer::Declined));
                let allow = Callback::new(move |()| store.answer(id, entry, Answer::Allowed));
                view! {
                    <Button label="Not now" tone=Tone::Quiet size=Size::Small on_press=deny />
                    <Button label="Allow once" tone=Tone::Primary size=Size::Small on_press=allow />
                }
                .into_any()
            }
            None => ().into_any(),
        },
        State::Fault => {
            let retry = Callback::new(move |()| store.retry(id));
            view! { <Button label="Try again" size=Size::Small on_press=retry /> }.into_any()
        }
        State::Working => {
            let stop = Callback::new(move |()| store.stop(id));
            view! { <Button label="Stop" tone=Tone::Working size=Size::Small on_press=stop /> }
                .into_any()
        }
        State::Idle => view! {
            <Show when=move || !when.with(String::is_empty)>
                <span class="card__when">{move || when.get()}</span>
            </Show>
        }
        .into_any(),
    };

    view! {
        <Panel
            title=title
            subtitle=about
            actions=action
            on_open=open
            on_contextmenu=menu
            working=state == State::Working
            waiting=state == State::Waiting
            fault=state == State::Fault
        >
            <p class="card__line"><MarkdownLine text=standing /></p>
        </Panel>
    }
}

/// The conversations that satisfy `wanted`, with their states.
pub fn sessions_where(
    store: Store,
    wanted: impl Fn(Talk, State) -> bool + Send + Sync + 'static,
) -> Memo<Vec<(u32, State)>> {
    Memo::new(move |_| {
        store.sessions.with(|all| {
            all.iter()
                .map(|s| (s.id, s.talk(), s.state()))
                .filter(|&(_, talk, state)| wanted(talk, state))
                .map(|(id, _, state)| (id, state))
                .collect()
        })
    })
}

/// A group of cards, shown only while it has something in it.
#[component]
pub fn SessionGroup(
    store: Store,
    frame: Frame,
    name: &'static str,
    sessions: Memo<Vec<(u32, State)>>,
    /// The most cards to show; the rest are counted underneath.
    #[prop(default = usize::MAX)]
    limit: usize,
) -> impl IntoView {
    let hidden = move || sessions.with(Vec::len).saturating_sub(limit);

    view! {
        <Show when=move || !sessions.with(Vec::is_empty)>
            <Group name=name attr:data-sessions="">
                // Keyed by state as well, so that a card is redrawn when it changes
                <For
                    each=move || { sessions.get().into_iter().take(limit).collect::<Vec<_>>() }
                    key=|card| *card
                    let:card
                >
                    <SessionCard store=store frame=frame id=card.0 state=card.1 />
                </For>
                <Show when=move || { hidden() > 0 }>
                    <div class="group__more">
                        <Button
                            label=Signal::derive(move || format!("View all chats ({} more)", hidden()))
                            tone=Tone::Quiet
                            size=Size::Small
                            on_press=Callback::new(move |()| frame.go(super::View::Chats))
                        />
                    </div>
                </Show>
            </Group>
        </Show>
    }
}

/// Chooses which bot something is for.
#[component]
pub fn BotPicker(store: Store, chosen: RwSignal<u32>) -> impl IntoView {
    view! {
        <div class="choice-row" role="group" aria-label="Bot">
            <For
                each=move || store.bots.with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>())
                key=|id| *id
                let:id
            >
                {move || {
                    let name = store.bot_name(id);
                    let tone = Signal::derive(move || {
                        if chosen.get() == id { Tone::Secondary } else { Tone::Quiet }
                    });
                    let choose = Callback::new(move |()| chosen.set(id));
                    let selected = Signal::derive(move || chosen.get() == id);
                    view! { <Button label=name tone=tone pressed=selected size=Size::Small on_press=choose /> }
                }}
            </For>
        </div>
    }
}

/// A named switch, one line of a list of them.
#[component]
pub fn Setting(
    #[prop(into)] label: String,
    on: RwSignal<bool>,
    /// What switching it does, in a line under its name.
    #[prop(into, optional)]
    hint: Option<String>,
    /// Why it cannot be switched, where it cannot.
    #[prop(into, optional)]
    blocked: Signal<Option<String>>,
) -> impl IntoView {
    let name = label.clone();

    view! {
        <div class="setting">
            <span class="setting__name">
                {label}
                {move || {
                    blocked
                        .get()
                        .or_else(|| hint.clone())
                        .map(|line| view! { <small>{line}</small> })
                }}
            </span>
            {move || {
                view! { <Switch label=name.clone() on=on disabled=blocked.with(Option::is_some) /> }
            }}
        </div>
    }
}

/// Which model answers.
#[component]
pub fn ModelPanel(choice: ModelChoice) -> impl IntoView {
    view! {
        <Panel title="Model">
            <div class="choice-row">
                <ModelPicker choice=choice framed=true />
            </div>
            <p>
                {move || {
                    let chosen = choice.chosen.get();
                    let local = choice.models.with(|all| models::is_local_in(all, &chosen));
                    if local {
                        "Runs on this machine and works offline."
                    } else {
                        "What it is sent leaves this machine."
                    }
                }}
            </p>
        </Panel>
    }
}

/// How much is done without asking, as one of a few named modes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AccessMode {
    Ask,
    Edits,
    Auto,
}

const ACCESS_MODES: [(&str, Glyph, &str, AccessMode); 3] = [
    (
        "Ask first",
        Glyph::Shield,
        "Reads files and searches the web. Asks before edits and commands not already allowed.",
        AccessMode::Ask,
    ),
    (
        "Edit freely",
        Glyph::Edit,
        "Edits files in its folder. Asks before commands not already allowed.",
        AccessMode::Edits,
    ),
    (
        "Full auto",
        Glyph::Terminal,
        "Edits files and runs commands. Blocked commands stay blocked.",
        AccessMode::Auto,
    ),
];

/// What may be done without asking: a mode to pick, and each permission on its
/// own beneath it. A mix no mode names shows as custom.
#[component]
pub fn AccessModes(
    edit: RwSignal<bool>,
    run: RwSignal<bool>,
    #[prop(optional)] web: Option<RwSignal<bool>>,
) -> impl IntoView {
    let mode = Signal::derive(move || {
        if web.is_some_and(|web| !web.get()) {
            return None;
        }
        match (edit.get(), run.get()) {
            (false, false) => Some(AccessMode::Ask),
            (true, false) => Some(AccessMode::Edits),
            (true, true) => Some(AccessMode::Auto),
            (false, true) => None,
        }
    });
    let choose = Callback::new(move |mode: AccessMode| {
        edit.set(mode != AccessMode::Ask);
        run.set(mode == AccessMode::Auto);
        if let Some(web) = web {
            web.set(true);
        }
    });

    view! {
        <div class="access">
            {option_cards("How much it does on its own", &ACCESS_MODES, mode, choose)}
            <div class="access__each">
                <p class="access__label">
                    {move || if mode.get().is_some() { "Or set each one" } else { "Your own mix" }}
                </p>
                <Setting
                    label="Edit files"
                    hint="Only in its folder. Every edit can be undone from the chat."
                    on=edit
                />
                <Setting
                    label="Run commands"
                    hint="Commands on the always-allowed list run either way."
                    on=run
                />
                {web.map(|web| view! {
                    <Setting
                        label="Search and read the web"
                        hint="Looks things up and opens pages, without signing in anywhere."
                        on=web
                    />
                })}
            </div>
        </div>
    }
}

/// What may be done without asking, on a panel of its own.
#[component]
pub fn PermissionsPanel(
    edit: RwSignal<bool>,
    run: RwSignal<bool>,
    #[prop(optional)] web: Option<RwSignal<bool>>,
) -> impl IntoView {
    view! {
        <Panel title="Permissions" subtitle="What it does without asking you first">
            {match web {
                Some(web) => view! { <AccessModes edit=edit run=run web=web /> }.into_any(),
                None => view! { <AccessModes edit=edit run=run /> }.into_any(),
            }}
        </Panel>
    }
}

/// Offer a way back to setup without assuming that an undiscovered local
/// model is offline. Manual endpoints are valid even without discovery.
#[component]
pub fn ProviderNotice(
    store: Store,
    frame: Frame,
    #[prop(into)] model: Signal<String>,
) -> impl IntoView {
    let missing = Memo::new(move |_| {
        let id = model.get();
        if id == models::QWEN
            && store.backend_ready.get()
            && store.discovered_local_models.with(Vec::is_empty)
            && store.settings.with(|s| {
                s.local_server.auto_discover && !s.providers.iter().any(|p| p.is_configured())
            })
        {
            return Some("Run Qwen4 35B locally or connect a provider.".to_string());
        }
        store.missing_provider_for(&id)
    });
    let open = Callback::new(move |()| frame.open_settings(SettingsTab::Providers));

    view! {
        <Show when=move || missing.with(Option::is_some)>
            <div class="provider-notice">
                <span class="provider-notice__text">
                    {move || {
                        missing
                            .get()
                            .unwrap_or_default()
                    }}
                </span>
                <Button
                    label="Set up"
                    tone=Tone::Quiet
                    size=Size::Small
                    icon=Glyph::Key
                    on_press=open
                />
            </div>
        </Show>
    }
}

/// A place to jump to, as a row.
#[component]
pub fn Link(
    #[prop(into)] title: Signal<String>,
    #[prop(into)] meta: Signal<String>,
    #[prop(into, optional)] state: Signal<State>,
    #[prop(optional_no_strip)] mark: Option<Mark>,
    on_press: Callback<()>,
) -> impl IntoView {
    view! { <Row title=title meta=meta state=state mark=mark selected=false on_press=on_press /> }
}
