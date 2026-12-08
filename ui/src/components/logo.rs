//! The app's name, drawn as its mark. Pressing it goes home, to the dashboard.
//! Its looks are defined in `logo.css`.

use leptos::{ev, prelude::*};
use leptos::wasm_bindgen::JsCast;

#[component]
pub fn Logo(on_press: Callback<()>) -> impl IntoView {
    // A light passes over the letters once each time they are reached for. It
    // runs to its end even if the pointer leaves, and starts again only after.
    let shining = RwSignal::new(false);
    let shine = move || {
        if !shining.get_untracked() {
            shining.set(true);
        }
    };
    let on_focus = move |event: ev::FocusEvent| {
        let by_keyboard = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|el| el.matches(":focus-visible").unwrap_or(false));
        if by_keyboard {
            shine();
        }
    };

    view! {
        <button
            type="button"
            class="logo"
            class:logo--shine=move || shining.get()
            aria-label="Nil Agent: go to the dashboard"
            title="Dashboard"
            on:click=move |_| on_press.run(())
            on:pointerenter=move |_| shine()
            on:focus=on_focus
            // Over, or cut off by the narrow window swapping name for initial
            on:animationend=move |_| shining.set(false)
            on:animationcancel=move |_| shining.set(false)
        >
            <span class="logo__name" aria-hidden="true">"Nil Agent"</span>
            // Where there is no room for the name
            <span class="logo__initial" aria-hidden="true">"N"</span>
        </button>
    }
}
