//! The app's name, drawn as its mark. Pressing it goes home, to the dashboard.
//! Its looks are defined in `logo.css`.

use leptos::prelude::*;

#[component]
pub fn Logo(on_press: Callback<()>) -> impl IntoView {
    view! {
        <button
            type="button"
            class="logo"
            aria-label="Null Agent: go to the dashboard"
            title="Dashboard"
            on:click=move |_| on_press.run(())
        >
            <span class="logo__name" aria-hidden="true">"Null Agent"</span>
            // Where there is no room for the name
            <span class="logo__initial" aria-hidden="true">"N"</span>
        </button>
    }
}
