use leptos::prelude::*;

use super::light::follow_pointer;

/// What the thing being reported on is doing.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum State {
    /// Nothing is happening.
    #[default]
    Idle,
    /// The agent is working.
    Working,
    /// The agent needs something from the person.
    Waiting,
    /// Something needs fixing.
    Fault,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Idle => "Ready",
            State::Working => "Working",
            State::Waiting => "Waiting for you",
            State::Fault => "Needs fixing",
        }
    }
}

/// A short light strip set into a slot. Looks are defined in `status.css`.
///
/// Color is not enough on its own, so the lamp is hidden from assistive
/// technology and carries its meaning as text.
#[component]
pub fn Lamp(#[prop(into)] state: Signal<State>) -> impl IntoView {
    view! {
        <span
            class="lamp"
            class:is-working=move || state.get() == State::Working
            class:is-waiting=move || state.get() == State::Waiting
            class:is-fault=move || state.get() == State::Fault
            title=move || state.get().name()
        >
            <span class="lamp__light" aria-hidden="true"></span>
            <span class="visually-hidden">{move || state.get().name()}</span>
        </span>
    }
}

/// A readout: a lamp, a few words, and optionally a reading.
#[component]
pub fn Status(
    #[prop(into)] label: Signal<String>,
    #[prop(into, optional)] state: Signal<State>,
    /// A short reading beside the label, such as a count or an address.
    #[prop(into, optional)]
    detail: Signal<String>,
    /// Sets the readout into its own bay, where there is no surface around it.
    #[prop(optional)]
    framed: bool,
) -> impl IntoView {
    view! {
        <span
            class="status"
            class=("status--framed", framed)
            class=("rimmed", framed)
            class=("spotted", framed)
            class:is-working=move || state.get() == State::Working
            class:is-waiting=move || state.get() == State::Waiting
            class:is-fault=move || state.get() == State::Fault
            on:pointermove=follow_pointer
        >
            <Lamp state=state />
            <span class="status__label" role="status">{move || label.get()}</span>
            {move || {
                detail
                    .with(|d| !d.is_empty())
                    .then(|| view! { <span class="status__detail">{move || detail.get()}</span> })
            }}
        </span>
    }
}
