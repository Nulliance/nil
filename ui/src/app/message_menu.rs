//! What can be done with a message, as asked for by a right click, and how a
//! quote leads back to what it quotes.

use std::time::Duration;

use leptos::{ev, leptos_dom::helpers::set_timeout, prelude::*, wasm_bindgen::JsCast};

use super::store::{Kind, Store};
use crate::components::{EmojiPicker, Glyph, Menu, MenuItem};

/// The reactions kept one press away.
const QUICK: [(&str, &str); 6] = [
    ("❤️", "Love"),
    ("👍", "Like"),
    ("👎", "Dislike"),
    ("😂", "Laugh"),
    ("‼️", "Emphasize"),
    ("❓", "Question"),
];

/// How long a message stays lit after being led to.
const FOUND_FOR: Duration = Duration::from_millis(1400);

/// The message a menu was asked for on, and where.
#[derive(Clone)]
pub struct Picked {
    pub entry: u32,
    at: (i32, i32),
    /// Whatever text was selected at the time.
    selection: String,
}

impl Picked {
    pub fn new(entry: u32, at: (i32, i32)) -> Self {
        let selection = window()
            .get_selection()
            .ok()
            .flatten()
            .map(|selection| String::from(selection.to_string()))
            .unwrap_or_default();
        Self {
            entry,
            at,
            selection,
        }
    }
}

/// The place of a message on the page.
pub fn anchor(session: u32, entry: u32) -> String {
    format!("entry-{session}-{entry}")
}

/// Brings a message into view and lights it for a moment.
pub fn reveal(session: u32, entry: u32) {
    let Some(el) = document().get_element_by_id(&anchor(session, entry)) else {
        return;
    };
    let options = web_sys::ScrollIntoViewOptions::new();
    options.set_block(web_sys::ScrollLogicalPosition::Nearest);
    el.scroll_into_view_with_scroll_into_view_options(&options);
    let _ = el.set_attribute("data-found", "");
    set_timeout(
        move || {
            let _ = el.remove_attribute("data-found");
        },
        FOUND_FOR,
    );
}

/// A message that is not a bubble, made to answer a right click, or Enter.
#[component]
pub fn Pickable(
    menu: RwSignal<Option<Picked>>,
    session: u32,
    entry: u32,
    children: Children,
) -> impl IntoView {
    view! {
        <div
            class="entry"
            id=anchor(session, entry)
            tabindex="0"
            on:contextmenu=move |event: ev::MouseEvent| {
                event.prevent_default();
                menu.set(Some(Picked::new(entry, (event.client_x(), event.client_y()))));
            }
            on:keydown=move |event: ev::KeyboardEvent| {
                let target = event
                    .target()
                    .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                    .filter(|t| t.class_list().contains("entry"));
                if let Some(target) = target.filter(|_| event.key() == "Enter") {
                    event.prevent_default();
                    let place = target.get_bounding_client_rect();
                    menu.set(Some(Picked::new(entry, (place.left() as i32, place.bottom() as i32))));
                }
            }
        >
            {children()}
        </div>
    }
}

