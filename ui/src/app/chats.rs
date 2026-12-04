//! Chats: ordinary sessions of work with the agent, as many as you like.

use leptos::prelude::*;

use super::{
    cards::{sessions_where, PageHead, SessionGroup},
    store::{Store, Talk, WORKSPACE},
    Frame,
};
use crate::components::{Composer, State, Submission};

#[component]
pub fn Chats(store: Store, frame: Frame) -> impl IntoView {
    let start = Callback::new(move |submission: Submission| {
        let chat = store.start(submission);
        frame.open_chat(store, chat);
    });
    let needs = sessions_where(store, |talk, state| {
        talk == Talk::Chat && matches!(state, State::Waiting | State::Fault)
    });
    let working = sessions_where(store, |talk, state| {
        talk == Talk::Chat && state == State::Working
    });
    let earlier = sessions_where(store, |talk, state| {
        talk == Talk::Chat && state == State::Idle
    });
    let count = Signal::derive(move || {
        let chats = store
            .sessions
            .with(|all| all.iter().filter(|s| s.is_chat()).count());
        format!("{chats} chats on this machine")
    });

    view! {
        <div class="page">
            <PageHead title=Signal::stored("Chats".to_string()) subtitle=count />
            <div class="column">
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
                <SessionGroup store=store frame=frame name="Earlier" sessions=earlier />
            </div>
        </div>
    }
}
