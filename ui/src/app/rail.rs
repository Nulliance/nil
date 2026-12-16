//! The sidebar: the places in the app, with your chats, bots, and groups kept
//! under theirs — plus native right-click context menus for every item. The
//! cards for chats, bots and groups open the same menus, through `Frame::menu`.

use leptos::prelude::*;

use super::{settings::SettingsTab, store::Store, Frame, View};
use crate::backend::on_mac;
use crate::components::{
    Button, Glyph, Logo, Mark, Menu, MenuItem, MenuSeparator, Row, Size, State, TextField, Tone,
};

/// How many unpinned recent chats the sidebar keeps in reach.
const CHATS_SHOWN: usize = 5;

/// Quick category suggestions offered alongside any user-created categories.
const PRESET_CATEGORIES: [&str; 4] = ["Work", "Research", "Personal", "Archive"];

/// What was right-clicked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Chat(u32),
    Bot(u32),
    Group(u32),
    ChatsHeader,
    BotsHeader,
    SchedulesHeader,
    MemoryHeader,
    SettingsHeader,
}

/// A menu asked for, and where.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ContextMenu {
    pub target: Target,
    pub at: (i32, i32),
}

#[component]
pub fn Rail(store: Store, frame: Frame) -> impl IntoView {
    let menu = frame.menu;
    let open_menu = move |target: Target| {
        Callback::new(move |at: (i32, i32)| menu.set(Some(ContextMenu { target, at })))
    };

    let place = move |title: &'static str,
                      glyph: Glyph,
                      to: View,
                      within: &'static [View],
                      count: Signal<usize>,
                      state: Signal<State>,
                      ctx: Option<Target>| {
        let selected = Signal::derive(move || {
            let view = frame.view.get();
            view == to || within.contains(&view)
        });
        let press = Callback::new(move |()| frame.go(to));
        match ctx {
            Some(target) => view! {
                <Row
                    title=title
                    icon=glyph
                    place=true
                    count=count
                    state=state
                    selected=selected
                    on_press=press
                    on_contextmenu=open_menu(target)
                />
            }
            .into_any(),
            None => view! {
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
            .into_any(),
        }
    };
    let none = Signal::stored(0);
    let quiet = Signal::stored(State::Idle);
    let chats_waiting: Signal<usize> = Memo::new(move |_| store.needs_you(false)).into();
    let bots_waiting: Signal<usize> = Memo::new(move |_| store.needs_you(true)).into();
    let schedules: Signal<State> = Memo::new(move |_| {
        let failed = store
            .routines
            .with(|all| all.iter().any(|r| store.routine_failed(r)));
        if failed {
            State::Fault
        } else {
            State::Idle
        }
    })
    .into();
    let find = Callback::new(move |()| frame.finding.set(true));

    // Pinned chats always stay at the top, followed by the newest unpinned chats + open chat.
    let chats = Memo::new(move |_| {
        let open = (frame.view.get() == View::Chat).then(|| store.current_chat.get());
        store.sessions.with(|all| {
            let mut pinned = Vec::new();
            let mut recent = Vec::new();
            for s in all.iter().filter(|s| s.is_chat()) {
                if s.pinned {
                    pinned.push(s.id);
                } else {
                    recent.push(s.id);
                }
            }
            let mut shown = pinned;
            for (idx, id) in recent.into_iter().enumerate() {
                if idx < CHATS_SHOWN || open == Some(id) {
                    shown.push(id);
                }
            }
            shown
        })
    });
    let bots = Memo::new(move |_| {
        store
            .bots
            .with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>())
    });

    let groups = Memo::new(move |_| store.groups());

    view! {
        <div class="rail">
            {on_mac().then(|| view! { <div class="rail__lights" data-tauri-drag-region=""></div> })}
            <Logo on_press=Callback::new(move |()| frame.go(View::Dashboard)) />
            <Row
                title="Find"
                shortcut=if on_mac() { "⌘ K" } else { "Ctrl K" }
                icon=Glyph::Search
                place=true
                selected=Signal::derive(move || frame.finding.get())
                on_press=find
            />
            {place("Dashboard", Glyph::Home, View::Dashboard, &[], none, quiet, None)}
            <div class="rail__body">
            <div class="rail__group">
                {place(
                    "Chats",
                    Glyph::Chat,
                    View::Chats,
                    &[],
                    chats_waiting,
                    quiet,
                    Some(Target::ChatsHeader),
                )}
                <For each=move || chats.get() key=|id| *id let:id>
                    {
                        let title: Signal<String> =
                            Memo::new(move |_| store.read(id, |s| s.title.clone())).into();
                        let meta: Signal<String> = Memo::new(move |_| {
                            store.read(id, |s| match (s.pinned, s.category.as_deref()) {
                                (true, Some(cat)) if !cat.is_empty() => format!("Pinned · {cat}"),
                                (true, _) => "Pinned".to_string(),
                                (false, Some(cat)) if !cat.is_empty() => cat.to_string(),
                                _ => String::new(),
                            })
                        })
                        .into();
                        let state: Signal<State> =
                            Memo::new(move |_| store.read(id, |s| s.state())).into();
                        let selected: Signal<bool> = Memo::new(move |_| {
                            frame.view.get() == View::Chat && store.current_chat.get() == id
                        })
                        .into();
                        view! {
                            <Row
                                title=title
                                meta=meta
                                nested=true
                                state=state
                                selected=selected
                                on_press=Callback::new(move |()| frame.open_chat(store, id))
                                on_contextmenu=open_menu(Target::Chat(id))
                            />
                        }
                    }
                </For>
            </div>
            <div class="rail__group">
                {place(
                    "Bots",
                    Glyph::Bot,
                    View::Bots,
                    &[View::NewBot, View::NewGroup],
                    bots_waiting,
                    quiet,
                    Some(Target::BotsHeader),
                )}
                <For each=move || bots.get() key=|id| *id let:id>
                    {
                        let title: Signal<String> = Memo::new(move |_| store.bot_name(id)).into();
                        let meta: Signal<String> = Memo::new(move |_| {
                            if store.primary.get() == Some(id) {
                                "Default".to_string()
                            } else {
                                String::new()
                            }
                        })
                        .into();
                        let state: Signal<State> = Memo::new(move |_| store.bot_state(id)).into();
                        let selected: Signal<bool> = Memo::new(move |_| {
                            frame.view.get() == View::Bot && store.current_bot.get() == id
                        })
                        .into();
                        view! {
                            <Row
                                title=title
                                meta=meta
                                mark=Some(Mark::Bot(Signal::derive(move || store.look(id))))
                                nested=true
                                state=state
                                selected=selected
                                on_press=Callback::new(move |()| frame.open_bot(store, id))
                                on_contextmenu=open_menu(Target::Bot(id))
                            />
                        }
                    }
                </For>
                <For each=move || groups.get() key=|id| *id let:id>
                    {
                        let title: Signal<String> = Memo::new(move |_| store.group_name(id)).into();
                        let state: Signal<State> =
                            Memo::new(move |_| store.read(id, |s| s.state())).into();
                        let selected: Signal<bool> = Memo::new(move |_| {
                            frame.view.get() == View::Group && store.current_group.get() == id
                        })
                        .into();
                        view! {
                            <Row
                                title=title
                                mark=Some(Mark::Group(Signal::derive(move || store.looks(id))))
                                nested=true
                                state=state
                                selected=selected
                                on_press=Callback::new(move |()| frame.open_group(store, id))
                                on_contextmenu=open_menu(Target::Group(id))
                            />
                        }
                    }
                </For>
            </div>
            </div>
            <div class="rail__end">
                {place(
                    "Schedules",
                    Glyph::Clock,
                    View::Schedules,
                    &[],
                    none,
                    schedules,
                    Some(Target::SchedulesHeader),
                )}
                {place("Capabilities", Glyph::Skill, View::Skills, &[], none, quiet, None)}
                {place(
                    "Memory",
                    Glyph::Memory,
                    View::Memory,
                    &[],
                    none,
                    quiet,
                    Some(Target::MemoryHeader),
                )}
                {place(
                    "Settings",
                    Glyph::Settings,
                    View::Settings,
                    &[],
                    none,
                    quiet,
                    Some(Target::SettingsHeader),
                )}
            </div>
        </div>

        {move || {
            menu.get().map(|ctx| {
                let close = Callback::new(move |()| menu.set(None));
                view! { <SidebarMenu store=store frame=frame ctx=ctx on_close=close /> }
            })
        }}
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Actions,
    Rename,
    Categorize,
}

#[component]
fn SidebarMenu(
    store: Store,
    frame: Frame,
    ctx: ContextMenu,
    on_close: Callback<()>,
) -> impl IntoView {
    let mode = RwSignal::new(Mode::Actions);
    let sure = RwSignal::new(false);
    let draft = RwSignal::new(String::new());
    let grown = Signal::derive(move || mode.get() != Mode::Actions);

    let copy_text = move |text: String, notice: &'static str| {
        crate::clipboard::copy(&text, move |ok| {
            store.toast(if ok { notice } else { "Copy failed" }, !ok);
        });
        on_close.run(());
    };

    let label = match ctx.target {
        Target::Chat(_) => "Chat actions",
        Target::Bot(_) => "Bot actions",
        Target::Group(_) => "Group actions",
        Target::ChatsHeader => "Chats menu",
        Target::BotsHeader => "Bots menu",
        Target::SchedulesHeader => "Schedules menu",
        Target::MemoryHeader => "Memory menu",
        Target::SettingsHeader => "Settings sections",
    };

    view! {
        <Menu at=ctx.at label=label grown=grown on_close=on_close>
            {move || match ctx.target {
                Target::Chat(id) => {
                    let (title, workspace, pinned, category, busy, entry_count) = untrack(|| {
                        store.read(id, |s| {
                            (
                                s.title.clone(),
                                s.workspace.clone(),
                                s.pinned,
                                s.category.clone(),
                                s.state() == State::Working,
                                s.entries.len(),
                            )
                        })
                    });
                    let is_open =
                        untrack(|| frame.view.get() == View::Chat && store.current_chat.get() == id);

                    match mode.get() {
                        Mode::Rename => {
                            let commit = Callback::new(move |()| {
                                let next = draft.get_untracked();
                                if !next.trim().is_empty() {
                                    store.rename_chat(id, next);
                                }
                                on_close.run(());
                            });
                            view! {
                                <div class="menu__form">
                                    <span class="menu__label">"Rename chat"</span>
                                    <TextField
                                        label="Chat title"
                                        hide_label=true
                                        value=draft
                                        placeholder="Chat title"
                                        size=Size::Small
                                        autofocus=true
                                        on_submit=commit
                                    />
                                    <div class="menu__form-actions">
                                        <Button
                                            label="Cancel"
                                            tone=Tone::Quiet
                                            size=Size::Small
                                            on_press=Callback::new(move |()| mode.set(Mode::Actions))
                                        />
                                        <Button
                                            label="Save"
                                            tone=Tone::Primary
                                            size=Size::Small
                                            disabled=Signal::derive(move || draft.with(|v| v.trim().is_empty()))
                                            on_press=commit
                                        />
                                    </div>
                                </div>
                            }
                            .into_any()
                        }
                        Mode::Categorize => {
                            let existing = untrack(|| store.chat_categories());
                            let mut suggestions = existing;
                            for preset in PRESET_CATEGORIES {
                                if !suggestions.iter().any(|c| c.eq_ignore_ascii_case(preset)) {
                                    suggestions.push(preset.to_string());
                                }
                            }
                            let has_cat = category.is_some();
                            let commit = Callback::new(move |()| {
                                let val = draft.get_untracked();
                                store.set_chat_category(id, Some(val));
                                on_close.run(());
                            });
                            view! {
                                <div class="menu__form">
                                    <span class="menu__label">"Set chat category"</span>
                                    <div class="menu__chips">
                                        {suggestions
                                            .into_iter()
                                            .map(|cat| {
                                                let active = category
                                                    .as_deref()
                                                    .is_some_and(|c| c.eq_ignore_ascii_case(&cat));
                                                let pick_cat = cat.clone();
                                                view! {
                                                    <Button
                                                        label=cat
                                                        size=Size::Small
                                                        tone=if active { Tone::Primary } else { Tone::Quiet }
                                                        on_press=Callback::new(move |()| {
                                                            store.set_chat_category(id, Some(pick_cat.clone()));
                                                            on_close.run(());
                                                        })
                                                    />
                                                }
                                            })
                                            .collect_view()}
                                    </div>
                                    <TextField
                                        label="Custom category"
                                        hide_label=true
                                        value=draft
                                        placeholder="Custom category name…"
                                        size=Size::Small
                                        autofocus=true
                                        on_submit=commit
                                    />
                                    <div class="menu__form-actions">
                                        {has_cat.then(|| view! {
                                            <Button
                                                label="Clear"
                                                tone=Tone::Quiet
                                                size=Size::Small
                                                on_press=Callback::new(move |()| {
                                                    store.set_chat_category(id, None);
                                                    on_close.run(());
                                                })
                                            />
                                        })}
                                        <Button
                                            label="Cancel"
                                            tone=Tone::Quiet
                                            size=Size::Small
                                            on_press=Callback::new(move |()| mode.set(Mode::Actions))
                                        />
                                        <Button
                                            label="Apply"
                                            tone=Tone::Primary
                                            size=Size::Small
                                            disabled=Signal::derive(move || draft.with(|v| v.trim().is_empty()))
                                            on_press=commit
                                        />
                                    </div>
                                </div>
                            }
                            .into_any()
                        }
                        Mode::Actions => {
                            let ws_copy = workspace.clone();
                            let init_title = title.clone();
                            let init_cat = category.clone().unwrap_or_default();
                            let delete = Callback::new(move |()| {
                                if sure.get_untracked() {
                                    on_close.run(());
                                    let was_open = frame.view.get_untracked() == View::Chat
                                        && store.current_chat.get_untracked() == id;
                                    store.delete_chat(id);
                                    if was_open {
                                        frame.go(View::Chats);
                                    }
                                } else {
                                    sure.set(true);
                                }
                            });
                            view! {
                                {(!is_open).then(|| view! {
                                    <MenuItem
                                        label="Open"
                                        icon=Glyph::Chat
                                        on_press=Callback::new(move |()| {
                                            on_close.run(());
                                            frame.open_chat(store, id);
                                        })
                                    />
                                })}
                                <MenuItem
                                    label=if pinned { "Unpin" } else { "Pin to top" }
                                    icon=Glyph::Star
                                    on_press=Callback::new(move |()| {
                                        store.pin_chat(id, !pinned);
                                        on_close.run(());
                                    })
                                />
                                <MenuItem
                                    label="Rename…"
                                    icon=Glyph::Edit
                                    on_press=Callback::new(move |()| {
                                        draft.set(init_title.clone());
                                        sure.set(false);
                                        mode.set(Mode::Rename);
                                    })
                                />
                                <MenuItem
                                    label=if category.is_some() { "Change category…" } else { "Categorize…" }
                                    icon=Glyph::Folder
                                    on_press=Callback::new(move |()| {
                                        draft.set(init_cat.clone());
                                        sure.set(false);
                                        mode.set(Mode::Categorize);
                                    })
                                />
                                <MenuSeparator />
                                {busy.then(|| view! {
                                    <MenuItem
                                        label="Stop run"
                                        icon=Glyph::Stop
                                        on_press=Callback::new(move |()| {
                                            store.stop(id);
                                            on_close.run(());
                                        })
                                    />
                                })}
                                {(entry_count > 4).then(|| view! {
                                    <MenuItem
                                        label="Compact context"
                                        icon=Glyph::Refresh
                                        on_press=Callback::new(move |()| {
                                            store.compact_session(id);
                                            on_close.run(());
                                        })
                                    />
                                })}
                                <MenuItem
                                    label="Copy transcript"
                                    icon=Glyph::Copy
                                    on_press=Callback::new(move |()| {
                                        let md = store.export_chat_markdown(id);
                                        copy_text(md, "Copied chat transcript");
                                    })
                                />
                                {(!ws_copy.trim().is_empty()).then(|| {
                                    let ws_path = ws_copy.clone();
                                    view! {
                                        <MenuItem
                                            label="Copy workspace path"
                                            icon=Glyph::Folder
                                            on_press=Callback::new(move |()| {
                                                copy_text(ws_path.clone(), "Copied workspace path");
                                            })
                                        />
                                    }
                                })}
                                <MenuSeparator />
                                <MenuItem
                                    label=Signal::derive(move || {
                                        if sure.get() { "Delete for good" } else { "Delete…" }.to_string()
                                    })
                                    icon=Glyph::Trash
                                    on_press=delete
                                />
                            }
                            .into_any()
                        }
                    }
                }

                Target::Bot(bot_id) => {
                    let bot_info = untrack(|| {
                        store.bot(bot_id).map(|b| {
                            let session_id = b.session;
                            let ws = b.workspace.get();
                            let effective_ws = if ws.trim().is_empty() {
                                store.default_workspace()
                            } else {
                                ws
                            };
                            let (busy, entries) =
                                store.read(session_id, |s| (s.state() == State::Working, s.entries.len()));
                            (b.name, b.name.get(), session_id, effective_ws, busy, entries)
                        })
                    });
                    let Some((name_sig, current_name, session_id, workspace, busy, entry_count)) = bot_info else {
                        return ().into_any();
                    };
                    let is_open = untrack(|| {
                        frame.view.get() == View::Bot && store.current_bot.get() == bot_id
                    });
                    let is_primary = untrack(|| store.primary.get() == Some(bot_id));

                    match mode.get() {
                        Mode::Rename => {
                            let commit = Callback::new(move |()| {
                                let next = draft.get_untracked().trim().to_string();
                                if !next.is_empty() {
                                    name_sig.set(next);
                                }
                                on_close.run(());
                            });
                            view! {
                                <div class="menu__form">
                                    <span class="menu__label">"Rename bot"</span>
                                    <TextField
                                        label="Bot name"
                                        hide_label=true
                                        value=draft
                                        placeholder="Bot name"
                                        size=Size::Small
                                        autofocus=true
                                        on_submit=commit
                                    />
                                    <div class="menu__form-actions">
                                        <Button
                                            label="Cancel"
                                            tone=Tone::Quiet
                                            size=Size::Small
                                            on_press=Callback::new(move |()| mode.set(Mode::Actions))
                                        />
                                        <Button
                                            label="Save"
                                            tone=Tone::Primary
                                            size=Size::Small
                                            disabled=Signal::derive(move || draft.with(|v| v.trim().is_empty()))
                                            on_press=commit
                                        />
                                    </div>
                                </div>
                            }
                            .into_any()
                        }
                        Mode::Actions | Mode::Categorize => {
                            let init_name = current_name.clone();
                            let ws_copy = workspace.clone();
                            let delete = Callback::new(move |()| {
                                if sure.get_untracked() {
                                    on_close.run(());
                                    let was_open = frame.view.get_untracked() == View::Bot
                                        && store.current_bot.get_untracked() == bot_id;
                                    store.delete_bot(bot_id);
                                    if was_open {
                                        frame.go(View::Bots);
                                    }
                                } else {
                                    sure.set(true);
                                }
                            });
                            view! {
                                {(!is_open).then(|| view! {
                                    <MenuItem
                                        label="Open"
                                        icon=Glyph::Bot
                                        on_press=Callback::new(move |()| {
                                            on_close.run(());
                                            frame.open_bot(store, bot_id);
                                        })
                                    />
                                })}
                                <MenuItem
                                    label="Rename…"
                                    icon=Glyph::Edit
                                    on_press=Callback::new(move |()| {
                                        draft.set(init_name.clone());
                                        sure.set(false);
                                        mode.set(Mode::Rename);
                                    })
                                />
                                {(!is_primary).then(|| view! {
                                    <MenuItem
                                        label="Set as default bot"
                                        icon=Glyph::Star
                                        on_press=Callback::new(move |()| {
                                            store.primary.set(Some(bot_id));
                                            on_close.run(());
                                        })
                                    />
                                })}
                                <MenuItem
                                    label="New schedule…"
                                    icon=Glyph::Clock
                                    on_press=Callback::new(move |()| {
                                        store.schedule_draft_bot.set(Some(bot_id));
                                        on_close.run(());
                                        frame.go(View::Schedules);
                                    })
                                />
                                <MenuSeparator />
                                {busy.then(|| view! {
                                    <MenuItem
                                        label="Stop run"
                                        icon=Glyph::Stop
                                        on_press=Callback::new(move |()| {
                                            store.stop(session_id);
                                            on_close.run(());
                                        })
                                    />
                                })}
                                {(entry_count > 4).then(|| view! {
                                    <MenuItem
                                        label="Compact context"
                                        icon=Glyph::Refresh
                                        on_press=Callback::new(move |()| {
                                            store.compact_session(session_id);
                                            on_close.run(());
                                        })
                                    />
                                })}
                                {(!ws_copy.trim().is_empty()).then(|| {
                                    let ws_path = ws_copy.clone();
                                    view! {
                                        <MenuItem
                                            label="Copy workspace path"
                                            icon=Glyph::Folder
                                            on_press=Callback::new(move |()| {
                                                copy_text(ws_path.clone(), "Copied workspace path");
                                            })
                                        />
                                    }
                                })}
                                <MenuSeparator />
                                <MenuItem
                                    label=Signal::derive(move || {
                                        if sure.get() { "Delete bot for good" } else { "Delete bot…" }.to_string()
                                    })
                                    icon=Glyph::Trash
                                    on_press=delete
                                />
                            }
                            .into_any()
                        }
                    }
                }

                Target::Group(session_id) => {
                    let group_info = untrack(|| {
                        store.read(session_id, |s| {
                            s.group.map(|g| {
                                (g.name, g.name.get(), s.state() == State::Working, s.entries.len())
                            })
                        })
                    });
                    let Some((name_sig, current_name, busy, entry_count)) = group_info else {
                        return ().into_any();
                    };
                    let is_open = untrack(|| {
                        frame.view.get() == View::Group && store.current_group.get() == session_id
                    });

                    match mode.get() {
                        Mode::Rename => {
                            let commit = Callback::new(move |()| {
                                let next = draft.get_untracked().trim().to_string();
                                if !next.is_empty() {
                                    name_sig.set(next);
                                }
                                on_close.run(());
                            });
                            view! {
                                <div class="menu__form">
                                    <span class="menu__label">"Rename group"</span>
                                    <TextField
                                        label="Group name"
                                        hide_label=true
                                        value=draft
                                        placeholder="Group name"
                                        size=Size::Small
                                        autofocus=true
                                        on_submit=commit
                                    />
                                    <div class="menu__form-actions">
                                        <Button
                                            label="Cancel"
                                            tone=Tone::Quiet
                                            size=Size::Small
                                            on_press=Callback::new(move |()| mode.set(Mode::Actions))
                                        />
                                        <Button
                                            label="Save"
                                            tone=Tone::Primary
                                            size=Size::Small
                                            disabled=Signal::derive(move || draft.with(|v| v.trim().is_empty()))
                                            on_press=commit
                                        />
                                    </div>
                                </div>
                            }
                            .into_any()
                        }
                        Mode::Actions | Mode::Categorize => {
                            let init_name = current_name.clone();
                            let delete = Callback::new(move |()| {
                                if sure.get_untracked() {
                                    on_close.run(());
                                    let was_open = frame.view.get_untracked() == View::Group
                                        && store.current_group.get_untracked() == session_id;
                                    store.delete_group(session_id);
                                    if was_open {
                                        frame.go(View::Bots);
                                    }
                                } else {
                                    sure.set(true);
                                }
                            });
                            view! {
                                {(!is_open).then(|| view! {
                                    <MenuItem
                                        label="Open"
                                        icon=Glyph::People
                                        on_press=Callback::new(move |()| {
                                            on_close.run(());
                                            frame.open_group(store, session_id);
                                        })
                                    />
                                })}
                                <MenuItem
                                    label="Rename…"
                                    icon=Glyph::Edit
                                    on_press=Callback::new(move |()| {
                                        draft.set(init_name.clone());
                                        sure.set(false);
                                        mode.set(Mode::Rename);
                                    })
                                />
                                {(busy || entry_count > 4).then(|| view! { <MenuSeparator /> })}
                                {busy.then(|| view! {
                                    <MenuItem
                                        label="Stop run"
                                        icon=Glyph::Stop
                                        on_press=Callback::new(move |()| {
                                            store.stop(session_id);
                                            on_close.run(());
                                        })
                                    />
                                })}
                                {(entry_count > 4).then(|| view! {
                                    <MenuItem
                                        label="Compact context"
                                        icon=Glyph::Refresh
                                        on_press=Callback::new(move |()| {
                                            store.compact_session(session_id);
                                            on_close.run(());
                                        })
                                    />
                                })}
                                <MenuSeparator />
                                <MenuItem
                                    label=Signal::derive(move || {
                                        if sure.get() { "Delete group for good" } else { "Delete group…" }.to_string()
                                    })
                                    icon=Glyph::Trash
                                    on_press=delete
                                />
                            }
                            .into_any()
                        }
                    }
                }

                Target::ChatsHeader => {
                    let has_chats = untrack(|| store.sessions.with(|all| all.iter().any(|s| s.is_chat())));
                    let clear = Callback::new(move |()| {
                        if sure.get_untracked() {
                            on_close.run(());
                            store.clear_chats();
                            if frame.view.get_untracked() == View::Chat {
                                frame.go(View::Chats);
                            }
                        } else {
                            sure.set(true);
                        }
                    });
                    view! {
                        <MenuItem
                            label="New chat"
                            icon=Glyph::Plus
                            on_press=Callback::new(move |()| {
                                on_close.run(());
                                frame.go(View::Chats);
                            })
                        />
                        {has_chats.then(|| view! {
                            <MenuSeparator />
                            <MenuItem
                                label=Signal::derive(move || {
                                    if sure.get() { "Clear all chats for good" } else { "Clear all chats…" }.to_string()
                                })
                                icon=Glyph::Trash
                                on_press=clear
                            />
                        })}
                    }
                    .into_any()
                }

                Target::BotsHeader => view! {
                    <MenuItem
                        label="New bot"
                        icon=Glyph::Bot
                        on_press=Callback::new(move |()| {
                            on_close.run(());
                            frame.go(View::NewBot);
                        })
                    />
                    <MenuItem
                        label="New group"
                        icon=Glyph::People
                        on_press=Callback::new(move |()| {
                            on_close.run(());
                            frame.go(View::NewGroup);
                        })
                    />
                    <MenuSeparator />
                    <MenuItem
                        label="View all bots"
                        icon=Glyph::Search
                        on_press=Callback::new(move |()| {
                            on_close.run(());
                            frame.go(View::Bots);
                        })
                    />
                }
                .into_any(),

                Target::SchedulesHeader => {
                    let (total, any_on) = untrack(|| {
                        store.routines.with(|all| {
                            (all.len(), all.iter().any(|r| r.on.get()))
                        })
                    });
                    view! {
                        <MenuItem
                            label="New schedule"
                            icon=Glyph::Plus
                            on_press=Callback::new(move |()| {
                                let default_bot = store
                                    .primary
                                    .get_untracked()
                                    .or_else(|| store.bots.with_untracked(|b| b.first().map(|x| x.id)));
                                store.schedule_draft_bot.set(default_bot);
                                on_close.run(());
                                frame.go(View::Schedules);
                            })
                        />
                        {(total > 0).then(|| view! {
                            <MenuSeparator />
                            <MenuItem
                                label=if any_on { "Pause all schedules" } else { "Resume all schedules" }
                                icon=Glyph::Clock
                                on_press=Callback::new(move |()| {
                                    store.set_all_routines_enabled(!any_on);
                                    on_close.run(());
                                })
                            />
                        })}
                    }
                    .into_any()
                }

                Target::MemoryHeader => {
                    let has_global = untrack(|| store.global_fact_count() > 0);
                    let clear = Callback::new(move |()| {
                        if sure.get_untracked() {
                            on_close.run(());
                            store.clear_facts(super::store::MemorySelection::Global);
                        } else {
                            sure.set(true);
                        }
                    });
                    view! {
                        <MenuItem
                            label="Open Memory"
                            icon=Glyph::Memory
                            on_press=Callback::new(move |()| {
                                on_close.run(());
                                frame.go(View::Memory);
                            })
                        />
                        {has_global.then(|| view! {
                            <MenuSeparator />
                            <MenuItem
                                label=Signal::derive(move || {
                                    if sure.get() { "Clear global memory for good" } else { "Clear global memory…" }.to_string()
                                })
                                icon=Glyph::Trash
                                on_press=clear
                            />
                        })}
                    }
                    .into_any()
                }

                Target::SettingsHeader => {
                    let jump = move |tab: SettingsTab| {
                        Callback::new(move |()| {
                            on_close.run(());
                            frame.open_settings(tab);
                        })
                    };
                    view! {
                        <span class="menu__label">"Jump to settings"</span>
                        <MenuItem label="General" icon=Glyph::Settings on_press=jump(SettingsTab::General) />
                        <MenuItem label="Providers & keys" icon=Glyph::Key on_press=jump(SettingsTab::Providers) />
                        <MenuItem label="Models" icon=Glyph::Machine on_press=jump(SettingsTab::Models) />
                        <MenuItem label="Workspace & shell" icon=Glyph::Folder on_press=jump(SettingsTab::Workspace) />
                        <MenuItem label="Permissions" icon=Glyph::Shield on_press=jump(SettingsTab::Permissions) />
                        <MenuItem label="Tools & MCP" icon=Glyph::Plug on_press=jump(SettingsTab::Tools) />
                        <MenuItem label="Automation" icon=Glyph::Clock on_press=jump(SettingsTab::Automation) />
                        <MenuItem label="Data & system" icon=Glyph::Terminal on_press=jump(SettingsTab::System) />
                    }
                    .into_any()
                }
            }}
        </Menu>
    }
}
