use leptos::prelude::*;

use super::{Button, Size, Tone};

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
            view! { <Button label=label tone=tone size=Size::Small on_press=choose /> }
        })
        .collect_view()
}
