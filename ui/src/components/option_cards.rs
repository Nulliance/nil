use leptos::prelude::*;

use super::{light::follow_pointer, Glyph, Icon};

/// A set of larger choices, each with a sign, a name and a line on what it
/// means, where one at most is chosen. Looks are defined in `option_cards.css`.
pub fn option_cards<T>(
    label: &'static str,
    options: &'static [(&'static str, Glyph, &'static str, T)],
    chosen: Signal<Option<T>>,
    on_choose: Callback<T>,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    let cards = options
        .iter()
        .map(|&(name, glyph, line, option)| {
            let is_chosen = move || chosen.get() == Some(option);
            view! {
                <button
                    type="button"
                    role="radio"
                    class="option-card"
                    class:is-chosen=is_chosen
                    aria-checked=move || is_chosen().to_string()
                    on:pointermove=follow_pointer
                    on:click=move |_| on_choose.run(option)
                >
                    <span class="option-card__head">
                        <Icon glyph=glyph />
                        <span class="option-card__name">{name}</span>
                    </span>
                    <span class="option-card__line">{line}</span>
                </button>
            }
        })
        .collect_view();
    view! {
        <div class="option-cards" role="radiogroup" aria-label=label>
            {cards}
        </div>
    }
}
