//! What is remembered, wherever it shows: in a bot's conversation, in its
//! details and on the Memory page. Any of them can correct it or forget it.

use leptos::prelude::*;

use super::store::Store;
use crate::components::{Button, Glyph, Note, Panel, Size, TextField, Tone};

/// One remembered thing, as a line in a list.
#[component]
pub fn FactItem(
    store: Store,
    id: u32,
    /// Whose it is and where it came from, where that is not plain already.
    #[prop(optional)]
    told: Option<Signal<String>>,
) -> impl IntoView {
    let text = Memo::new(move |_| store.fact(id).map(|f| f.text).unwrap_or_default());
    let editing = RwSignal::new(false);
    let edit = Callback::new(move |()| editing.set(true));
    let forget = Callback::new(move |()| store.forget(id));

    view! {
        <li class="fact">
            {move || {
                if editing.get() {
                    view! { <Correction store=store id=id editing=editing /> }.into_any()
                } else {
                    view! {
                        <div class="fact__text">
                            <p>{move || text.get()}</p>
                            {told.map(|told| view! { <span>{move || told.get()}</span> })}
                        </div>
                        <div class="fact__actions">
                            <Button label="Edit" tone=Tone::Quiet size=Size::Small on_press=edit />
                            <Button label="Forget" tone=Tone::Quiet size=Size::Small on_press=forget />
                        </div>
                    }
                    .into_any()
                }
            }}
        </li>
    }
}

/// Puts a remembered thing right.
#[component]
fn Correction(store: Store, id: u32, editing: RwSignal<bool>) -> impl IntoView {
    let draft = RwSignal::new(untrack(|| {
        store.fact(id).map(|f| f.text).unwrap_or_default()
    }));
    let scope = RwSignal::new(untrack(|| store.fact(id).and_then(|f| f.bot)));
    let blank = Signal::derive(move || draft.with(|d| d.trim().is_empty()));
    let cancel = Callback::new(move |()| editing.set(false));
    let save = Callback::new(move |()| {
        store.correct(id, draft.get_untracked().trim().to_string());
        store.set_fact_scope(id, scope.get_untracked());
        editing.set(false);
    });

    let scope_choices = move || {
        let bots = store
            .bots
            .with(|all| all.iter().map(|b| b.id).collect::<Vec<_>>());
        std::iter::once((None, "Global".to_string()))
            .chain(bots.into_iter().map(|bid| (Some(bid), store.bot_name(bid))))
            .map(|(opt, label)| {
                let tone = Signal::derive(move || {
                    if scope.get() == opt {
                        Tone::Secondary
                    } else {
                        Tone::Quiet
                    }
                });
                let choose = Callback::new(move |()| scope.set(opt));
                view! { <Button label=label tone=tone size=Size::Small on_press=choose /> }
            })
            .collect_view()
    };

    view! {
        <div class="fact__edit">
            <TextField label="What to remember" value=draft multiline=true autofocus=true />
            <div class="choice-row" role="group" aria-label="Memory scope">
                {scope_choices}
            </div>
            <div class="fact__actions">
                <Button label="Cancel" tone=Tone::Quiet size=Size::Small on_press=cancel />
                <Button label="Save" tone=Tone::Primary size=Size::Small disabled=blank on_press=save />
            </div>
        </div>
    }
}

/// The line a bot leaves in its conversation when it keeps something. Pressing it
/// opens what was kept.
#[component]
pub fn Remembered(store: Store, fact: u32) -> impl IntoView {
    let kept = Memo::new(move |_| store.fact(fact).map(|f| f.text));
    let present = Memo::new(move |_| kept.with(Option::is_some));
    let open = RwSignal::new(false);
    let show = Callback::new(move |()| open.set(true));
    let close = Callback::new(move |()| open.set(false));
    let line = Signal::derive(move || format!("Remembered · {}", kept.get().unwrap_or_default()));

    move || {
        if !present.get() {
            view! { <Note text="Forgotten" icon=Glyph::Memory /> }.into_any()
        } else if open.get() {
            view! {
                <div class="message-card message-card--noted">
                    <Panel
                        title="Remembered"
                        actions=move || view! {
                            <Button
                                label="Close"
                                tone=Tone::Quiet
                                size=Size::Small
                                icon=Glyph::Close
                                icon_only=true
                                on_press=close
                            />
                        }
                    >
                        <ul class="facts">
                            <FactItem store=store id=fact />
                        </ul>
                    </Panel>
                </div>
            }
            .into_any()
        } else {
            view! { <Note text=line icon=Glyph::Memory on_press=show /> }.into_any()
        }
    }
}
