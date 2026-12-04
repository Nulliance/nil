//! The mockup of the app: a navigation rail and one main plate. Layout is
//! defined in `app.css`.

mod bots;
mod cards;
mod chat;
mod chats;
mod dashboard;
mod groups;
mod layout;
mod memory;
mod message_menu;
mod messages;
mod models;
mod pages;
mod palette;
mod rail;
mod store;

use leptos::{ev, prelude::*};

use crate::{
    bench::Bench,
    theme::{use_appearance, Appearance},
};
use layout::{Edge, Layout, ResizeHandle};
use rail::Rail;
use store::Store;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Dashboard,
    Chats,
    /// The chat in `Store::current_chat`.
    Chat,
    Bots,
    /// The bot in `Store::current_bot`.
    Bot,
    NewBot,
    /// The group in `Store::current_group`.
    Group,
    NewGroup,
    Schedules,
    Skills,
    Memory,
    Settings,
    Components,
}

/// Which parts of the frame are showing.
#[derive(Clone, Copy)]
pub struct Frame {
    pub view: RwSignal<View>,
    /// The finder, over whatever is showing.
    pub finding: RwSignal<bool>,
}

impl Frame {
    pub fn go(&self, view: View) {
        self.finding.set(false);
        self.view.set(view);
    }

    pub fn open_chat(&self, store: Store, id: u32) {
        store.current_chat.set(id);
        self.go(View::Chat);
    }

    pub fn open_bot(&self, store: Store, id: u32) {
        store.current_bot.set(id);
        self.go(View::Bot);
    }

    pub fn open_group(&self, store: Store, id: u32) {
        store.current_group.set(id);
        self.go(View::Group);
    }

    /// Opens a conversation, whichever kind it is.
    pub fn open_session(&self, store: Store, id: u32) {
        match untrack(|| store.read(id, |s| (s.bot, s.group.is_some()))) {
            (Some(bot), _) => self.open_bot(store, bot),
            (None, true) => self.open_group(store, id),
            (None, false) => self.open_chat(store, id),
        }
    }
}

#[component]
pub fn App() -> impl IntoView {
    let appearance = use_appearance();
    let layout = Layout::new();
    provide_context(layout);
    let store = Store::new();
    let frame = Frame {
        view: RwSignal::new(View::Dashboard),
        finding: RwSignal::new(false),
    };
    let on_bench = Memo::new(move |_| frame.view.get() == View::Components);

    // Lives as long as the app does
    let _shortcut = window_event_listener(ev::keydown, move |event| {
        if (event.ctrl_key() || event.meta_key()) && event.key().eq_ignore_ascii_case("k") {
            event.prevent_default();
            frame.finding.update(|finding| *finding = !*finding);
        }
    });

    view! {
        {move || {
            if on_bench.get() {
                let back = Callback::new(move |()| frame.go(View::Settings));
                let home = Callback::new(move |()| frame.go(View::Dashboard));
                view! { <Bench appearance=appearance on_back=back on_home=home /> }.into_any()
            } else {
                view! { <Shell store=store frame=frame appearance=appearance /> }.into_any()
            }
        }}
    }
}

#[component]
fn Shell(store: Store, frame: Frame, appearance: Appearance) -> impl IntoView {
    // Conversation screens are redrawn for each one, so each has its own drafts
    let group = Memo::new(move |_| store.current_group.get());
    let chat = Memo::new(move |_| store.current_chat.get());
    let bot = Memo::new(move |_| store.current_bot.get());

    view! {
        <div class="app">
            <Rail store=store frame=frame />
            <ResizeHandle edge=Edge::Rail />
            <main class="main rimmed">
                {move || match frame.view.get() {
                    View::Dashboard | View::Components => {
                        view! { <dashboard::Dashboard store=store frame=frame /> }.into_any()
                    }
                    View::Chats => view! { <chats::Chats store=store frame=frame /> }.into_any(),
                    View::Chat => {
                        (move || view! { <chat::ChatView store=store id=chat.get() /> }).into_any()
                    }
                    View::Bots => view! { <bots::Bots store=store frame=frame /> }.into_any(),
                    View::Bot => {
                        (move || view! { <bots::BotView store=store frame=frame id=bot.get() /> })
                            .into_any()
                    }
                    View::NewBot => view! { <bots::NewBot store=store frame=frame /> }.into_any(),
                    View::Group => {
                        (move || view! { <groups::GroupView store=store frame=frame id=group.get() /> })
                            .into_any()
                    }
                    View::NewGroup => view! { <groups::NewGroup store=store frame=frame /> }.into_any(),
                    View::Schedules => view! { <pages::Schedules store=store frame=frame /> }.into_any(),
                    View::Skills => view! { <pages::Skills store=store /> }.into_any(),
                    View::Memory => view! { <pages::Memory store=store /> }.into_any(),
                    View::Settings => {
                        view! { <pages::Settings store=store frame=frame appearance=appearance /> }.into_any()
                    }
                }}
            </main>
            <Show when=move || frame.finding.get()>
                <palette::Palette store=store frame=frame />
            </Show>
        </div>
    }
}
