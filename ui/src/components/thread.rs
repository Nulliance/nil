//! The parts of a conversation. Looks are defined in `thread.css`.

use leptos::prelude::*;

use super::{light::follow_pointer, Chip, Glyph, Icon, Lamp, State};

/// What the person said.
#[component]
pub fn Said(#[prop(into)] text: String, #[prop(optional)] files: Vec<String>) -> impl IntoView {
    view! {
        <div class="said">
            {(!files.is_empty()).then(|| view! {
                <div class="said__files">
                    {files
                        .into_iter()
                        .map(|name| view! { <Chip label=name icon=Glyph::File /> })
                        .collect_view()}
                </div>
            })}
            {(!text.is_empty()).then(|| view! { <p class="said__text rimmed">{text}</p> })}
        </div>
    }
}

/// What the agent said. No surface: it is the ground the work happens on.
#[component]
pub fn Reply(
    #[prop(into)] text: String,
    /// Who is speaking, where it is not the agent itself.
    #[prop(into, optional)]
    by: String,
) -> impl IntoView {
    let by = if by.is_empty() {
        "Null Agent".into()
    } else {
        by
    };

    view! {
        <div class="reply">
            <span class="reply__name">{by}</span>
            <p>{text}</p>
        </div>
    }
}

/// One thing the agent did, or is doing.
#[derive(Clone)]
pub struct Step {
    pub title: String,
    pub detail: String,
    pub state: State,
    /// What it printed, shown on request.
    pub output: String,
}

#[component]
fn StepLine(step: Step) -> impl IntoView {
    let open = RwSignal::new(false);
    let Step {
        title,
        detail,
        state,
        output,
    } = step;
    let has_output = !output.is_empty();

    view! {
        <li class="step" class:is-open=move || open.get()>
            <button
                type="button"
                class="step__line"
                disabled=!has_output
                aria-expanded=move || has_output.then(|| open.get().to_string())
                on:click=move |_| open.update(|open| *open = !*open)
            >
                <Lamp state=state />
                <span class="step__title">{title}</span>
                <span class="step__detail">{detail}</span>
                <span class="step__more">
                    {has_output.then(|| view! { <Icon glyph=Glyph::Chevron /> })}
                </span>
            </button>
            {has_output.then(|| view! {
                <Show when=move || open.get()>
                    <pre class="step__output">{output.clone()}</pre>
                </Show>
            })}
        </li>
    }
}

/// The agent's activity, in order.
#[component]
pub fn Steps(steps: Vec<Step>) -> impl IntoView {
    view! {
        <ol class="steps rimmed spotted" aria-label="Activity" on:pointermove=follow_pointer>
            {steps.into_iter().map(|step| view! { <StepLine step=step /> }).collect_view()}
        </ol>
    }
}

/// Lines taken out of a file and lines put in.
#[component]
pub fn Change(
    #[prop(into)] file: String,
    removed: Vec<String>,
    added: Vec<String>,
) -> impl IntoView {
    let lines = |lines: Vec<String>, class: &'static str, sign: &'static str| {
        lines
            .into_iter()
            .map(|line| {
                view! {
                    <div class=class>
                        <span class="change__sign">{sign}</span>
                        <code>{line}</code>
                    </div>
                }
            })
            .collect_view()
    };

    view! {
        <figure class="change rimmed spotted" on:pointermove=follow_pointer>
            <figcaption class="change__file">
                <Icon glyph=Glyph::File />
                {file}
            </figcaption>
            <div class="change__lines">
                {lines(removed, "change__line change__line--removed", "−")}
                {lines(added, "change__line change__line--added", "+")}
            </div>
        </figure>
    }
}
