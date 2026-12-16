use leptos::prelude::*;

use super::{light::follow_pointer, Brand, BrandMark, Glyph, Icon};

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
    label: Signal<String>,
    #[prop(into, optional)] tone: Signal<Tone>,
    #[prop(optional)] size: Size,
    #[prop(optional)] icon: Option<Glyph>,
    /// A maker's logo, leading the label in place of an icon.
    #[prop(optional)]
    brand: Option<Brand>,
    /// A dot of color leading the label, as a CSS background.
    #[prop(optional)]
    swatch: Option<String>,
    #[prop(optional)] icon_only: bool,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(optional)] pressed: Option<Signal<bool>>,
    #[prop(optional)] on_press: Option<Callback<()>>,
) -> impl IntoView {
    let mut shape = String::new();
    if matches!(size, Size::Small) {
        shape.push_str(" button--small");
    }
    if icon_only {
        shape.push_str(" button--icon-only");
    } else if icon.is_some() || brand.is_some() || swatch.is_some() {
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

    view! {
        <button
            type="button"
            class=class
            aria-label=move || icon_only.then(|| label.get())
            aria-pressed=move || pressed.map(|state| state.get().to_string())
            title=move || icon_only.then(|| label.get())
            disabled=move || disabled.get()
            on:pointermove=follow_pointer
            on:click=move |_| {
                if let Some(press) = on_press {
                    press.run(());
                }
            }
        >
            {icon.map(|glyph| view! { <Icon glyph=glyph /> })}
            {brand.map(|brand| view! { <BrandMark brand=Some(brand) /> })}
            {swatch.map(|fill| view! {
                <span class="button__swatch" style:background=fill aria-hidden="true"></span>
            })}
            {(!icon_only).then(|| move || label.get())}
        </button>
    }
}
