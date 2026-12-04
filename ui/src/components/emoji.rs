//! Every emoji, by kind or by name. Looks are defined in `emoji.css`.

use emojis::Group;
use leptos::prelude::*;

use super::{Glyph, TextField};

/// Each kind, with the emoji that stands for it.
const KINDS: [(Group, &str, &str); 9] = [
    (Group::SmileysAndEmotion, "😀", "Smileys"),
    (Group::PeopleAndBody, "👋", "People"),
    (Group::AnimalsAndNature, "🐻", "Nature"),
    (Group::FoodAndDrink, "🍎", "Food"),
    (Group::TravelAndPlaces, "🚀", "Travel"),
    (Group::Activities, "⚽", "Activities"),
    (Group::Objects, "💡", "Objects"),
    (Group::Symbols, "✅", "Symbols"),
    (Group::Flags, "🏁", "Flags"),
];

/// The most results a search shows.
const FOUND: usize = 96;

/// The newest Unicode release offered. Later emoji are not yet in system fonts,
/// and would show as empty boxes.
const NEWEST: u32 = 17;

fn drawable(emoji: &&emojis::Emoji) -> bool {
    emoji.unicode_version().major() <= NEWEST
}

#[component]
pub fn EmojiPicker(on_pick: Callback<String>) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let kind = RwSignal::new(0usize);
    let shown = Memo::new(move |_| {
        let typed = query.get();
        let needle = typed.trim().to_lowercase();
        if needle.is_empty() {
            return KINDS[kind.get()]
                .0
                .emojis()
                .filter(drawable)
                .map(|e| (e.as_str(), e.name()))
                .collect::<Vec<_>>();
        }
        // An emoji typed or pasted into the search is found as itself
        emojis::get(typed.trim())
            .into_iter()
            .chain(emojis::iter().filter(drawable).filter(|e| {
                e.name().contains(&needle) || e.shortcodes().any(|code| code.contains(&needle))
            }))
            .take(FOUND)
            .map(|e| (e.as_str(), e.name()))
            .collect()
    });

    let kinds = KINDS
        .into_iter()
        .enumerate()
        .map(|(index, (_, sign, name))| {
            view! {
                <button
                    type="button"
                    class="emoji__choice"
                    class:is-chosen=move || kind.get() == index
                    aria-pressed=move || (kind.get() == index).to_string()
                    aria-label=name
                    title=name
                    on:click=move |_| kind.set(index)
                >
                    {sign}
                </button>
            }
        })
        .collect_view();

    view! {
        <div class="emoji">
            <TextField
                label="Search emoji"
                hide_label=true
                value=query
                placeholder="Search emoji"
                icon=Glyph::Search
                autofocus=true
            />
            <div
                class="emoji__kinds"
                class:is-searching=move || !query.with(|q| q.trim().is_empty())
                role="group"
                aria-label="Kinds of emoji"
            >
                {kinds}
            </div>
            <div class="emoji__grid">
                {move || {
                    shown
                        .get()
                        .into_iter()
                        .map(|(sign, name)| view! {
                            <button
                                type="button"
                                class="emoji__choice"
                                aria-label=name
                                title=name
                                on:click=move |_| on_pick.run(sign.to_string())
                            >
                                {sign}
                            </button>
                        })
                        .collect_view()
                }}
            </div>
            <Show when=move || shown.with(Vec::is_empty)>
                <p class="emoji__none">"No emoji goes by that."</p>
            </Show>
        </div>
    }
}
