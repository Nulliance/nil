use leptos::{ev, prelude::*, wasm_bindgen::JsCast};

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
        .enumerate()
        .map(|(index, &(name, glyph, line, option))| {
            let is_chosen = move || chosen.get() == Some(option);
            let navigate = move |event: ev::KeyboardEvent| {
                if event.is_composing() || event.ctrl_key() || event.alt_key() || event.meta_key() {
                    return;
                }
                let count = options.len();
                let next = match event.key().as_str() {
                    "ArrowRight" | "ArrowDown" => (index + 1) % count,
                    "ArrowLeft" | "ArrowUp" => (index + count - 1) % count,
                    "Home" => 0,
                    "End" => count - 1,
                    _ => return,
                };
                event.prevent_default();
                let button = event
                    .current_target()
                    .and_then(|target| target.dyn_into::<web_sys::HtmlElement>().ok())
                    .and_then(|el| el.parent_element())
                    .and_then(|group| group.query_selector_all("[role=radio]").ok())
                    .and_then(|items| items.get(next as u32))
                    .and_then(|item| item.dyn_into::<web_sys::HtmlElement>().ok());
                if let Some(button) = button {
                    let _ = button.focus();
                    on_choose.run(options[next].3);
                }
            };
            view! {
                <button
                    type="button"
                    role="radio"
                    tabindex=move || if is_chosen() || (index == 0 && chosen.get().is_none()) { 0 } else { -1 }
                    on:keydown=navigate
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
