//! Pieces that more than one screen is built from.

use leptos::prelude::*;

use super::{
    models,
    settings::SettingsTab,
    store::{Answer, Store, Talk},
    Frame,
};
use crate::components::{
    Button, Glyph, Mark, ModelChoice, ModelPicker, Panel, Row, Size, State, Switch, Tone,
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
                <h1>{move || title.get()}</h1>
                <p>{move || subtitle.get()}</p>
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
    let (bot, group, when) =
        untrack(|| store.read(id, |s| (s.bot, s.group.is_some(), s.when.clone())));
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
    let request = untrack(|| store.read(id, |s| s.request()));
    let open = Callback::new(move |()| frame.open_session(store, id));

    let action = move || match state {
        State::Waiting => match request.as_ref() {
            // A change to files is allowed where the change can be seen
            Some((_, request)) if request.edits => view! {
                <Button label="Review" tone=Tone::Primary size=Size::Small on_press=open />
            }
            .into_any(),
            // Anything else is shown whole on the card, so it can be answered here
            Some((entry, _)) => {
                let entry = *entry;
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
        State::Idle => view! { <span class="card__when">{when.clone()}</span> }.into_any(),
    };

    view! {
        <Panel
            title=title
            subtitle=about
            actions=action
            on_open=open
            working=state == State::Working
            waiting=state == State::Waiting
            fault=state == State::Fault
        >
            <p class="card__line">{move || standing.get()}</p>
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
            <Group name=name>
                // Keyed by state as well, so that a card is redrawn when it changes
                <For
                    each=move || { sessions.get().into_iter().take(limit).collect::<Vec<_>>() }
                    key=|card| *card
                    let:card
                >
                    <SessionCard store=store frame=frame id=card.0 state=card.1 />
                </For>
                <Show when=move || { hidden() > 0 }>
                    <p class="group__more">{move || format!("{} older, in Chats.", hidden())}</p>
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
                    view! { <Button label=name tone=tone size=Size::Small on_press=choose /> }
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
    /// Why it cannot be switched, where it cannot.
    #[prop(into, optional)]
    blocked: Signal<Option<String>>,
) -> impl IntoView {
    let name = label.clone();

    view! {
        <div class="setting">
            <span class="setting__name">
                {label}
                {move || blocked.get().map(|why| view! { <small>{why}</small> })}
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

/// What may be done without asking.
#[component]
pub fn PermissionsPanel(
    edit: RwSignal<bool>,
    run: RwSignal<bool>,
    #[prop(optional)] web: Option<RwSignal<bool>>,
) -> impl IntoView {
    view! {
        <Panel title="Permissions" subtitle="Without asking first">
            <Setting label="Edit files" on=edit />
            <Setting label="Run commands" on=run />
            {web.map(|web| view! { <Setting label="Search & fetch the web" on=web /> })}
        </Panel>
    }
}

/// A quiet inline nudge when the chosen cloud model does not have a provider API key yet.
#[component]
pub fn ProviderNotice(
    store: Store,
    frame: Frame,
    #[prop(into)] model: Signal<String>,
) -> impl IntoView {
    let missing = Memo::new(move |_| store.missing_provider_for(&model.get()));
    let open = Callback::new(move |()| frame.open_settings(SettingsTab::Providers));

    view! {
        <Show when=move || missing.with(Option::is_some)>
            <div class="provider-notice">
                <span class="provider-notice__text">
                    {move || {
                        missing
                            .get()
                            .map(|name| format!("{name} has no API key saved yet."))
                            .unwrap_or_default()
                    }}
                </span>
                <Button
                    label="Add key"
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
