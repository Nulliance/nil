use leptos::prelude::*;

/// A key cap, used wherever a keyboard shortcut is named.
#[component]
pub fn Kbd(children: Children) -> impl IntoView {
    view! { <kbd class="kbd rimmed">{children()}</kbd> }
}
