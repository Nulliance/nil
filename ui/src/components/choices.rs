use leptos::prelude::*;

use super::{Brand, Button, Glyph, Size, Tone};

/// A row of small buttons where the chosen one shows raised and the rest quiet.
/// The caller supplies the container.
pub fn choices<T>(options: &[(&'static str, T)], chosen: RwSignal<T>) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    options
        .iter()
        .map(|&(label, option)| {
            let tone = Signal::derive(move || {
                if chosen.get() == option {
                    Tone::Secondary
                } else {
                    Tone::Quiet
                }
            });
            let choose = Callback::new(move |()| chosen.set(option));
            view! { <Button label=label tone=tone size=Size::Small pressed=Signal::derive(move || chosen.get() == option) on_press=choose /> }
        })
        .collect_view()
}

/// Same as `choices`, with a leading icon on each option.
pub fn icon_choices<T>(options: &[(&'static str, Glyph, T)], chosen: RwSignal<T>) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    options
        .iter()
        .map(|&(label, glyph, option)| {
            let tone = Signal::derive(move || {
                if chosen.get() == option {
                    Tone::Secondary
                } else {
                    Tone::Quiet
                }
            });
            let choose = Callback::new(move |()| chosen.set(option));
            view! { <Button label=label icon=glyph tone=tone size=Size::Small pressed=Signal::derive(move || chosen.get() == option) on_press=choose /> }
        })
        .collect_view()
}

/// Same as `choices`, with a maker's logo leading each option.
pub fn brand_choices<T>(options: &[(&'static str, Brand, T)], chosen: RwSignal<T>) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    options
        .iter()
        .map(|&(label, brand, option)| {
            let tone = Signal::derive(move || {
                if chosen.get() == option {
                    Tone::Secondary
                } else {
                    Tone::Quiet
                }
            });
            let choose = Callback::new(move |()| chosen.set(option));
            view! { <Button label=label brand=brand tone=tone size=Size::Small pressed=Signal::derive(move || chosen.get() == option) on_press=choose /> }
        })
        .collect_view()
}

/// Same as `choices`, with a dot of color leading each option. The dot is the
/// token `--swatch-` followed by the option's name.
pub fn swatch_choices<T>(options: &[(&'static str, T)], chosen: RwSignal<T>) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    options
        .iter()
        .map(|&(label, option)| {
            let tone = Signal::derive(move || {
                if chosen.get() == option {
                    Tone::Secondary
                } else {
                    Tone::Quiet
                }
            });
            let choose = Callback::new(move |()| chosen.set(option));
            let swatch = format!("var(--swatch-{})", label.to_lowercase());
            view! { <Button label=label swatch=swatch tone=tone size=Size::Small pressed=Signal::derive(move || chosen.get() == option) on_press=choose /> }
        })
        .collect_view()
}
