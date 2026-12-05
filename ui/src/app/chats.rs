//! Chats: ordinary sessions of work with the agent, as many as you like.

use leptos::prelude::*;

use super::{
    cards::{PageHead, ProviderNotice, SessionGroup},
    store::Store,
    Frame,
};
use crate::components::{
    Button, Composer, Glyph, Size, State, Submission, TextField, Tone,
};

#[component]
pub fn Chats(store: Store, frame: Frame) -> impl IntoView {
    let query = RwSignal::new(String::new());
    // None = All, Some("") = Pinned, Some(cat) = matching category
    let category_filter = RwSignal::new(None::<String>);
    let custom_workspace = RwSignal::new(String::new());
    let picking_ws = RwSignal::new(false);
    let active_workspace = Signal::derive(move || {
        let custom = custom_workspace.get();
        if custom.trim().is_empty() {
            store.default_workspace()
        } else {
            custom
        }
    });

    let categories = Memo::new(move |_| store.chat_categories());
    let any_pinned = Memo::new(move |_| {
        store
            .sessions
            .with(|all| all.iter().any(|s| s.is_chat() && s.pinned))
    });

    let start = Callback::new(move |submission: Submission| {
        let ws = custom_workspace.get_untracked();
        let chat = store.start_in(submission, (!ws.trim().is_empty()).then_some(ws));
        frame.open_chat(store, chat);
    });

    let filtered = move |predicate: fn(State) -> bool| {
        Memo::new(move |_| {
            let needle = query.get().trim().to_lowercase();
            let active_cat = category_filter.get();
            store.sessions.with(|all| {
                let mut rows: Vec<(bool, u32, State)> = all
                    .iter()
                    .filter(|s| s.is_chat() && predicate(s.state()))
                    .filter(|s| match active_cat.as_deref() {
                        None => true,
                        Some("") => s.pinned,
                        Some(cat) => s
                            .category
                            .as_deref()
                            .is_some_and(|c| c.eq_ignore_ascii_case(cat)),
                    })
                    .filter(|s| {
                        needle.is_empty()
                            || s.title.to_lowercase().contains(&needle)
                            || s.workspace.to_lowercase().contains(&needle)
                            || s.category
                                .as_deref()
                                .is_some_and(|c| c.to_lowercase().contains(&needle))
                    })
                    .map(|s| (s.pinned, s.id, s.state()))
                    .collect();
                // Keep pinned chats at the top of each section while preserving recency order
                rows.sort_by_key(|(pinned, _, _)| !*pinned);
                rows.into_iter().map(|(_, id, st)| (id, st)).collect::<Vec<_>>()
            })
        })
    };

    let needs = filtered(|state| matches!(state, State::Waiting | State::Fault));
    let working = filtered(|state| state == State::Working);
    let earlier = filtered(|state| state == State::Idle);

    let count = Signal::derive(move || {
        let chats = store
            .sessions
            .with(|all| all.iter().filter(|s| s.is_chat()).count());
        format!("{chats} chats on this machine")
    });

    let browse_ws = Callback::new(move |()| {
        store.pick_folder_into(Callback::new(move |path| custom_workspace.set(path)));
    });

    view! {
        <div class="page">
            <PageHead title=Signal::stored("Chats".to_string()) subtitle=count>
                <Button
                    label=Signal::derive(move || {
                        if picking_ws.get() { "Done" } else { "Workspace" }.to_string()
                    })
                    tone=Signal::derive(move || {
                        if picking_ws.get() { Tone::Secondary } else { Tone::Quiet }
                    })
                    size=Size::Small
                    icon=Glyph::Folder
                    on_press=Callback::new(move |()| picking_ws.update(|open| *open = !*open))
                />
            </PageHead>
            <div class="column">
                <div class="composer-stack">
                    <Show when=move || picking_ws.get()>
                        <div class="inline-add">
                            <TextField
                                label="Workspace for new chat"
                                hide_label=true
                                value=custom_workspace
                                placeholder=store.default_workspace()
                                icon=Glyph::Folder
                                mono=true
                                clearable=true
                                size=Size::Small
                            />
                            <Show when=move || store.backend_connected.get()>
                                <Button label="Browse…" size=Size::Small on_press=browse_ws />
                            </Show>
                        </div>
                    </Show>
                    <Composer
                        working=false
                        model=store.model_choice(None)
                        detail=Signal::derive(move || {
                            format!("{} · {}", store.permissions_of(None), active_workspace.get())
                        })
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
                <TextField
                    label="Search chats"
                    hide_label=true
                    value=query
                    placeholder="Filter chats by title, category, or workspace"
                    icon=Glyph::Search
                    clearable=true
                />
                <Show when=move || any_pinned.get() || !categories.with(Vec::is_empty)>
                    <div class="choice-row" role="group" aria-label="Filter by category">
                        <Button
                            label="All"
                            size=Size::Small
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
                                let for_tone = cat.clone();
                                let for_press = cat.clone();
                                view! {
                                    <Button
                                        label=cat
                                        icon=Glyph::Folder
                                        size=Size::Small
                                        tone=Signal::derive(move || {
                                            if category_filter
                                                .get()
                                                .as_deref()
                                                .is_some_and(|c| c.eq_ignore_ascii_case(&for_tone))
                                            {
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
                    <p class="group__more">"No chats match that filter."</p>
                </Show>
            </div>
        </div>
    }
}
