//! The Nil Agent application frame: a navigation rail and one main plate.
//! Layout is defined in `app.css`.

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
mod selection;
mod settings;
mod store;
mod title_bar;
mod updates;
mod welcome;
mod zoom;

use leptos::{ev, prelude::*};

use crate::{
    bench::Bench,
    components::{transition, Button, Glyph, Size, Tone},
    theme::{use_appearance, Appearance},
};
use layout::{Edge, Layout, ResizeHandle};
use rail::Rail;
use title_bar::TitleBar;
use settings::SettingsTab;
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
    /// Which section of Settings is active.
    pub settings_tab: RwSignal<SettingsTab>,
}

impl Frame {
    /// Shows another page, the old one fading out as it comes in.
    pub fn go(&self, view: View) {
        let frame = *self;
        transition(move || frame.show(view));
    }

    pub(crate) fn show(&self, view: View) {
        self.finding.set(false);
        self.view.set(view);
    }

    pub fn open_settings(&self, tab: SettingsTab) {
        let frame = *self;
        transition(move || {
            frame.settings_tab.set(tab);
            frame.show(View::Settings);
        });
    }

    pub fn open_chat(&self, store: Store, id: u32) {
        let frame = *self;
        transition(move || {
            store.current_chat.set(id);
            frame.show(View::Chat);
        });
    }

    pub fn open_bot(&self, store: Store, id: u32) {
        let frame = *self;
        transition(move || {
            store.current_bot.set(id);
            frame.show(View::Bot);
        });
    }

    pub fn open_group(&self, store: Store, id: u32) {
        let frame = *self;
        transition(move || {
            store.current_group.set(id);
            frame.show(View::Group);
        });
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
        settings_tab: RwSignal::new(SettingsTab::General),
    };
    let on_bench = Memo::new(move |_| frame.view.get() == View::Components);

    zoom::restore();
    let updates = updates::Updates::new();
    provide_context(updates);
    // Once the backend has given its settings, look for a newer release
    Effect::new(move |looked: Option<bool>| {
        if looked == Some(true) {
            return true;
        }
        if store.backend_ready.get() {
            updates.look_daily(store);
            return true;
        }
        false
    });

    // Lives as long as the app does
    let _shortcut = window_event_listener(ev::keydown, move |event| {
        let accel = event.ctrl_key() || event.meta_key();
        if let Some(how) = zoom::Zoom::from_key(&event.key()).filter(|_| accel) {
            event.prevent_default();
            zoom::change(store, how);
        } else if accel && event.key().eq_ignore_ascii_case("f") {
            // Finding a message is finding, wherever you are
            event.prevent_default();
            frame.finding.set(true);
        } else if accel && event.key().eq_ignore_ascii_case("k") {
            event.prevent_default();
            frame.finding.update(|finding| *finding = !*finding);
        } else if accel && event.key() == "," {
            event.prevent_default();
            frame.go(View::Settings);
        } else if accel && event.shift_key() && event.key().eq_ignore_ascii_case("n") {
            event.prevent_default();
            frame.go(View::NewGroup);
        } else if accel && event.key().eq_ignore_ascii_case("n") {
            event.prevent_default();
            frame.go(View::Chats);
        }
    });

    view! {
        <div class="window">
        <TitleBar />
        <div class="window__body">
        {move || {
            if on_bench.get() {
                let back = Callback::new(move |()| frame.go(View::Settings));
                let home = Callback::new(move |()| frame.go(View::Dashboard));
                view! { <Bench appearance=appearance on_back=back on_home=home /> }.into_any()
            } else if store.welcoming.get() {
                view! { <welcome::Welcome store=store frame=frame appearance=appearance /> }.into_any()
            } else {
                view! { <Shell store=store frame=frame appearance=appearance /> }.into_any()
            }
        }}
        </div>
        </div>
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
                // Named for page changes, so the plate stays while its page fades
                <div class="main__view">
                {move || match frame.view.get() {
                    View::Dashboard | View::Components => {
                        view! { <dashboard::Dashboard store=store frame=frame /> }.into_any()
                    }
                    View::Chats => view! { <chats::Chats store=store frame=frame /> }.into_any(),
                    View::Chat => {
                        (move || view! { <chat::ChatView store=store frame=frame id=chat.get() /> }).into_any()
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
                    View::Skills => view! { <pages::Skills store=store frame=frame /> }.into_any(),
                    View::Memory => view! { <pages::Memory store=store /> }.into_any(),
                    View::Settings => {
                        view! { <settings::Settings store=store frame=frame appearance=appearance /> }.into_any()
                    }
                }}
                </div>
            </main>
            <Show when=move || frame.finding.get()>
                <palette::Palette store=store frame=frame />
            </Show>
            <Toasts store=store />
        </div>
    }
}

#[component]
fn Toasts(store: Store) -> impl IntoView {
    view! {
        <Show when=move || !store.toasts.with(Vec::is_empty)>
            <div class="toasts" role="status" aria-live="polite">
                <For each=move || store.toasts.get() key=|t| t.id let:toast>
                    {
                        let tid = toast.id;
                        let dismiss = Callback::new(move |()| store.dismiss_toast(tid));
                        view! {
                            <div class="toast rimmed" class:toast--fault=toast.fault>
                                <span class="toast__msg">{toast.message}</span>
                                <Button
                                    label="Dismiss"
                                    tone=Tone::Quiet
                                    size=Size::Small
                                    icon=Glyph::Close
                                    icon_only=true
                                    on_press=dismiss
                                />
                            </div>
                        }
                    }
                </For>
            </div>
        </Show>
    }
}
