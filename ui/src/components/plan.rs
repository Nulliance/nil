use leptos::prelude::*;

use super::{Glyph, Icon, Lamp, State};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Done,
    Now,
    Next,
}

#[derive(Clone)]
pub struct PlanStep {
    pub title: String,
    pub progress: Progress,
}

/// What a piece of work sets out to do, and how far it has come. Looks are defined in
/// `plan.css`.
#[component]
pub fn Plan(
    #[prop(into)] steps: Signal<Vec<PlanStep>>,
    /// What the work is doing, shown on the step it has reached.
    #[prop(into)]
    state: Signal<State>,
) -> impl IntoView {
    view! {
        <ol class="plan" aria-label="Plan">
            {move || {
                steps
                    .get()
                    .into_iter()
                    .map(|step| {
                        let now = step.progress == Progress::Now;
                        let done = step.progress == Progress::Done;
                        let word = match step.progress {
                            Progress::Done => "Done: ",
                            Progress::Now => "Now: ",
                            Progress::Next => "Next: ",
                        };
                        view! {
                            <li
                                class="plan__step rimmed"
                                class=("is-done", done)
                                class=("is-now", now)
                                class=("is-working", move || now && state.get() == State::Working)
                                class=("is-fault", move || now && state.get() == State::Fault)
                                aria-current=now.then_some("step")
                            >
                                {done.then(|| view! { <Icon glyph=Glyph::Check /> })}
                                {now.then(|| view! { <Lamp state=state /> })}
                                <span class="visually-hidden">{word}</span>
                                {step.title}
                            </li>
                        }
                    })
                    .collect_view()
            }}
        </ol>
    }
}
