//! Replying to a few words of what the agent said: select them and a small
//! plate offers Reply. The words travel with the answer as a Markdown quote, so
//! that the agent sees what is being answered, and the chat shows them above it.
//! Looks are defined in `menu.css`.

use leptos::{
    ev, leptos_dom::helpers::set_timeout, portal::Portal, prelude::*, wasm_bindgen::JsCast,
};
use std::time::Duration;

use super::message_menu::anchor;
use crate::components::{Glyph, Icon};

/// The most of a selection that is carried along.
const MOST: usize = 600;

/// Gap between the selection and the plate.
const GAP: f64 = 8.0;

/// Words picked out of one reply.
#[derive(Clone, PartialEq)]
struct Selected {
    entry: u32,
    text: String,
    /// The middle of the top and the bottom of the selection, on the screen.
    above: (f64, f64),
    below: f64,
}

/// What is selected, if it lies inside one finished reply of this chat.
fn selected(session: u32) -> Option<Selected> {
    let selection = window().get_selection().ok().flatten()?;
    if selection.is_collapsed() {
        return None;
    }
    let text = String::from(selection.to_string()).trim().to_string();
    if text.is_empty() {
        return None;
    }
    let reply_of = |node: Option<web_sys::Node>| {
        let node = node?;
        let el = node
            .dyn_ref::<web_sys::Element>()
            .cloned()
            .or_else(|| node.parent_element())?;
        el.closest(".reply").ok().flatten()
    };
    let reply = reply_of(selection.anchor_node())?;
    if !reply.is_same_node(
        reply_of(selection.focus_node())
            .as_ref()
            .map(|r| r.as_ref()),
    ) {
        return None;
    }
    // Words still arriving are being redrawn
    if reply.class_list().contains("is-streaming") {
        return None;
    }
    let entry = reply.closest(".entry").ok().flatten()?;
    let id = entry.id();
    let entry: u32 = id.rsplit('-').next()?.parse().ok()?;
    if id != anchor(session, entry) {
        return None;
    }
    let place = selection.get_range_at(0).ok()?.get_bounding_client_rect();
    Some(Selected {
        entry,
        text,
        above: (place.left() + place.width() / 2.0, place.top()),
        below: place.bottom(),
    })
}

/// A plate over selected words, offering to answer them.
#[component]
pub fn SelectionReply(session: u32, on_quote: Callback<(u32, String)>) -> impl IntoView {
    let found = RwSignal::new(None::<Selected>);

    // A selection is settled once the pointer or the keys have let go of it
    let look = move || {
        set_timeout(
            move || {
                let next = selected(session);
                if found.try_get_untracked().as_ref() != Some(&next) {
                    found.try_set(next);
                }
            },
            Duration::from_millis(0),
        );
    };
    let _released = window_event_listener(ev::mouseup, move |_| look());
    let _keys = window_event_listener(ev::keyup, move |event| {
        if event.shift_key() || event.key() == "Shift" {
            look();
        }
    });

    move || {
        found.get().map(|picked| {
            // Only attach dismiss listeners while a selection popup is actually open
            // so scrolling/resizing/Escape incur zero global overhead when idle.
            let _scrolled = window_event_listener(ev::wheel, move |_| {
                if found.try_get_untracked().flatten().is_some() {
                    found.try_set(None);
                }
            });
            let _resized = window_event_listener(ev::resize, move |_| {
                if found.try_get_untracked().flatten().is_some() {
                    found.try_set(None);
                }
            });
            let _typed = window_event_listener(ev::keydown, move |event| {
                if event.key() == "Escape" && found.try_get_untracked().flatten().is_some() {
                    found.try_set(None);
                }
            });
            // Above the words, or below them where there is no room above
            let rising = picked.above.1 >= 48.0;
            let top = if rising {
                picked.above.1 - GAP
            } else {
                picked.below + GAP
            };
            let entry = picked.entry;
            let text = StoredValue::new(picked.text.clone());
            view! {
                <Portal>
                    <div
                        class="selection-reply rimmed"
                        class=("selection-reply--below", !rising)
                        style:left=format!("{}px", picked.above.0)
                        style:top=format!("{top}px")
                        // Keeps the words selected and the keyboard where it was
                        on:mousedown=|event: ev::MouseEvent| event.prevent_default()
                    >
                        <button
                            type="button"
                            class="menu__item"
                            on:click=move |_| {
                                found.set(None);
                                if let Ok(Some(selection)) = window().get_selection() {
                                    let _ = selection.remove_all_ranges();
                                }
                                on_quote.run((entry, text.get_value()));
                            }
                        >
                            <Icon glyph=Glyph::Reply />
                            <span>"Reply"</span>
                        </button>
                    </div>
                </Portal>
            }
        })
    }
}

/// The words, as a Markdown quote ahead of the answer.
pub fn quoted(words: &str, answer: &str) -> String {
    let words = words.trim();
    let words = match words.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}…", words[..end].trim_end()),
        None => words.to_string(),
    };
    let quote: Vec<String> = words
        .lines()
        .map(|line| match line.trim_end() {
            "" => ">".to_string(),
            line => format!("> {line}"),
        })
        .collect();
    format!("{}\n\n{}", quote.join("\n"), answer.trim_start())
}

/// What a message quotes, and the rest of it. Only a quote that opens the
/// message and ends in a blank line counts.
pub fn unquoted(text: &str) -> (Option<String>, &str) {
    if !text.starts_with('>') {
        return (None, text);
    }
    let mut words = Vec::new();
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end();
        let Some(rest) = bare.strip_prefix('>') else {
            break;
        };
        words.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        end += line.len();
    }
    let rest = &text[end..];
    // A quote is told from the answer by the blank line after it
    if end == text.len() || !rest.starts_with(['\n', '\r']) {
        return (None, text);
    }
    (
        Some(words.join("\n")),
        rest.trim_start_matches(['\r', '\n']),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_go_ahead_of_the_answer_and_come_back_out() {
        let text = quoted("one\n\ntwo", "Why?");
        assert_eq!(text, "> one\n>\n> two\n\nWhy?");
        let (words, answer) = unquoted(&text);
        assert_eq!(words.as_deref(), Some("one\n\ntwo"));
        assert_eq!(answer, "Why?");
    }

    #[test]
    fn long_words_are_cut() {
        let text = quoted(&"a".repeat(MOST + 50), "?");
        let (words, _) = unquoted(&text);
        assert_eq!(words.unwrap().chars().count(), MOST + 1);
    }

    #[test]
    fn ordinary_messages_are_left_alone() {
        for text in ["hello", "> just a quote", "> a\nb", "", ">"] {
            assert_eq!(unquoted(text), (None, text), "{text:?}");
        }
    }
}
