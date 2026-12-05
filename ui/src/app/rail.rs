//! The sidebar: the places in the app, with your chats and bots kept under
//! theirs.

use leptos::prelude::*;

use super::{store::Store, Frame, View};
use crate::components::{Glyph, Logo, Mark, Row, State};

/// How many chats the sidebar keeps in reach.
const CHATS_SHOWN: usize = 5;

#[component]
pub fn Rail(store: Store, frame: Frame) -> impl IntoView {
    let place = move |title: &'static str,
                      glyph: Glyph,
                      to: View,
                      within: &'static [View],
                      count: Signal<usize>,
                      state: Signal<State>| {
        let selected = Signal::derive(move || {
            let view = frame.view.get();
            view == to || within.contains(&view)
        });
        let press = Callback::new(move |()| frame.go(to));
        view! {
            <Row
                title=title
                icon=glyph
                place=true
                count=count
                state=state
                selected=selected
                on_press=press
            />
        }
    };
    let none = Signal::stored(0);
    let quiet = Signal::stored(State::Idle);
    let chats_waiting = Signal::derive(move || store.needs_you(false));
    let bots_waiting = Signal::derive(move || store.needs_you(true));
    let schedules = Signal::derive(move || {
        let failed = store
            .routines
            .with(|all| all.iter().any(|r| store.routine_failed(r)));
        if failed {
            State::Fault
        } else {
            State::Idle
        }
    });
    let find = Callback::new(move |()| frame.finding.set(true));

    // The newest chats, and the open one even if it is older than those
    let chats = Memo::new(move |_| {
        let open = (frame.view.get() == View::Chat).then(|| store.current_chat.get());
        store.sessions.with(|all| {
            all.iter()
                .filter(|s| s.is_chat())
                .enumerate()
                .filter(|(index, s)| *index < CHATS_SHOWN || open == Some(s.id))
                .map(|(_, s)| s.id)
                .collect::<Vec<_>>()
        })
    });
    let bots = Memo::new(move |_| {
        store
            .bots
            .with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>())
    });

    let groups = Memo::new(move |_| store.groups());

    view! {
        <nav class="rail" aria-label="Places">
            <Logo on_press=Callback::new(move |()| frame.go(View::Dashboard)) />
            <Row
                title="Find"
                icon=Glyph::Search
                place=true
                selected=Signal::derive(move || frame.finding.get())
                on_press=find
            />
            {place("Dashboard", Glyph::Home, View::Dashboard, &[], none, quiet)}
            <div class="rail__body">
            <div class="rail__group">
                {place("Chats", Glyph::Chat, View::Chats, &[], chats_waiting, quiet)}
                <For each=move || chats.get() key=|id| *id let:id>
                    <Row
                        title=Signal::derive(move || store.read(id, |s| s.title.clone()))
                        nested=true
                        state=Signal::derive(move || store.read(id, |s| s.state()))
                        selected=Signal::derive(move || {
                            frame.view.get() == View::Chat && store.current_chat.get() == id
                        })
                        on_press=Callback::new(move |()| frame.open_chat(store, id))
                    />
                </For>
            </div>
            <div class="rail__group">
                {place("Bots", Glyph::Bot, View::Bots, &[View::NewBot, View::NewGroup], bots_waiting, quiet)}
                <For each=move || bots.get() key=|id| *id let:id>
                    <Row
                        title=Signal::derive(move || store.bot_name(id))
                        mark=Some(Mark::Bot(Signal::derive(move || store.look(id))))
                        nested=true
                        state=Signal::derive(move || store.bot_state(id))
                        selected=Signal::derive(move || {
                            frame.view.get() == View::Bot && store.current_bot.get() == id
                        })
                        on_press=Callback::new(move |()| frame.open_bot(store, id))
                    />
                </For>
                <For each=move || groups.get() key=|id| *id let:id>
                    <Row
                        title=Signal::derive(move || store.group_name(id))
                        mark=Some(Mark::Group(Signal::derive(move || store.looks(id))))
                        nested=true
                        state=Signal::derive(move || store.read(id, |s| s.state()))
                        selected=Signal::derive(move || {
                            frame.view.get() == View::Group && store.current_group.get() == id
                        })
                        on_press=Callback::new(move |()| frame.open_group(store, id))
                    />
                </For>
            </div>
            </div>
            <div class="rail__end">
                {place("Schedules", Glyph::Clock, View::Schedules, &[], none, schedules)}
                {place("Capabilities", Glyph::Skill, View::Skills, &[], none, quiet)}
                {place("Memory", Glyph::Memory, View::Memory, &[], none, quiet)}
                {place("Settings", Glyph::Settings, View::Settings, &[], none, quiet)}
            </div>
        </nav>
    }
}
