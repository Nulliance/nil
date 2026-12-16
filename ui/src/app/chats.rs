//! Chats: ordinary sessions of work with the agent, as many as you like.

use leptos::{prelude::*, wasm_bindgen::JsCast};

use super::{
    cards::{PageHead, ProviderNotice, SessionGroup},
    store::Store,
    Frame, View,
};
use crate::components::{Button, Composer, Glyph, Size, State, Submission, TextField, Tone};

#[component]
pub fn Chats(store: Store, frame: Frame) -> impl IntoView {
    let query = RwSignal::new(String::new());
    // None = All, Some("") = Pinned, Some(cat) = matching category
    let category_filter = RwSignal::new(None::<String>);
    let picking_ws = RwSignal::new(false);
    let categories = Memo::new(move |_| store.chat_categories());
    let any_pinned = Memo::new(move |_| {
        store
            .sessions
            .with(|all| all.iter().any(|s| s.is_chat() && s.pinned))
    });

    // Single-pass filter partitioning all 3 state buckets once per query/session update
    let buckets = Memo::new(move |_| {
        let needle = query.get().trim().to_lowercase();
        let active_cat = category_filter.get();
        let mut needs_rows: Vec<(bool, u32, State)> = Vec::new();
        let mut working_rows: Vec<(bool, u32, State)> = Vec::new();
        let mut earlier_rows: Vec<(bool, u32, State)> = Vec::new();
        store.sessions.with(|all| {
            for s in all.iter().filter(|s| s.is_chat()) {
                let cat_ok = match active_cat.as_deref() {
                    None => true,
                    Some("") => s.pinned,
                    Some(cat) => s
                        .category
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(cat)),
                };
                if !cat_ok {
                    continue;
                }
                if !needle.is_empty()
                    && !s.title.to_lowercase().contains(&needle)
                    && !s.workspace.to_lowercase().contains(&needle)
                    && !s
                        .category
                        .as_deref()
                        .is_some_and(|c| c.to_lowercase().contains(&needle))
                {
                    continue;
                }
                let st = s.state();
                match st {
                    State::Waiting | State::Fault => needs_rows.push((s.pinned, s.id, st)),
                    State::Working => working_rows.push((s.pinned, s.id, st)),
                    State::Idle => earlier_rows.push((s.pinned, s.id, st)),
                }
            }
        });
        let finalize = |mut rows: Vec<(bool, u32, State)>| -> Vec<(u32, State)> {
            rows.sort_by_key(|(pinned, _, _)| !*pinned);
            rows.into_iter().map(|(_, id, st)| (id, st)).collect()
        };
        (
            finalize(needs_rows),
            finalize(working_rows),
            finalize(earlier_rows),
        )
    });

    let needs = Memo::new(move |_| buckets.with(|b| b.0.clone()));
    let working = Memo::new(move |_| buckets.with(|b| b.1.clone()));
    let earlier = Memo::new(move |_| buckets.with(|b| b.2.clone()));

    let count = Signal::derive(move || {
        let chats = store
            .sessions
            .with(|all| all.iter().filter(|s| s.is_chat()).count());
        match chats {
            0 => "Send a message to start your first chat.".into(),
            1 => "1 chat on this machine".into(),
            _ => format!("{chats} chats on this machine"),
        }
    });

    view! {
        <div class="page chats">
            <PageHead title=Signal::stored("Chats".to_string()) subtitle=count>
                <WorkspaceToggle open=picking_ws />
            </PageHead>
            <div class="column">
                <NewChat store=store frame=frame page=View::Chats open=picking_ws />
                <Show when=move || store.sessions.with(|all| all.iter().any(|s| s.is_chat()))>
                    <TextField
                        label="Search chats"
                        hide_label=true
                        value=query
                        placeholder="Filter chats by title, category, or workspace"
                        icon=Glyph::Search
                        clearable=true
                    />
                </Show>
                <Show when=move || any_pinned.get() || !categories.with(Vec::is_empty)>
                    <div class="choice-row" role="group" aria-label="Filter by category">
                        <Button
                            label="All"
                            size=Size::Small
                            pressed=Signal::derive(move || category_filter.with(Option::is_none))
                            tone=Signal::derive(move || {
                                if category_filter.get().is_none() {
                                    Tone::Primary
                                } else {
                                    Tone::Quiet
                                }
                            })
                            on_press=Callback::new(move |()| category_filter.set(None))
                        />
                        <Show when=move || any_pinned.get()>
                            <Button
                                label="Pinned"
                                pressed=Signal::derive(move || category_filter.with(|c| c.as_deref() == Some("")))
                                icon=Glyph::Star
                                size=Size::Small
                                tone=Signal::derive(move || {
                                    if category_filter.get().as_deref() == Some("") {
                                        Tone::Primary
                                    } else {
                                        Tone::Quiet
                                    }
                                })
                                on_press=Callback::new(move |()| {
                                    category_filter.set(Some(String::new()))
                                })
                            />
                        </Show>
                        <For each=move || categories.get() key=|c| c.clone() let:cat>
                            {
                                let selected = Signal::derive({
                                    let name = cat.clone();
                                    move || category_filter.with(|filter| {
                                        filter.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&name))
                                    })
                                });
                                let for_press = cat.clone();
                                view! {
                                    <Button
                                        label=cat
                                        icon=Glyph::Folder
                                        size=Size::Small
                                        pressed=selected
                                        tone=Signal::derive(move || {
                                            if selected.get() {
                                                Tone::Primary
                                            } else {
                                                Tone::Quiet
                                            }
                                        })
                                        on_press=Callback::new(move |()| {
                                            category_filter.set(Some(for_press.clone()))
                                        })
                                    />
                                }
                            }
                        </For>
                    </div>
                </Show>
                <SessionGroup store=store frame=frame name="Needs you" sessions=needs />
                <SessionGroup store=store frame=frame name="Working" sessions=working />
                <SessionGroup store=store frame=frame name="Earlier" sessions=earlier />
                <Show when=move || {
                    (!query.with(|q| q.trim().is_empty()) || category_filter.get().is_some())
                        && needs.with(Vec::is_empty)
                        && working.with(Vec::is_empty)
                        && earlier.with(Vec::is_empty)
                }>
                    <div class="choice-row">
                        <p class="group__more" role="status">"No chats match that filter."</p>
                        <Button
                            label="Clear filters"
                            tone=Tone::Quiet
                            size=Size::Small
                            on_press=Callback::new(move |()| {
                                query.set(String::new());
                                category_filter.set(None);
                            })
                        />
                    </div>
                </Show>
            </div>
        </div>
    }
}

