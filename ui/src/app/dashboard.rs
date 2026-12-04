//! The dashboard: everything at once. Start a chat, answer what is waiting, and
//! see what each bot is doing and what is coming up.

use leptos::prelude::*;

use super::{
    cards::{sessions_where, Link, PageHead, SessionGroup},
    store::{Store, Talk, WORKSPACE},
    Frame, View,
};
use crate::components::{Button, Composer, Glyph, Mark, Panel, Size, State, Submission, Tone};

/// How many quiet chats the dashboard keeps in view.
const RECENT_SHOWN: usize = 4;

#[component]
pub fn Dashboard(store: Store, frame: Frame) -> impl IntoView {
    let start = Callback::new(move |submission: Submission| {
        let chat = store.start(submission);
        frame.open_chat(store, chat);
    });
    let needs = sessions_where(store, |_, state| {
        matches!(state, State::Waiting | State::Fault)
    });
    let working = sessions_where(store, |_, state| state == State::Working);
    let recent = sessions_where(store, |talk, state| {
        talk == Talk::Chat && state == State::Idle
    });

    let summary = move || {
        let waiting = needs.with(Vec::len);
        let busy = working.with(Vec::len);
        match (waiting, busy) {
            (0, 0) => "All quiet. Nothing is running or waiting.".to_string(),
            (0, busy) => format!("{busy} working. Nothing needs you."),
            (waiting, 0) => format!("{waiting} waiting for you."),
            (waiting, busy) => format!("{waiting} waiting for you, {busy} working."),
        }
    };

    view! {
        <div class="page">
            <PageHead
                title=Signal::stored("What should Null Agent work on?".to_string())
                subtitle=Signal::derive(summary)
            />
            <div class="dash">
                <div class="dash__main">
                    <Composer
                        working=false
                        model=store.model_choice(None)
                        detail=Signal::derive(move || {
                            format!("{} · {WORKSPACE}", store.permissions_of(None))
                        })
                        on_send=start
                        on_stop=Callback::new(|()| {})
                    />
                    <SessionGroup store=store frame=frame name="Needs you" sessions=needs />
                    <SessionGroup store=store frame=frame name="Working" sessions=working />
                    <SessionGroup store=store frame=frame name="Recent chats" sessions=recent limit=RECENT_SHOWN />
                </div>
                <aside class="dash__side" aria-label="At a glance">
                    <TeamPanel store=store frame=frame />
                    <ComingPanel store=store frame=frame />
                    <MachinePanel store=store frame=frame />
                </aside>
            </div>
        </div>
    }
}

/// Every bot, and what it is doing.
#[component]
fn TeamPanel(store: Store, frame: Frame) -> impl IntoView {
    let add = Callback::new(move |()| frame.go(View::NewBot));

    view! {
        <Panel
            title="Bots"
            actions=move || view! {
                <Button
                    label="New bot"
                    tone=Tone::Quiet
                    size=Size::Small
                    icon=Glyph::Plus
                    icon_only=true
                    on_press=add
                />
            }
        >
            <div class="list">
                <For
                    each=move || store.bots.with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>())
                    key=|id| *id
                    let:id
                >
                    <Link
                        title=Signal::derive(move || store.bot_name(id))
                        meta=Signal::derive(move || store.bot_doing(id))
                        state=Signal::derive(move || store.bot_state(id))
                        mark=Some(Mark::Bot(Signal::derive(move || store.look(id))))
                        on_press=Callback::new(move |()| frame.open_bot(store, id))
                    />
                </For>
                <For each=move || store.groups() key=|id| *id let:id>
                    <Link
                        title=Signal::derive(move || store.group_name(id))
                        meta=Signal::derive(move || store.names(id))
                        state=Signal::derive(move || store.read(id, |s| s.state()))
                        mark=Some(Mark::Group(Signal::derive(move || store.looks(id))))
                        on_press=Callback::new(move |()| frame.open_group(store, id))
                    />
                </For>
            </div>
            <Show when=move || store.bots.with(Vec::is_empty)>
                <p>"No bots yet."</p>
            </Show>
        </Panel>
    }
}

/// The schedules that will run next.
#[component]
fn ComingPanel(store: Store, frame: Frame) -> impl IntoView {
    let on = Memo::new(move |_| {
        store.routines.with(|all| {
            all.iter()
                .filter(|r| r.on.get())
                .map(|r| (r.id, r.bot, r.name.clone(), r.next.clone()))
                .collect::<Vec<_>>()
        })
    });

    view! {
        <Panel title="Coming up">
            <div class="list">
                <For each=move || on.get() key=|routine| routine.0 let:routine>
                    <Link
                        title=routine.2.clone()
                        meta=Signal::derive(move || {
                            format!("{} · {}", routine.3, store.bot_name(routine.1))
                        })
                        on_press=Callback::new(move |()| frame.go(View::Schedules))
                    />
                </For>
            </div>
            <Show when=move || on.with(Vec::is_empty)>
                <p>"Nothing is scheduled."</p>
            </Show>
        </Panel>
    }
}

/// The things chats and bots rely on.
#[component]
fn MachinePanel(store: Store, frame: Frame) -> impl IntoView {
    let go = move |view| Callback::new(move |()| frame.go(view));
    let server = Signal::derive(move || {
        let address = store.server.get();
        if store.server_unreached() {
            format!("No answer at {address}")
        } else {
            address
        }
    });
    let server_state = Signal::derive(move || {
        if store.server_unreached() {
            State::Fault
        } else {
            State::Idle
        }
    });
    let skills = Signal::derive(move || {
        store.skills.with_value(|all| {
            let on = all.iter().filter(|s| s.on.get()).count();
            format!("{on} of {} switched on", all.len())
        })
    });
    let memory =
        Signal::derive(move || format!("{} things remembered", store.facts.with(Vec::len)));

    view! {
        <Panel title="This machine">
            <div class="list">
                <Link title="Model server" meta=server state=server_state on_press=go(View::Settings) />
                <Link title="Skills" meta=skills on_press=go(View::Skills) />
                <Link title="Memory" meta=memory on_press=go(View::Memory) />
            </div>
        </Panel>
    }
}
