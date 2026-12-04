use leptos::prelude::*;

use super::State;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Done,
    Now,
    Next,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PlanStep {
    pub title: String,
    pub progress: Progress,
}

/// A live-updating checklist that can be embedded directly in a chat thread
/// without remounting as steps advance.
#[derive(Clone, Copy)]
pub struct LivePlan {
    pub steps: RwSignal<Vec<PlanStep>>,
    pub state: RwSignal<State>,
}

impl LivePlan {
    pub fn new(titles: Vec<String>) -> Self {
        let steps = titles
            .into_iter()
            .enumerate()
            .map(|(index, title)| PlanStep {
                title,
                progress: if index == 0 {
                    Progress::Now
                } else {
                    Progress::Next
                },
            })
            .collect();
        Self {
            steps: RwSignal::new(steps),
            state: RwSignal::new(State::Working),
        }
    }

    /// Marks the active step done and moves to the next, returning false once all
    /// steps are finished.
    pub fn advance(&self) -> bool {
        let mut has_more = false;
        self.steps.update(|all| {
            if let Some(now) = all.iter().position(|s| s.progress == Progress::Now) {
                all[now].progress = Progress::Done;
                if let Some(next) = all.get_mut(now + 1) {
                    next.progress = Progress::Now;
                    has_more = true;
                }
            }
        });
        if !has_more {
            self.state.set(State::Idle);
        }
        has_more
    }

    pub fn stop(&self) {
        if self.state.get_untracked() == State::Working {
            self.state.set(State::Idle);
        }
    }

    /// Title of the currently active step, if one is underway.
    pub fn active_title(&self) -> Option<String> {
        self.steps.with(|all| {
            all.iter()
                .find(|s| s.progress == Progress::Now)
                .map(|s| s.title.clone())
        })
    }
}

/// What a piece of work sets out to do, and how far it has come. Looks are
/// defined in `plan.css`.
#[component]
pub fn Plan(
    #[prop(into)] steps: Signal<Vec<PlanStep>>,
    /// What the work is doing, shown on the step it has reached.
    #[prop(into)]
    state: Signal<State>,
) -> impl IntoView {
    view! {
        <ol class="plan rimmed" aria-label="Plan">
            {move || {
                steps
                    .get()
                    .into_iter()
                    .map(|step| {
                        let now = step.progress == Progress::Now;
                        let done = step.progress == Progress::Done;
                        let word = match step.progress {
                            Progress::Done => "Done: ",
                            Progress::Now => "In progress: ",
                            Progress::Next => "Pending: ",
                        };
                        view! {
                            <li
                                class="plan__step"
                                class=("is-done", done)
                                class=("is-now", now)
                                class=("is-working", move || now && state.get() == State::Working)
                                class=("is-waiting", move || now && state.get() == State::Waiting)
                                class=("is-fault", move || now && state.get() == State::Fault)
                                aria-current=now.then_some("step")
                            >
                                <span class="plan__mark" aria-hidden="true">
                                    {move || match step.progress {
                                        Progress::Done => view! {
                                            <svg class="plan__svg" viewBox="0 0 16 16">
                                                <circle class="plan__ring" cx="8" cy="8" r="6" />
                                                <path class="plan__check" d="M5.4 8.2l1.8 1.8 3.5-3.7" />
                                            </svg>
                                        }
                                        .into_any(),
                                        Progress::Now => match state.get() {
                                            State::Working => view! {
                                                <svg class="plan__svg plan__svg--spin" viewBox="0 0 16 16">
                                                    <circle class="plan__track" cx="8" cy="8" r="6" />
                                                    <circle class="plan__arc" cx="8" cy="8" r="6" />
                                                </svg>
                                            }
                                            .into_any(),
                                            State::Waiting => view! {
                                                <svg class="plan__svg" viewBox="0 0 16 16">
                                                    <circle class="plan__ring" cx="8" cy="8" r="6" />
                                                    <circle class="plan__dot" cx="8" cy="8" r="2" />
                                                </svg>
                                            }
                                            .into_any(),
                                            State::Fault => view! {
                                                <svg class="plan__svg" viewBox="0 0 16 16">
                                                    <circle class="plan__ring" cx="8" cy="8" r="6" />
                                                    <path class="plan__check" d="M8 5.2v3.3M8 10.8h.01" />
                                                </svg>
                                            }
                                            .into_any(),
                                            State::Idle => view! {
                                                <svg class="plan__svg" viewBox="0 0 16 16">
                                                    <circle class="plan__ring" cx="8" cy="8" r="6" />
                                                </svg>
                                            }
                                            .into_any(),
                                        },
                                        Progress::Next => view! {
                                            <svg class="plan__svg" viewBox="0 0 16 16">
                                                <circle class="plan__dashed" cx="8" cy="8" r="6" />
                                            </svg>
                                        }
                                        .into_any(),
                                    }}
                                </span>
                                <span class="visually-hidden">{word}</span>
                                <span class="plan__title">{step.title}</span>
                            </li>
                        }
                    })
                    .collect_view()
            }}
        </ol>
    }
}
