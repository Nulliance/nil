//! The Nil Agent application frame: a navigation rail and one main plate.
//! Layout is defined in `app.css`.

mod bots;
mod cards;
mod chat;
mod chats;
mod dashboard;
mod drafts;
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
    drafts: drafts::Drafts,
    pub review_by_chat: RwSignal<std::collections::HashSet<u32>>,
    /// The finder, over whatever is showing.
    pub finding: RwSignal<bool>,
    /// The right-click menu that is open, which the sidebar draws.
    pub menu: RwSignal<Option<rail::ContextMenu>>,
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
        // Ctrl/Cmd+N must work when Chats is already mounted or scrolled away.
        if view == View::Chats {
            let frame = *self;
            leptos::leptos_dom::helpers::queue_microtask(move || {
                if frame.view.try_get_untracked() == Some(View::Chats)
                    && frame.finding.try_get_untracked() == Some(false)
                {
                    chats::focus_new_chat();
                }
            });
        }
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
        drafts: drafts::Drafts::new(),
        review_by_chat: RwSignal::new(Default::default()),
        finding: RwSignal::new(false),
        menu: RwSignal::new(None),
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
        if event.is_composing() || event.default_prevented() {
            return;
        }
        let accel = event.ctrl_key() || event.meta_key();
        if let Some(how) = zoom::Zoom::from_key(&event.key()).filter(|_| accel) {
            event.prevent_default();
            zoom::change(store, how);
        } else if store.starting.get_untracked() || store.welcoming.get_untracked() {
            // Do not open hidden pages or queue a Find dialog during setup.
            return;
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
            // A view transition waits for a snapshot. Typing immediately after
            // the shortcut must go into this draft, not the previous page.
            frame.show(View::Chats);
        }
    });

    view! {
        <div class="window">
        <TitleBar />
        <div class="window__body">
        {move || {
            if store.starting.get() {
                view! {
                    <main class="window__opening" aria-busy="true">
                        <span class="logo__name" aria-hidden="true">"Nil Agent"</span>
                        <span class="visually-hidden" role="status">"Opening Nil Agent…"</span>
                    </main>
                }.into_any()
            } else if on_bench.get() {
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
    // Keep visited pages and an LRU of recently opened conversations mounted (hidden
    // via `display: none` when inactive) so switching tabs/chats is <1ms instant while
    // preserving scrollback, drafts, and smooth `startViewTransition` cross-fades.
    const KEEP_RECENT: usize = 4;
    let visited = RwSignal::new(0u16);
    let view_bit = |v: View| -> u16 {
        match v {
            View::Dashboard | View::Components => 1 << 0,
            View::Chats => 1 << 1,
            View::Bots => 1 << 2,
            View::Schedules => 1 << 3,
            View::Skills => 1 << 4,
            View::Memory => 1 << 5,
            View::Settings => 1 << 6,
            _ => 0,
        }
    };
    visited.update(|m| *m |= view_bit(frame.view.get_untracked()));

    let recent_chats = RwSignal::new(Vec::<u32>::new());
    let recent_bots = RwSignal::new(Vec::<u32>::new());
    let recent_groups = RwSignal::new(Vec::<u32>::new());
    let lru_chats = StoredValue::new(Vec::<u32>::new());
    let lru_bots = StoredValue::new(Vec::<u32>::new());
    let lru_groups = StoredValue::new(Vec::<u32>::new());

    // Keeps DOM order of `<For>` completely stable (zero DOM node moves / scroll resets)
    // while tracking recency separately for LRU eviction.
    let touch_lru = |mounted: RwSignal<Vec<u32>>, order: StoredValue<Vec<u32>>, id: u32| {
        let evicted = order
            .try_update_value(|all| {
                if let Some(pos) = all.iter().position(|&x| x == id) {
                    all.remove(pos);
                }
                all.push(id);
                let mut drop_ids = Vec::new();
                while all.len() > KEEP_RECENT {
                    drop_ids.push(all.remove(0));
                }
                drop_ids
            })
            .unwrap_or_default();
        let needs_add = mounted.with_untracked(|all| !all.contains(&id));
        if needs_add || !evicted.is_empty() {
            mounted.update(|all| {
                if !evicted.is_empty() {
                    all.retain(|x| !evicted.contains(x));
                }
                if !all.contains(&id) {
                    all.push(id);
                }
            });
        }
    };

    Effect::new(move |_| {
        let v = frame.view.get();
        let b = view_bit(v);
        if b != 0 && (visited.get_untracked() & b) == 0 {
            visited.update(|m| *m |= b);
        }
        match v {
            View::Chat => {
                let id = store.current_chat.get();
                if untrack(|| store.session_exists(id)) {
                    touch_lru(recent_chats, lru_chats, id);
                }
            }
            View::Bot => {
                let id = store.current_bot.get();
                if untrack(|| store.bot(id).is_some()) {
                    touch_lru(recent_bots, lru_bots, id);
                }
            }
            View::Group => {
                let id = store.current_group.get();
                if untrack(|| store.session_exists(id)) {
                    touch_lru(recent_groups, lru_groups, id);
                }
            }
            _ => {}
        }
    });

    // Evict deleted chats/bots/groups immediately from keep-alive caches
    Effect::new(move |_| {
        let valid_sessions: std::collections::HashSet<u32> = store
            .sessions
            .with(|all| all.iter().map(|s| s.id).collect());
        frame.drafts.retain(&valid_sessions);
        if recent_chats.with_untracked(|all| all.iter().any(|id| !valid_sessions.contains(id))) {
            recent_chats.update(|all| all.retain(|id| valid_sessions.contains(id)));
            lru_chats.update_value(|all| all.retain(|id| valid_sessions.contains(id)));
        }
        if recent_groups.with_untracked(|all| all.iter().any(|id| !valid_sessions.contains(id))) {
            recent_groups.update(|all| all.retain(|id| valid_sessions.contains(id)));
            lru_groups.update_value(|all| all.retain(|id| valid_sessions.contains(id)));
        }
    });
    Effect::new(move |_| {
        let valid_bots: std::collections::HashSet<u32> = store
            .bots
            .with(|all| all.iter().map(|b| b.id).collect());
        if recent_bots.with_untracked(|all| all.iter().any(|id| !valid_bots.contains(id))) {
            recent_bots.update(|all| all.retain(|id| valid_bots.contains(id)));
            lru_bots.update_value(|all| all.retain(|id| valid_bots.contains(id)));
        }
    });

    // Type-erased keep-alive slot so rustc doesn't build an exponential nested
    // tuple of every page's concrete Leptos view type.
    let kept_slot = move |which: View, render: fn(Store, Frame, Appearance) -> AnyView| -> AnyView {
        let mask_bit = view_bit(which);
        view! {
            <Show when=move || (visited.get() & mask_bit) != 0>
                <div style:display=move || {
                    let cur = frame.view.get();
                    let active = if which == View::Dashboard {
                        matches!(cur, View::Dashboard | View::Components)
                    } else {
                        cur == which
                    };
                    if active { "contents" } else { "none" }
                }>
                    {render(store, frame, appearance)}
                </div>
            </Show>
        }
        .into_any()
    };

    let page_slots: Vec<AnyView> = vec![
        kept_slot(View::Dashboard, |s, f, _| {
            view! { <dashboard::Dashboard store=s frame=f /> }.into_any()
        }),
        kept_slot(View::Chats, |s, f, _| {
            view! { <chats::Chats store=s frame=f /> }.into_any()
        }),
        kept_slot(View::Bots, |s, f, _| {
            view! { <bots::Bots store=s frame=f /> }.into_any()
        }),
        kept_slot(View::Schedules, |s, f, _| {
            view! { <pages::Schedules store=s frame=f /> }.into_any()
        }),
        kept_slot(View::Skills, |s, f, _| {
            view! { <pages::Skills store=s frame=f /> }.into_any()
        }),
        kept_slot(View::Memory, |s, f, _| {
            view! { <pages::Memory store=s frame=f /> }.into_any()
        }),
        kept_slot(View::Settings, |s, f, a| {
            view! { <settings::Settings store=s frame=f appearance=a /> }.into_any()
        }),
    ];

    let chat_slots: AnyView = view! {
        <For each=move || recent_chats.get() key=|id| *id let:id>
            <div style:display=move || {
                if frame.view.get() == View::Chat && store.current_chat.get() == id {
                    "contents"
                } else {
                    "none"
                }
            }>
                {view! { <chat::ChatView store=store frame=frame id=id /> }.into_any()}
            </div>
        </For>
    }
    .into_any();

    let bot_slots: AnyView = view! {
        <For each=move || recent_bots.get() key=|id| *id let:id>
            <div style:display=move || {
                if frame.view.get() == View::Bot && store.current_bot.get() == id {
                    "contents"
                } else {
                    "none"
                }
            }>
                {view! { <bots::BotView store=store frame=frame id=id /> }.into_any()}
            </div>
        </For>
    }
    .into_any();

    let group_slots: AnyView = view! {
        <For each=move || recent_groups.get() key=|id| *id let:id>
            <div style:display=move || {
                if frame.view.get() == View::Group && store.current_group.get() == id {
                    "contents"
                } else {
                    "none"
                }
            }>
                {view! { <groups::GroupView store=store frame=frame id=id /> }.into_any()}
            </div>
        </For>
    }
    .into_any();

    let transient_view: AnyView = (move || match frame.view.get() {
        View::NewBot => view! { <bots::NewBot store=store frame=frame /> }.into_any(),
        View::NewGroup => view! { <groups::NewGroup store=store frame=frame /> }.into_any(),
        View::Chat if !recent_chats.with(|all| all.contains(&store.current_chat.get())) => {
            view! { <chat::ChatView store=store frame=frame id=store.current_chat.get() /> }
                .into_any()
        }
        View::Bot if !recent_bots.with(|all| all.contains(&store.current_bot.get())) => {
            view! { <bots::BotView store=store frame=frame id=store.current_bot.get() /> }
                .into_any()
        }
        View::Group if !recent_groups.with(|all| all.contains(&store.current_group.get())) => {
            view! { <groups::GroupView store=store frame=frame id=store.current_group.get() /> }
                .into_any()
        }
        _ => ().into_any(),
    })
    .into_any();

    let nav_closed = RwSignal::new(layout::read_switch("nil.navigation-closed"));
    let toggle_nav = Callback::new(move |()| {
        let closed = !nav_closed.get_untracked();
        nav_closed.set(closed);
        layout::save_switch("nil.navigation-closed", closed);
    });
    view! {
        <div class="app" class:app--nav-closed=move || nav_closed.get()>
            <div class="app__sidebar">
                <div class="app__nav-toggle">
                    <Button label=Signal::derive(move || if nav_closed.get() { "Show navigation".to_string() } else { "Hide navigation".to_string() })
                        size=Size::Small tone=Tone::Quiet icon=Glyph::Sidebar icon_only=true on_press=toggle_nav />
                </div>
                <nav class="app__nav" aria-label="Places">
                    <Rail store=store frame=frame />
                    <ResizeHandle edge=Edge::Rail />
                </nav>
            </div>
            <main
                class="main rimmed"
                class:main--backdrop=move || appearance.backdrop.with(Option::is_some)
                style:--backdrop=move || {
                    appearance
                        .backdrop
                        .with(|picture| picture.as_ref().map(|url| format!("url(\"{url}\")")))
                }
                style:--veil=move || appearance.veil.get().cover()
            >
                // Named for page changes, so the plate stays while its page fades
                <div class="main__view">
                    {page_slots}
                    {chat_slots}
                    {bot_slots}
                    {group_slots}
                    {transient_view}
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
