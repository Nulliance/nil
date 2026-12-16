//! The finder: Ctrl+K or Ctrl+F from anywhere, to jump to a chat, a bot, a
//! place, or a message in any conversation.

use std::time::Duration;

use leptos::{
    ev, html,
    leptos_dom::helpers::{request_animation_frame, set_timeout_with_handle},
    prelude::*,
    wasm_bindgen::JsCast,
};

use super::{
    message_menu::{anchor, reveal},
    settings::SettingsTab,
    store::{Kind, Store},
    Frame, View,
};
use crate::components::{cycle_tab, leave_behind, return_focus, Glyph, Mark, Row, TextField};

#[derive(Clone, PartialEq, Eq)]
enum Hit {
    Chat(u32),
    Bot(u32),
    Group(u32),
    Place(View, &'static str),
    Setting(SettingsTab, &'static str),
    /// A message: its conversation, the entry, and its precomputed snippet.
    Message(u32, u32, String),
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

/// The most results shown at once, of names and of messages each.
const SHOWN: usize = 8;

/// Messages are searched once this much is typed.
const LEAST_TO_SEARCH: usize = 2;

/// How much of a message is shown around what was found, in characters.
const BEFORE: usize = 32;
const AFTER: usize = 96;

/// The words of a message around `at`, on one line, with an ellipsis where
/// some is left out.
fn snippet(text: &str, at: usize) -> String {
    let at_char = text.get(..at).map_or(0, |head| head.chars().count());
    let start = at_char.saturating_sub(BEFORE);
    let words: String = text
        .chars()
        .skip(start)
        .take(BEFORE + AFTER)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let cut_before = start > 0;
    // Begin on a whole word, where the cut fell inside one
    let mid_word = cut_before && text.chars().nth(start - 1).is_some_and(|c| !c.is_whitespace());
    let words = words
        .split(' ')
        .skip(usize::from(mid_word))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let cut_after = text.chars().count() > start + BEFORE + AFTER;
    format!(
        "{}{words}{}",
        if cut_before { "…" } else { "" },
        if cut_after { "…" } else { "" }
    )
}

/// Where `needle`, already lowercase, is in `text`, ignoring case.
/// Zero-allocation fast path for ASCII needles (the common case).
fn find_in(text: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.is_ascii() {
        let h = text.as_bytes();
        let n = needle.as_bytes();
        if h.len() < n.len() {
            return None;
        }
        let first = n[0];
        let limit = h.len() - n.len();
        let mut i = 0;
        while i <= limit {
            if h[i].to_ascii_lowercase() == first
                && h[i + 1..i + n.len()]
                    .iter()
                    .zip(&n[1..])
                    .all(|(&a, &b)| a.to_ascii_lowercase() == b)
            {
                return Some(i);
            }
            i += 1;
        }
        return None;
    }
    let lower = text.to_lowercase();
    let at = lower.find(needle)?;
    // Lowercasing can change a text's length; then show it from the start
    Some(if lower.len() == text.len() { at } else { 0 })
}

/// Waits for a message to be drawn, then brings it into view.
fn reveal_once_drawn(session: u32, entry: u32, tries: u32) {
    request_animation_frame(move || {
        if document().get_element_by_id(&anchor(session, entry)).is_some() {
            reveal(session, entry);
        } else if tries > 0 {
            reveal_once_drawn(session, entry, tries - 1);
        }
    });
}

#[component]
pub fn Palette(store: Store, frame: Frame) -> impl IntoView {
    let root = NodeRef::<html::Div>::new();
    leave_behind(root);
    return_focus();
    let list = NodeRef::<html::Div>::new();
    let query = RwSignal::new(String::new());
    let msg_query = RwSignal::new(String::new());
    let marked = RwSignal::new(0usize);
    let pending_msg_search = StoredValue::new(None::<TimeoutHandle>);

    // Debounce full-history message scan slightly while keeping name/page hits 0ms instant
    Effect::new(move |_| {
        let q = query.get();
        if let Some(handle) = pending_msg_search.try_update_value(Option::take).flatten() {
            handle.clear();
        }
        if q.trim().chars().count() < LEAST_TO_SEARCH {
            if !msg_query.get_untracked().is_empty() {
                msg_query.set(String::new());
            }
            return;
        }
        if let Ok(handle) = set_timeout_with_handle(
            move || {
                let _ = msg_query.try_set(q);
            },
            Duration::from_millis(75),
        ) {
            let _ = pending_msg_search.try_set_value(Some(handle));
        }
    });

    on_cleanup(move || {
        if let Some(handle) = pending_msg_search.try_update_value(Option::take).flatten() {
            handle.clear();
        }
    });

    // The conversation showing now, whose messages come first
    let showing = move || match frame.view.get_untracked() {
        View::Chat => Some(store.current_chat.get_untracked()),
        View::Group => Some(store.current_group.get_untracked()),
        View::Bot => {
            let bot = store.current_bot.get_untracked();
            store
                .sessions
                .with_untracked(|all| all.iter().find(|s| s.bot == Some(bot)).map(|s| s.id))
        }
        _ => None,
    };
    let message_hits = Memo::new(move |_| -> Vec<Hit> {
        let needle = msg_query.get().trim().to_lowercase();
        if needle.chars().count() < LEAST_TO_SEARCH {
            return Vec::new();
        }
        let first = showing();
        store.sessions.with_untracked(|all| {
            let order = all
                .iter()
                .filter(|s| Some(s.id) == first)
                .chain(all.iter().filter(|s| Some(s.id) != first));
            let mut hits = Vec::new();
            for session in order {
                // Newest first, as the most likely sought
                for entry in session.entries.iter().rev() {
                    let text = match &entry.kind {
                        Kind::Said { text, .. } | Kind::Reply(text) => text,
                        _ => continue,
                    };
                    if let Some(at) = find_in(text, &needle) {
                        hits.push(Hit::Message(session.id, entry.id, snippet(text, at)));
                        if hits.len() == SHOWN {
                            return hits;
                        }
                    }
                }
            }
            hits
        })
    });

    let found = Memo::new(move |_| {
        let needle = query.get().trim().to_lowercase();
        let matches = |text: &str| find_in(text, &needle).is_some();
        let chats = store.sessions.with(|all| {
            all.iter()
                .filter(|s| s.is_chat() && matches(&s.title))
                .map(|s| Hit::Chat(s.id))
                .collect::<Vec<_>>()
        });
        let bots = store.bots.with(|all| {
            all.iter()
                .filter(|b| matches(&b.name.get()))
                .map(|b| Hit::Bot(b.id))
                .collect::<Vec<_>>()
        });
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
        let mut out: Vec<Hit> = chats
            .into_iter()
            .chain(bots)
            .chain(groups)
            .take(SHOWN)
            .collect();
        // A busy history must not crowd out a matching page or settings
        // section. Keep the empty-query shortlist short.
        if needle.is_empty() {
            out.extend(places.take(SHOWN.saturating_sub(out.len())));
        } else {
            out.extend(places);
            out.extend(settings_hits);
        }
        if msg_query.with(|last| query.with(|now| last == now)) {
            out.extend(message_hits.get());
        }
        out
    });
    Effect::new(move |_| {
        query.track();
        marked.set(0);
        if let Some(el) = list.get_untracked() {
            el.set_scroll_top(0);
        }
    });

    let close = move || frame.finding.set(false);
    let open = move |hit: Hit| match hit {
        Hit::Chat(id) => frame.open_chat(store, id),
        Hit::Bot(id) => frame.open_bot(store, id),
        Hit::Group(id) => frame.open_group(store, id),
        Hit::Place(view, _) => frame.go(view),
        Hit::Setting(tab, _) => frame.open_settings(tab),
        Hit::Message(session, entry, _) => {
            close();
            frame.open_session(store, session);
            // Up to about two seconds for the conversation to come in
            reveal_once_drawn(session, entry, 120);
        }
    };

    let focus_row = move |event: ev::FocusEvent| {
        let Some(target) = event.target().and_then(|node| node.dyn_into::<web_sys::Element>().ok()) else {
            return;
        };
        let Some(el) = list.get_untracked() else { return };
        if let Ok(rows) = el.query_selector_all(".row") {
            if let Some(index) = (0..rows.length()).find(|&i| target.is_same_node(rows.item(i).as_ref())) {
                marked.set(index as usize);
            }
        }
    };
    let reveal_mark = move |typing: bool| {
        request_animation_frame(move || {
            let Some(el) = list.try_get_untracked().flatten() else { return };
            if let Ok(Some(hit)) = el.query_selector(".is-selected") {
                if !typing {
                    if let Some(row) = hit.dyn_ref::<web_sys::HtmlElement>() {
                        let _ = row.focus();
                    }
                }
                let options = web_sys::ScrollIntoViewOptions::new();
                options.set_block(web_sys::ScrollLogicalPosition::Nearest);
                hit.scroll_into_view_with_scroll_into_view_options(&options);
            }
        });
    };
    let on_keydown = move |event: ev::KeyboardEvent| {
        if event.is_composing() || event.default_prevented() {
            return;
        }
        let typing = event.target().and_then(|node| node.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|el| el.tag_name() == "INPUT");
        let count = found.with_untracked(Vec::len);
        match event.key().as_str() {
            "Tab" => cycle_tab(root, &event),
            "ArrowDown" if count > 0 => {
                event.prevent_default();
                marked.update(|m| *m = (*m + 1) % count);
                reveal_mark(typing);
            }
            "ArrowUp" if count > 0 => {
                event.prevent_default();
                marked.update(|m| *m = (*m + count - 1) % count);
                reveal_mark(typing);
            }
            "Enter" if typing => {
                event.prevent_default();
                if let Some(hit) = found.with_untracked(|f| f.get(marked.get_untracked()).cloned())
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
                let hit_for_press = hit.clone();
                let press = Callback::new(move |()| open(hit_for_press.clone()));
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
                    Hit::Message(session, _, words) => {
                        let meta = Signal::derive(move || {
                            let (bot, group, title) =
                                store.read(session, |s| (s.bot, s.group.is_some(), s.title.clone()));
                            let place = match (bot, group) {
                                (Some(bot), _) => store.bot_name(bot),
                                (None, true) => store.group_name(session),
                                (None, false) => title,
                            };
                            format!("Message · {place}")
                        });
                        view! {
                            <Row title=words meta=meta icon=Glyph::Chat selected=selected on_press=press />
                        }
                        .into_any()
                    }
                }
            })
            .collect_view()
    };

    view! {
        <div class="palette" node_ref=root on:keydown=on_keydown>
            <div class="palette__scrim" aria-hidden="true" on:click=move |_| close()></div>
            <div class="palette__box rimmed" role="dialog" aria-modal="true" aria-label="Find">
                <TextField
                    label="Find a chat, bot, page or message"
                    hide_label=true
                    value=query
                    placeholder="Find a chat, bot, page or message"
                    icon=Glyph::Search
                    autofocus=true
                />
                <div class="palette__list" node_ref=list on:focusin=focus_row>{results}</div>
                <p class="visually-hidden" role="status">
                    {move || {
                        let count = found.with(Vec::len);
                        if count == 0 { "No results".to_string() }
                        else { format!("Result {} of {count}", (marked.get() + 1).min(count)) }
                    }}
                </p>
                <Show when=move || found.with(Vec::is_empty)>
                    <p class="group__more">"No matches. Try a chat, bot or setting."</p>
                </Show>
                <div class="palette__keys" aria-hidden="true">
                    <span><kbd>"↑ ↓"</kbd>" Navigate"</span>
                    <span><kbd>"Enter"</kbd>" Open"</span>
                    <span><kbd>"Esc"</kbd>" Close"</span>
                </div>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_found_and_shown_around_the_match() {
        let text = format!("{}The Needle is here.\n\nAnd more after it.", "word ".repeat(20));
        let at = find_in(&text, "needle").unwrap();
        let shown = snippet(&text, at);
        assert!(shown.starts_with('…'));
        assert!(shown.contains("The Needle is here. And more after it."));
        assert!(!shown.ends_with('…'));
        assert_eq!(find_in("Nothing", "needle"), None);
        assert_eq!(snippet("Short", 0), "Short");
    }
}