/// A keyboard shortcut should land in the actual input, even after a previous
/// visit left the list scrolled or a hidden dashboard composer mounted.
pub(super) fn focus_new_chat() {
    if let Ok(Some(el)) = document().query_selector(".chats .composer__input") {
        if let Some(input) = el.dyn_ref::<web_sys::HtmlElement>() {
            let _ = input.focus();
        }
    }
}

#[component]
pub(super) fn WorkspaceToggle(open: RwSignal<bool>) -> impl IntoView {
    view! {
        <Button
            label=Signal::derive(move || if open.get() { "Done" } else { "Workspace" }.to_string())
            tone=Signal::derive(move || if open.get() { Tone::Secondary } else { Tone::Quiet })
            size=Size::Small
            icon=Glyph::Folder
            pressed=open.into()
            on_press=Callback::new(move |()| open.update(|value| *value = !*value))
        />
    }
}

/// Both entry points describe one unsent conversation. Only disclosure and
/// focus are local to this page; the message, files, model and folder travel together.
#[component]
pub(super) fn NewChat(
    store: Store,
    frame: Frame,
    page: View,
    open: RwSignal<bool>,
) -> impl IntoView {
    let draft = frame.drafts.new_chat;
    let workspace = frame.drafts.workspace;
    let active_workspace = Signal::derive(move || {
        let custom = workspace.get();
        if custom.trim().is_empty() {
            store.default_workspace()
        } else {
            custom.trim().to_string()
        }
    });
    let start = Callback::new(move |submission: Submission| {
        let ws = workspace.get_untracked().trim().to_string();
        let chat = store.start_in(submission, (!ws.is_empty()).then_some(ws));
        open.set(false);
        frame.open_chat(store, chat);
    });
    let browse = Callback::new(move |()| {
        store.pick_folder_into(Callback::new(move |path| workspace.set(path)));
    });
    let close = Callback::new(move |()| open.set(false));
    view! {
        <div class="composer-stack new-chat">
            <Show when=move || open.get()>
                <div class="inline-add">
                    <TextField
                        label="Workspace for new chat"
                        hide_label=true
                        value=workspace
                        placeholder=store.default_workspace()
                        icon=Glyph::Folder
                        mono=true
                        clearable=true
                        autofocus=true
                        on_submit=close
                        size=Size::Small
                    />
                    <Show when=move || store.backend_connected.get()>
                        <Button label="Browse…" size=Size::Small on_press=browse />
                    </Show>
                </div>
            </Show>
            <Composer
                working=false
                draft=draft.text
                active=Signal::derive(move || frame.view.get() == page)
                attachments=draft.attachments
                model=store.model_choice(None)
                detail=active_workspace
                send_on_enter=store.send_on_enter()
                on_send=start
                on_stop=Callback::new(|()| {})
            />
            <ProviderNotice
                store=store
                frame=frame
                model=Signal::derive(move || store.chat_access.model.get())
            />
        </div>
    }
}