#[component]
pub fn MessageMenu(
    store: Store,
    session: u32,
    picked: Picked,
    /// Whether emoji can be put on it.
    #[prop(optional)]
    reacting: bool,
    on_reply: Callback<u32>,
    /// Offered on what you said, where it can be changed.
    #[prop(optional)]
    on_edit: Option<Callback<u32>>,
    /// Offered on assistant replies, to re-run with the active model.
    #[prop(optional)]
    on_regenerate: Option<Callback<u32>>,
    /// Offered on what was said, to go another way from there in a new chat.
    #[prop(optional)]
    on_branch: Option<Callback<u32>>,
    #[prop(optional)] deleting: bool,
    on_close: Callback<()>,
) -> impl IntoView {
    let entry = picked.entry;
    let (mine, assistant_reply, yours) = untrack(|| {
        store.read(session, |s| {
            s.entry(entry).map_or_else(Default::default, |e| {
                let yours: Vec<String> = e
                    .reactions
                    .iter()
                    .filter(|r| r.by.is_none())
                    .map(|r| r.emoji.clone())
                    .collect();
                (
                    matches!(e.kind, Kind::Said { .. }),
                    matches!(e.kind, Kind::Reply(_) | Kind::Streaming(_)),
                    yours,
                )
            })
        })
    });
    let words = untrack(|| store.words(session, entry)).map(|(_, text)| text);
    // A selection within the message is what gets copied
    let copied = StoredValue::new(words.map(|text| {
        let selected = picked.selection.trim();
        if !selected.is_empty() && text.contains(selected) {
            selected.to_string()
        } else {
            text
        }
    }));
    let yours = StoredValue::new(yours);
    // Showing every emoji, and asking again before deleting
    let full = RwSignal::new(false);
    let sure = RwSignal::new(false);

    let react = Callback::new(move |emoji: String| {
        on_close.run(());
        store.react(session, entry, &emoji);
    });
    let reply = Callback::new(move |()| {
        on_close.run(());
        on_reply.run(entry);
    });
    let copy = Callback::new(move |()| {
        if let Some(text) = copied.get_value() {
            crate::clipboard::copy(&text, move |ok| {
                if !ok {
                    store.toast("Copy failed", true);
                }
            });
        }
        on_close.run(());
    });
    let edit = on_edit.filter(|_| mine).map(|on_edit| {
        Callback::new(move |()| {
            on_close.run(());
            on_edit.run(entry);
        })
    });
    let regenerate = on_regenerate.filter(|_| assistant_reply).map(|on_regen| {
        Callback::new(move |()| {
            on_close.run(());
            on_regen.run(entry);
        })
    });
    let said = mine || assistant_reply;
    let branch = on_branch.filter(|_| said).map(|on_branch| {
        Callback::new(move |()| {
            on_close.run(());
            on_branch.run(entry);
        })
    });
    let delete = Callback::new(move |()| {
        if sure.get_untracked() {
            on_close.run(());
            store.delete_message(session, entry);
        } else {
            sure.set(true);
        }
    });

    view! {
        <Menu
            at=picked.at
            label="Message"
            grown=Signal::derive(move || full.get())
            on_close=on_close
        >
            {reacting.then(|| view! {
                <div class="menu__quick" role="group" aria-label="React">
                    {QUICK
                        .into_iter()
                        .map(|(emoji, name)| {
                            let chosen = yours.with_value(|all| all.iter().any(|e| e == emoji));
                            view! {
                                <button
                                    type="button"
                                    class="emoji__choice"
                                    class=("is-chosen", chosen)
                                    aria-pressed=chosen.to_string()
                                    aria-label=name
                                    title=name
                                    on:click=move |_| react.run(emoji.to_string())
                                >
                                    {emoji}
                                </button>
                            }
                        })
                        .collect_view()}
                    <button
                        type="button"
                        class="emoji__choice"
                        class:is-chosen=move || full.get()
                        aria-expanded=move || full.get().to_string()
                        aria-label="Any emoji"
                        title="Any emoji"
                        on:click=move |_| full.update(|open| *open = !*open)
                    >
                        <crate::components::Icon glyph=Glyph::Plus />
                    </button>
                </div>
            })}
            <Show
                when=move || full.get()
                fallback=move || view! {
                    <MenuItem label="Reply" icon=Glyph::Reply on_press=reply />
                    <MenuItem label="Copy" icon=Glyph::Copy on_press=copy />
                    {regenerate.map(|regen| view! { <MenuItem label="Regenerate" icon=Glyph::Refresh on_press=regen /> })}
                    {edit.map(|edit| view! { <MenuItem label="Edit" icon=Glyph::Edit on_press=edit /> })}
                    {branch.map(|branch| view! {
                        <MenuItem label="Branch in new chat" icon=Glyph::Branch on_press=branch />
                    })}
                    {deleting.then(|| view! {
                        <MenuItem
                            label=Signal::derive(move || {
                                if sure.get() { "Delete for good" } else { "Delete…" }.to_string()
                            })
                            icon=Glyph::Trash
                            on_press=delete
                        />
                    })}
                }
            >
                <EmojiPicker on_pick=react />
            </Show>
        </Menu>
    }
}
