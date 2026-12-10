use leptos::{ev, prelude::*};

use super::light::follow_pointer;

/// A hull plate that holds other things. Looks are defined in `panel.css`.
///
/// A selectable panel is itself the control, so give it no `actions` or
/// `footer` with buttons of their own. A panel that opens something may have
/// both: use `on_open`, which needs a `title`.
#[component]
pub fn Panel(
    #[prop(into, optional)] title: Signal<String>,
    #[prop(into, optional)] subtitle: Signal<String>,
    /// Controls in the top right corner.
    #[prop(into, optional)]
    actions: Option<ViewFn>,
    /// Controls below the seam.
    #[prop(into, optional)]
    footer: Option<ViewFn>,
    /// The agent is working on what this panel shows.
    #[prop(into, optional)]
    working: Signal<bool>,
    /// Something in this panel needs fixing. Say what in the content.
    #[prop(into, optional)]
    fault: Signal<bool>,
    #[prop(into, optional)] selected: Signal<bool>,
    /// The agent needs an answer from the person here.
    #[prop(into, optional)]
    waiting: Signal<bool>,
    /// Makes the whole panel a control.
    #[prop(optional)]
    on_select: Option<Callback<()>>,
    /// Pressing the title, or anywhere that is not another control, opens it.
    #[prop(optional)]
    on_open: Option<Callback<()>>,
    /// Optional right-click handler receiving pointer `(client_x, client_y)`.
    #[prop(optional)]
    on_contextmenu: Option<Callback<(i32, i32)>>,
    children: Children,
) -> impl IntoView {
    let selectable = on_select.is_some();
    let select = move || {
        if let Some(select) = on_select {
            select.run(());
        }
    };
    let on_keydown = move |event: ev::KeyboardEvent| {
        if selectable && matches!(event.key().as_str(), "Enter" | " ") {
            event.prevent_default();
            select();
        }
    };

    let has_head = !title.with_untracked(String::is_empty) || actions.is_some();

    view! {
        <section
            class="panel"
            class:is-selectable=selectable
            class:is-openable=on_open.is_some()
            class:is-selected=move || selected.get()
            class:is-working=move || working.get()
            class:is-waiting=move || waiting.get()
            class:is-fault=move || fault.get()
            role=selectable.then_some("button")
            tabindex=selectable.then_some("0")
            aria-pressed=move || selectable.then(|| selected.get().to_string())
            aria-busy=move || working.get().then_some("true")
            on:pointermove=follow_pointer
            on:click=move |_| select()
            on:keydown=on_keydown
            on:contextmenu=move |event: ev::MouseEvent| {
                if let Some(cb) = on_contextmenu {
                    event.prevent_default();
                    cb.run((event.client_x(), event.client_y()));
                }
            }
        >
            <span class="panel__strip edge-light" aria-hidden="true"></span>
            {has_head.then(|| view! {
                <header class="panel__head">
                    <div class="panel__titles">
                        <h2 class="panel__title">
                            {match on_open {
                                Some(open) => view! {
                                    <button type="button" class="panel__open" on:click=move |_| open.run(())>
                                        {move || title.get()}
                                    </button>
                                }
                                .into_any(),
                                None => (move || title.get()).into_any(),
                            }}
                        </h2>
                        <Show when=move || !subtitle.with(String::is_empty)>
                            <p class="panel__subtitle">{move || subtitle.get()}</p>
                        </Show>
                    </div>
                    {actions.map(|actions| view! {
                        <div class="panel__actions">{move || actions.run()}</div>
                    })}
                </header>
            })}
            <div class="panel__body">{children()}</div>
            {footer.map(|footer| view! {
                <footer class="panel__foot">{move || footer.run()}</footer>
            })}
        </section>
    }
}
