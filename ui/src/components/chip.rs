use leptos::prelude::*;

use super::{Button, Glyph, Icon, Size, Tone};

/// A small item such as an attached file. Looks are defined in `chip.css`.
#[component]
pub fn Chip(
    #[prop(into)] label: String,
    #[prop(optional)] icon: Option<Glyph>,
    /// Offers a button that takes the item away.
    #[prop(optional)]
    on_remove: Option<Callback<()>>,
) -> impl IntoView {
    let remove_label = format!("Remove {label}");

    view! {
        <span class="chip rimmed" class=("chip--removable", on_remove.is_some())>
            {icon.map(|glyph| view! { <Icon glyph=glyph /> })}
            <span class="chip__label" title=label.clone()>{label.clone()}</span>
            {on_remove.map(|remove| view! {
                <Button
                    label=remove_label
                    tone=Tone::Quiet
                    size=Size::Small
                    icon=Glyph::Close
                    icon_only=true
                    on_press=remove
                />
            })}
        </span>
    }
}
