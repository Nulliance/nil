use leptos::{ev, prelude::*};

use super::{light::follow_pointer, Glyph, Icon, Lamp, Mark, State};

/// One place to go, in a list of them. Looks are defined in `row.css`.
#[component]
pub fn Row(
    #[prop(into)] title: Signal<String>,
    /// Finder rows can emphasize the matching part, keeping the plain title for the tooltip.
    #[prop(optional)]
    result: Option<Callback<String, AnyView>>,
    /// A second, quieter line.
    #[prop(into, optional)]
    meta: Signal<String>,
    #[prop(optional)] icon: Option<Glyph>,
    /// Leads with a bot's mark, or a group's.
    #[prop(optional_no_strip)]
    mark: Option<Mark>,
    /// A place in the app's sidebar. Where the sidebar is narrow only its icon
    /// shows, and the name moves to a tooltip.
    #[prop(optional)]
    place: bool,
    #[prop(optional)] shortcut: Option<&'static str>,
    /// One of the things kept under a place in the sidebar. What it is doing is
    /// told in the column of icons: on its mark, or by a lamp of its own there.
    #[prop(optional)]
    nested: bool,
    /// How many things wait for the person there. Hidden at zero.
    #[prop(into, optional)]
    count: Signal<usize>,
    /// Shows a lamp whenever this is not idle.
    #[prop(into, optional)]
    state: Signal<State>,
    #[prop(into)] selected: Signal<bool>,
    on_press: Callback<()>,
    /// Optional right-click handler receiving pointer `(client_x, client_y)`.
    #[prop(optional)]
    on_contextmenu: Option<Callback<(i32, i32)>>,
) -> impl IntoView {
    // With no mark of its own, its lamp takes that place, lit or not
    let lamp_leads = nested && mark.is_none();

    view! {
        <button
            type="button"
            class="row rimmed spotted"
            class=("row--place", place || nested)
            class=("row--nested", nested)
            title=move || (place || nested || result.is_some()).then(|| title.get())
            class:is-selected=move || selected.get()
            aria-current=move || selected.get().then_some(if result.is_some() { "true" } else { "page" })
            on:pointermove=follow_pointer
            on:click=move |_| on_press.run(())
            on:contextmenu=move |event: ev::MouseEvent| {
                if let Some(cb) = on_contextmenu {
                    event.prevent_default();
                    cb.run((event.client_x(), event.client_y()));
                }
            }
        >
            {icon.map(|glyph| view! { <Icon glyph=glyph /> })}
            {mark.map(|mark| mark.draw(false, state))}
            {lamp_leads.then(|| view! { <span class="row__gutter"><Lamp state=state /></span> })}
            <span class="row__text">
                <span class="row__title">
                    {match result {
                        Some(render) => view! { {move || render.run(title.get())} }.into_any(),
                        None => view! { {move || title.get()} }.into_any(),
                    }}
                </span>
                {move || {
                    meta.with(|m| !m.is_empty())
                        .then(|| view! { <span class="row__meta">{move || meta.get()}</span> })
                }}
            </span>
            {shortcut.map(|keys| view! { <kbd class="row__shortcut" aria-hidden="true">{keys}</kbd> })}
            {move || {
                (!lamp_leads && state.get() != State::Idle).then(|| view! { <Lamp state=state /> })
            }}
            {move || {
                (count.get() > 0).then(|| view! {
                    <span class="row__count">
                        {move || count.get()}
                        <span class="visually-hidden">" waiting for you"</span>
                    </span>
                })
            }}
        </button>
    }
}
