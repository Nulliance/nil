use leptos::prelude::*;

use super::{light::follow_pointer, Glyph, Icon};

/// What a button means. Looks are defined once per tone in `button.css`.
#[derive(Clone, Copy, Default)]
pub enum Tone {
    /// The main action. At most one per surface.
    Primary,
    /// Ordinary actions.
    #[default]
    Secondary,
    /// Actions that should stay out of the way until reached for.
    Quiet,
    /// Interrupts the agent while it is working.
    Working,
}

#[derive(Clone, Copy, Default)]
pub enum Size {
    Small,
    #[default]
    Medium,
}

#[component]
pub fn Button(
    /// The visible text, or the accessible name when `icon_only`.
    #[prop(into)]
    label: String,
    #[prop(into, optional)] tone: Signal<Tone>,
    #[prop(optional)] size: Size,
    #[prop(optional)] icon: Option<Glyph>,
    #[prop(optional)] icon_only: bool,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(optional)] on_press: Option<Callback<()>>,
) -> impl IntoView {
    let mut shape = String::new();
    if matches!(size, Size::Small) {
        shape.push_str(" button--small");
    }
    if icon_only {
        shape.push_str(" button--icon-only");
    } else if icon.is_some() {
        shape.push_str(" button--with-icon");
    }
    let class = move || {
        let tone = match tone.get() {
            Tone::Primary => "button--primary",
            Tone::Secondary => "button--secondary",
            Tone::Quiet => "button--quiet",
            Tone::Working => "button--working",
        };
        format!("button {tone}{shape}")
    };

    let name = icon_only.then(|| label.clone());

    view! {
        <button
            type="button"
            class=class
            aria-label=name.clone()
            title=name
            disabled=move || disabled.get()
            on:pointermove=follow_pointer
            on:click=move |_| {
                if let Some(press) = on_press {
                    press.run(());
                }
            }
        >
            {icon.map(|glyph| view! { <Icon glyph=glyph /> })}
            {(!icon_only).then_some(label)}
        </button>
    }
}
