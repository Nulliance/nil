//! The finder: Ctrl+K from anywhere, to jump to a chat, a bot or a place.

use leptos::{ev, html, prelude::*};

use super::{settings::SettingsTab, store::Store, Frame, View};
use crate::components::{leave_behind, Glyph, Mark, Row, TextField};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Chat(u32),
    Bot(u32),
    Group(u32),
    Place(View, &'static str),
    Setting(SettingsTab, &'static str),
}

const PLACES: [(View, &str); 10] = [
    (View::Chats, "New chat"),
    (View::Dashboard, "Dashboard"),
    (View::Chats, "Chats"),
    (View::Bots, "Bots"),
    (View::NewBot, "New bot"),
    (View::NewGroup, "New group"),
    (View::Schedules, "Schedules"),
    (View::Skills, "Agent capabilities"),
    (View::Memory, "Memory"),
    (View::Settings, "Settings"),
];

const SETTING_SECTIONS: [(SettingsTab, &str); 9] = [
    (SettingsTab::General, "Settings · General & appearance"),
    (SettingsTab::General, "Settings · Personalization & your instructions"),
    (SettingsTab::Providers, "Settings · Providers & API keys"),
    (SettingsTab::Models, "Settings · Models & generation"),
    (SettingsTab::Workspace, "Settings · Workspace & shell"),
    (SettingsTab::Permissions, "Settings · Permissions & safety"),
    (SettingsTab::Tools, "Settings · Tools & MCP servers"),
    (SettingsTab::Automation, "Settings · Memory, subagents & schedules"),
    (SettingsTab::System, "Settings · Data & system"),
];

/// The most results shown at once.
const SHOWN: usize = 8;

#[component]
pub fn Palette(store: Store, frame: Frame) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let marked = RwSignal::new(0usize);

    let found = Memo::new(move |_| {
        let needle = query.get().trim().to_lowercase();
        let matches = |text: &str| text.to_lowercase().contains(&needle);
        let chats = store.sessions.with(|all| {
            all.iter()
                .filter(|s| s.is_chat() && matches(&s.title))
                .map(|s| Hit::Chat(s.id))
                .collect::<Vec<_>>()
        });
        let bots = store
            .bots
            .get()
            .into_iter()
            .filter(|b| matches(&b.name.get()))
            .map(|b| Hit::Bot(b.id));
        let groups = store
            .groups()
            .into_iter()
            .filter(|&id| matches(&store.group_name(id)))
            .map(Hit::Group);
        let places = PLACES
            .iter()
            .filter(|(_, name)| matches(name))
            .map(|&(view, name)| Hit::Place(view, name));
        let settings_hits = SETTING_SECTIONS
            .iter()
            .filter(|(_, name)| !needle.is_empty() && matches(name))
            .map(|&(tab, name)| Hit::Setting(tab, name));
        chats
            .into_iter()
            .chain(bots)
            .chain(groups)
            .chain(places)
            .chain(settings_hits)
            .take(SHOWN)
            .collect::<Vec<_>>()
    });
    Effect::new(move |_| {
        query.track();
        marked.set(0);
    });

    let close = move || frame.finding.set(false);
    let open = move |hit| match hit {
        Hit::Chat(id) => frame.open_chat(store, id),
        Hit::Bot(id) => frame.open_bot(store, id),
        Hit::Group(id) => frame.open_group(store, id),
        Hit::Place(view, _) => frame.go(view),
        Hit::Setting(tab, _) => frame.open_settings(tab),
    };

    let on_keydown = move |event: ev::KeyboardEvent| {
        let count = found.with_untracked(Vec::len);
        match event.key().as_str() {
            "ArrowDown" if count > 0 => {
                event.prevent_default();
                marked.update(|m| *m = (*m + 1) % count);
            }
            "ArrowUp" if count > 0 => {
                event.prevent_default();
                marked.update(|m| *m = (*m + count - 1) % count);
            }
            "Enter" => {
                event.prevent_default();
                if let Some(hit) = found.with_untracked(|f| f.get(marked.get_untracked()).copied())
                {
                    open(hit);
                }
            }
            "Escape" => {
                event.prevent_default();
                close();
            }
            _ => {}
        }
    };

    let results = move || {
        found
            .get()
            .into_iter()
            .enumerate()
            .map(|(index, hit)| {
                let selected = Signal::derive(move || marked.get() == index);
                let press = Callback::new(move |()| open(hit));
                match hit {
                    Hit::Chat(id) => {
                        let title = Signal::derive(move || store.read(id, |s| s.title.clone()));
                        let meta = Signal::derive(move || {
                            format!("Chat · {}", store.read(id, |s| s.when.clone()))
                        });
                        let state = Signal::derive(move || store.read(id, |s| s.state()));
                        view! {
                            <Row title=title meta=meta state=state selected=selected on_press=press />
                        }
                        .into_any()
                    }
                    Hit::Bot(id) => {
                        let name = Signal::derive(move || store.bot_name(id));
                        let state = Signal::derive(move || store.bot_state(id));
                        let mark = Mark::Bot(Signal::derive(move || store.look(id)));
                        view! {
                            <Row title=name meta="Bot" mark=Some(mark) state=state selected=selected on_press=press />
                        }
                        .into_any()
                    }
                    Hit::Group(id) => {
                        let name = Signal::derive(move || store.group_name(id));
                        let state = Signal::derive(move || store.read(id, |s| s.state()));
                        let mark = Mark::Group(Signal::derive(move || store.looks(id)));
                        view! {
                            <Row title=name meta="Group" mark=Some(mark) state=state selected=selected on_press=press />
                        }
                        .into_any()
                    }
                    Hit::Place(_, name) => view! {
                        <Row title=name meta="Page" selected=selected on_press=press />
                    }
                    .into_any(),
                    Hit::Setting(_, name) => view! {
                        <Row title=name meta="Settings" selected=selected on_press=press />
                    }
                    .into_any(),
                }
            })
            .collect_view()
    };

    let root = NodeRef::<html::Div>::new();
    leave_behind(root);

    view! {
        <div class="palette" node_ref=root on:keydown=on_keydown>
            <div class="palette__scrim" aria-hidden="true" on:click=move |_| close()></div>
            <div class="palette__box rimmed" role="dialog" aria-modal="true" aria-label="Find">
                <TextField
                    label="Find a chat, bot or page"
                    hide_label=true
                    value=query
                    placeholder="Find a chat, bot or page"
                    icon=Glyph::Search
                    autofocus=true
                />
                <div class="palette__list">{results}</div>
                <Show when=move || found.with(Vec::is_empty)>
                    <p class="group__more">"Nothing has that in its name."</p>
                </Show>
            </div>
        </div>
    }
}
