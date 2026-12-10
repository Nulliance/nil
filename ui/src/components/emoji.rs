//! Every emoji, by kind or by name. Looks are defined in `emoji.css`.

use std::sync::LazyLock;

use emojis::Group;
use leptos::{ev, prelude::*, wasm_bindgen::JsCast};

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

/// Pre-filtered per-group emoji slices cached once on first picker open.
static BY_KIND: LazyLock<[Vec<(&'static str, &'static str)>; 9]> = LazyLock::new(|| {
    KINDS.map(|(group, _, _)| {
        group
            .emojis()
            .filter(drawable)
            .map(|e| (e.as_str(), e.name()))
            .collect()
    })
});

#[component]
pub fn EmojiPicker(on_pick: Callback<String>) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let kind = RwSignal::new(0usize);
    let shown = Memo::new(move |_| {
        let typed = query.get();
        let needle = typed.trim().to_lowercase();
        if needle.is_empty() {
            return BY_KIND[kind.get()].clone();
        }
        // An emoji typed or pasted into the search is found as itself (deduplicated)
        let exact = emojis::get(typed.trim());
        let exact_str = exact.map(|e| e.as_str());
        exact
            .into_iter()
            .chain(emojis::iter().filter(drawable).filter(|e| {
                Some(e.as_str()) != exact_str
                    && (e.name().contains(&needle)
                        || e.shortcodes().any(|code| code.contains(&needle)))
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

    // Single delegated click listener instead of 350+ per-button WASM closures
    let on_grid_click = move |event: ev::MouseEvent| {
        let Some(btn) = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .and_then(|el| el.closest("button[data-emoji]").ok().flatten())
        else {
            return;
        };
        if let Some(sign) = btn.get_attribute("data-emoji") {
            on_pick.run(sign);
        }
    };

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
            <div class="emoji__grid" on:click=on_grid_click>
                <For each=move || shown.get() key=|(sign, _)| *sign let:item>
                    <button
                        type="button"
                        class="emoji__choice"
                        data-emoji=item.0
                        aria-label=item.1
                        title=item.1
                    >
                        {item.0}
                    </button>
                </For>
            </div>
            <Show when=move || shown.with(Vec::is_empty)>
                <p class="emoji__none">"No emoji goes by that."</p>
            </Show>
        </div>
    }
}
