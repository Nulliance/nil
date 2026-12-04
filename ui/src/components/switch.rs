use leptos::prelude::*;

use super::light::follow_pointer;

/// Turns something on or off, at once. Looks are defined in `switch.css`.
#[component]
pub fn Switch(
    /// What is switched. Read out, not shown.
    #[prop(into)]
    label: String,
    on: RwSignal<bool>,
    #[prop(optional)] disabled: bool,
) -> impl IntoView {
    view! {
        <button
            type="button"
            role="switch"
            class="switch rimmed spotted"
            aria-label=label.clone()
            title=label
            aria-checked=move || on.get().to_string()
            disabled=disabled
            on:pointermove=follow_pointer
            on:click=move |_| on.update(|on| *on = !*on)
        >
            <span class="switch__thumb" aria-hidden="true"></span>
        </button>
    }
}
