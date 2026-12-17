//! One open chat: the conversation on one side, the work itself on the other.
//! A request is answered beside the work it is about, and nowhere else.

use leptos::{html, prelude::*, wasm_bindgen::JsCast};

use super::{
    cards::{state_word, Header, ProviderNotice},
    layout::{Edge, ResizeHandle},
    memory::Remembered,
    message_menu::{reveal, MessageMenu, Pickable, Picked},
    selection::{quoted, unquoted, SelectionReply},
    store::{acts, folded, Answer, Entry, Kind, Store, Subagent},
    Frame, View,
};
use crate::{
    backend::BusySendMode,
    components::{
        Activity, Button, Change, Chip, Composer, Glyph, Icon, Menu, Note, Panel, Plan,
        PlanStep, Progress, Quote,
        Reply, Said, Size, SlashCommand, State, Status, Steps, StreamingReply, Submission,
        TextField, Thinking, ThinkingSoon, Tone,
    },
};

/// The space between the Details button and the plate that hangs under it.
const DETAILS_GAP: i32 = 8;

/// Which side shows where there is only room for one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Talk,
    Work,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Changes,
    Output,
    Files,
    Agents,
}

/// What the screen is showing of its chat.
#[derive(Clone, Copy)]
struct Showing {
    side: RwSignal<Side>,
    tab: RwSignal<Tab>,
    review: NodeRef<html::Div>,
    frame: Frame,
    session: u32,
}

impl Showing {
    fn choose_side(self, side: Side) {
        self.side.set(side);
        self.frame.review_by_chat.update(|open| {
            if side == Side::Work {
                open.insert(self.session);
            } else {
                open.remove(&self.session);
            }
        });
    }

    fn open(self, tab: Option<Tab>) {
        if let Some(tab) = tab {
            self.tab.set(tab);
        }
        self.choose_side(Side::Work);
        request_animation_frame(move || {
            if let Some(review) = self.review.try_get_untracked().flatten() {
                let _ = review.focus();
            }
        });
    }
}

#[component]
pub fn ChatView(store: Store, frame: Frame, id: u32) -> impl IntoView {
    if !untrack(|| store.session_exists(id)) {
        let back = Callback::new(move |()| frame.go(View::Chats));
        return view! {
            <Header
                title=Signal::stored("Chat".to_string())
                subtitle=Signal::stored("This chat no longer exists".to_string())
            >
                <Button label="Back to Chats" size=Size::Small icon=Glyph::Back on_press=back />
            </Header>
        }
        .into_any();
    }

    let title = Signal::derive(move || store.read(id, |s| s.title.clone()));
    let context_info = Memo::new(move |_| {
        let max_ctx = store.context_window(&store.chat_access.model.get());
        store.read(id, |s| {
            s.usage.as_ref().map(|u| {
                let used = u.input_tokens.saturating_add(u.output_tokens);
                let pct = ((used as u64 * 100) / max_ctx as u64).min(100) as u32;
                let cache_pct = if u.input_tokens > 0 && u.cached_tokens > 0 {
                    Some(((u.cached_tokens as u64 * 100) / u.input_tokens as u64).min(100) as u32)
                } else {
                    None
                };
                (u.model.clone(), used, max_ctx, pct, cache_pct)
            })
        })
    });
    let subtitle = Signal::derive(move || {
        let ws = store.read(id, |s| s.workspace.clone());
        let show_usage = store.settings.with(|s| s.show_usage);
        if show_usage {
            if let Some((model, used, max_ctx, pct, cache_pct)) = context_info.get() {
                return match cache_pct {
                    Some(cp) => format!(
                        "{ws} · {model} · {:.1}k / {} ({pct}% · {cp}% cached)",
                        used as f64 / 1000.0,
                        super::store::short_tokens(max_ctx)
                    ),
                    None => format!(
                        "{ws} · {model} · {:.1}k / {} ({pct}%)",
                        used as f64 / 1000.0,
                        super::store::short_tokens(max_ctx)
                    ),
                };
            }
        }
        ws
    });
    let state = Memo::new(move |_| store.read(id, |s| s.state()));
    let working = Signal::derive(move || state.get() == State::Working);
    let awaiting = Memo::new(move |_| {
        working.get()
            && store.read(id, |s| {
                matches!(s.entries.last().map(|e| &e.kind), Some(Kind::Said { .. }))
            })
    });
    let state_label = Signal::derive(move || state_word(state.get()).to_string());
    let has_work = Memo::new(move |_| store.read(id, |s| s.has_work()));

    // Chat details (rename, workspace, context, export, delete), in a plate
    // that hangs under the Details button
    let details_at = RwSignal::new(None::<(i32, i32)>);
    let details_button = NodeRef::<html::Span>::new();
    let title_draft = RwSignal::new(String::new());
    let ws_draft = RwSignal::new(String::new());
    let copied = crate::clipboard::CopyFeedback::new();
    let sure_delete = RwSignal::new(false);

    let open_details = Callback::new(move |()| {
        let Some(el) = details_button.get_untracked() else {
            return;
        };
        let place = el.get_bounding_client_rect();
        title_draft.set(store.read(id, |s| s.title.clone()));
        ws_draft.set(store.read(id, |s| s.workspace.clone()));
        copied.clear();
        sure_delete.set(false);
        details_at.set(Some((
            place.right() as i32,
            place.bottom() as i32 + DETAILS_GAP,
        )));
    });
    let close_details = Callback::new(move |()| {
        details_at.set(None);
        let button = details_button
            .get_untracked()
            .and_then(|el| el.query_selector("button").ok().flatten())
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok());
        if let Some(button) = button {
            let _ = button.focus();
        }
    });
    // Whether Save would change anything
    let edited = Memo::new(move |_| {
        let (title, ws) = store.read(id, |s| (s.title.clone(), s.workspace.clone()));
        let draft = title_draft.get();
        !draft.trim().is_empty() && (draft.trim() != title || ws_draft.get().trim() != ws)
    });
    let save_meta = Callback::new(move |()| {
        if !edited.get_untracked() {
            return;
        }
        let next_title = title_draft.get_untracked().trim().to_string();
        let next_ws = ws_draft.get_untracked().trim().to_string();
        let (cur_title, cur_ws) =
            untrack(|| store.read(id, |s| (s.title.clone(), s.workspace.clone())));
        if next_title != cur_title {
            store.rename_chat(id, next_title);
        }
        if next_ws != cur_ws {
            store.set_chat_workspace(id, next_ws);
        }
        close_details.run(());
    });
    let browse_ws = Callback::new(move |()| {
        store.pick_folder_into(Callback::new(move |path| ws_draft.set(path)));
    });
    let copy_md = Callback::new(move |()| {
        let md = store.export_chat_markdown(id);
        copied.write(&md);
    });
    let compact_now = Callback::new(move |()| {
        store.compact_session(id);
        close_details.run(());
    });
    let delete_chat = Callback::new(move |()| {
        frame.go(View::Chats);
        frame.review_by_chat.update(|open| { open.remove(&id); });
        store.delete_chat(id);
    });

    let showing = untrack(|| {
        let (changes, output, agents) = store.read(id, |s| {
            (
                s.changes() > 0,
                !s.outputs().is_empty(),
                !s.subagents.is_empty(),
            )
        });
        Showing {
            side: RwSignal::new(if frame.review_by_chat.with_untracked(|open| open.contains(&id)) {
                Side::Work
            } else {
                Side::Talk
            }),
            frame,
            session: id,
            review: NodeRef::new(),
            tab: RwSignal::new(match (changes, output, agents) {
                (true, _, _) => Tab::Changes,
                (false, true, _) => Tab::Output,
                (false, false, true) => Tab::Agents,
                _ => Tab::Files,
            }),
        }
    });

    let reviewing = Memo::new(move |_| has_work.get() && showing.side.get() == Side::Work);
    let asking = Memo::new(move |_| store.read(id, |s| s.request().map(|(entry, _)| entry)));
    let work_switch = NodeRef::<html::Span>::new();
    let close_review = Callback::new(move |()| {
        showing.choose_side(Side::Talk);
        if let Some(button) = work_switch.get_untracked()
            .and_then(|el| el.query_selector("button").ok().flatten())
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = button.focus();
        }
    });
    let toggle_review = Callback::new(move |()| {
        if reviewing.get_untracked() { close_review.run(()); } else { showing.open(None); }
    });

    // What is being written, answered, edited, and the message a menu is open on
    let writing = frame.drafts.for_session(id);
    let draft = writing.text;
    let replying = writing.replying;
    let quoting = writing.quoting;
    let editing = writing.editing;
    let menu = RwSignal::new(None::<Picked>);
    let answer_to = Callback::new(move |entry: u32| {
        if editing.get_untracked().is_some() {
            store.toast("Save or cancel your edit before replying.", false);
            return;
        }
        quoting.set(None);
        replying.set(Some(entry));
    });
    let answer_words = Callback::new(move |(entry, words): (u32, String)| {
        if editing.get_untracked().is_some() {
            store.toast("Save or cancel your edit before replying.", false);
            return;
        }
        quoting.set(Some(words));
        replying.set(Some(entry));
    });
    let edit_entry = Callback::new(move |entry: u32| {
        if writing.occupied() {
            store.toast("Finish your draft before editing another message.", false);
            return;
        }
        let said = untrack(|| {
            store.read(id, |s| match s.entry(entry).map(|e| &e.kind) {
                Some(Kind::Said { text, .. }) => Some(text.clone()),
                _ => None,
            })
        });
        if let Some(said) = said {
            replying.set(None);
            quoting.set(None);
            editing.set(Some(entry));
            draft.set(said);
        }
    });
    let dismiss = Callback::new(move |()| {
        if editing.get_untracked().is_some() {
            editing.set(None);
            draft.set(String::new());
        }
        replying.set(None);
        quoting.set(None);
    });
    let close = Callback::new(move |()| menu.set(None));
    let context = Signal::derive(move || {
        if let Some(entry) = editing.get() {
            return store
                .words(id, entry)
                .map(|(_, text)| ("Editing".to_string(), text));
        }
        replying.get().and_then(|entry| {
            store.words(id, entry).map(|(who, text)| {
                (
                    format!("Replying to {who}"),
                    quoting.get().unwrap_or(text),
                )
            })
        })
    });

    // Picked words go ahead of the answer, where the agent reads them
    let with_quote = move |mut submission: Submission| {
        if let Some(words) = quoting.get_untracked() {
            submission.text = quoted(&words, &submission.text);
        }
        quoting.set(None);
        submission
    };
    let send = Callback::new(move |submission: Submission| {
        let edit_target = editing.get_untracked();
        editing.set(None);
        if edit_target.is_some_and(|entry| untrack(|| store.words(id, entry)).is_none()) {
            // A removed message must never turn Save edit into a new send.
            draft.set(submission.text);
            store.toast("The original message is gone. Your edit is now a draft.", true);
            return;
        }
        match edit_target {
            Some(entry) => store.rewrite(id, entry, submission.text),
            None => {
                let to = replying.get_untracked();
                replying.set(None);
                store.send(id, with_quote(submission), to);
            }
        }
    });
    let queue_send = Callback::new(move |submission: Submission| {
        editing.set(None);
        let to = replying.get_untracked();
        replying.set(None);
        store.queue_message(id, with_quote(submission), to, BusySendMode::Queue);
    });
    let steer_send = Callback::new(move |submission: Submission| {
        editing.set(None);
        let to = replying.get_untracked();
        replying.set(None);
        store.queue_message(id, with_quote(submission), to, BusySendMode::Steer);
    });
    let slash_commands = Signal::stored(vec![
        SlashCommand {
            name: "compact",
            description: "Summarize earlier turns to free context",
        },
        SlashCommand {
            name: "new",
            description: "Start a fresh chat",
        },
        SlashCommand {
            name: "stop",
            description: "Stop the active response",
        },
        SlashCommand {
            name: "memory",
            description: "Open global and bot memory",
        },
        SlashCommand {
            name: "settings",
            description: "Open Settings",
        },
    ]);
    let on_command = Callback::new(move |cmd: &'static str| match cmd {
        "compact" => store.compact_session(id),
        "new" => frame.go(View::Chats),
        "stop" => store.stop(id),
        "memory" => frame.go(View::Memory),
        "settings" => frame.go(View::Settings),
        _ => {}
    });
    let queued = Memo::new(move |_| store.read(id, |s| s.queue.clone()));
    let stop = Callback::new(move |()| store.stop(id));
    let retry = Callback::new(move |()| store.retry(id));
    let regenerate = Callback::new(move |entry: u32| store.regenerate(id, entry));
    let branch = Callback::new(move |entry: u32| {
        if let Some(branch) = store.branch(id, entry) {
            frame.open_chat(store, branch);
        }
    });

    // Keeps the newest part of the conversation in view unless the user scrolled up
    let scroll = NodeRef::<html::Div>::new();
    let pinned_bottom = RwSignal::new(true);
    let on_scroll = move |_| {
        if let Some(el) = scroll.get_untracked() {
            pinned_bottom.set(el.scroll_top().abs() <= 48);
        }
    };
    let jump_latest = Callback::new(move |()| {
        pinned_bottom.set(true);
        if let Some(el) = scroll.get_untracked() {
            el.set_scroll_top(0);
        }
    });
    let revision = Memo::new(move |_| {
        store.read(id, |s| {
            s.entries
                .iter()
                .map(|e| e.revision as usize + 1)
                .sum::<usize>()
        })
    });
    Effect::new(move |_| {
        revision.track();
        if !pinned_bottom.get_untracked() {
            return;
        }
        request_animation_frame(move || {
            // The view may be gone by now
            if let Some(el) = scroll.try_get_untracked().flatten() {
                if el.scroll_top().abs() <= 64 {
                    // The scroller is reversed in `app.css`, so zero is the newest
                    el.set_scroll_top(0);
                }
            }
        });
    });

    view! {
        <Header title=title subtitle=subtitle>
            <Show when=move || working.get()>
                <Button
                    label="Stop"
                    tone=Tone::Working
                    size=Size::Small
                    icon=Glyph::Stop
                    on_press=stop
                />
            </Show>
            <Show when=move || has_work.get()>
                <span class="header__anchor" node_ref=work_switch><Button
                    label="Work"
                    size=Size::Small
                    tone=Signal::derive(move || if reviewing.get() { Tone::Secondary } else { Tone::Quiet })
                    pressed=Signal::derive(move || reviewing.get())
                    on_press=toggle_review
                /></span>
            </Show>
            <span class="header__anchor" node_ref=details_button>
                <Button
                    label="Details"
                    size=Size::Small
                    tone=Signal::derive(move || {
                        if details_at.with(Option::is_some) { Tone::Secondary } else { Tone::Quiet }
                    })
                    on_press=open_details
                />
            </span>
            <Status framed=true state=state label=state_label />
        </Header>

        {move || details_at.get().map(|at| view! {
            <Menu at=at label="Chat details" flush=true align_end=true on_close=close_details>
                <div class="chat-details">
                    <h2 class="chat-details__head">"Chat details"</h2>
                    <div class="chat-details__fields">
                        <TextField label="Title" value=title_draft autofocus=true on_submit=save_meta />
                        <div class="inline-add">
                            <TextField
                                label="Workspace"
                                value=ws_draft
                                icon=Glyph::Folder
                                mono=true
                                on_submit=save_meta
                            />
                            <Show when=move || store.backend_connected.get()>
                                <Button label="Browse" size=Size::Small on_press=browse_ws />
                            </Show>
                        </div>
                    </div>
                    {move || context_info.get().map(|(_, used, max_ctx, pct, cache_pct)| {
                        let size = format!(
                            "{:.1}k of {} · {pct}%",
                            used as f64 / 1000.0,
                            super::store::short_tokens(max_ctx)
                        );
                        view! {
                            <div class="chat-details__context">
                                <div class="context-meter">
                                    <div class="context-meter__head">
                                        <span>"Context"</span>
                                        <span>{size}</span>
                                    </div>
                                    <div
                                        class="context-meter__track"
                                        role="progressbar"
                                        aria-label="Context window used"
                                        aria-valuenow=pct.to_string()
                                        aria-valuemin="0"
                                        aria-valuemax="100"
                                    >
                                        <span class="context-meter__fill" style:width=format!("{pct}%")></span>
                                    </div>
                                    {cache_pct.map(|cp| view! {
                                        <span class="chat-details__note">{format!("{cp}% of the last request came from the cache")}</span>
                                    })}
                                </div>
                                <Button label="Compact" size=Size::Small on_press=compact_now />
                            </div>
                        }
                    })}
                    <div class="chat-details__foot">
                        {move || if sure_delete.get() {
                            view! {
                                <span class="chat-details__ask">"Delete this chat for good?"</span>
                                <span class="chat-details__end">
                                    <Button
                                        label="Keep it"
                                        tone=Tone::Quiet
                                        size=Size::Small
                                        on_press=Callback::new(move |()| sure_delete.set(false))
                                    />
                                    <Button label="Delete" size=Size::Small icon=Glyph::Trash on_press=delete_chat />
                                </span>
                            }
                            .into_any()
                        } else {
                            view! {
                                <Button
                                    label=Signal::derive(move || {
                                        copied.label("Copy Markdown", "Copied")
                                    })
                                    tone=Tone::Quiet
                                    size=Size::Small
                                    icon=Glyph::Copy
                                    on_press=copy_md
                                />
                                <Button
                                    label="Delete…"
                                    tone=Tone::Quiet
                                    size=Size::Small
                                    icon=Glyph::Trash
                                    on_press=Callback::new(move |()| sure_delete.set(true))
                                />
                                <span class="chat-details__end">
                                    <Button
                                        label="Save"
                                        tone=Tone::Primary
                                        size=Size::Small
                                        disabled=Signal::derive(move || !edited.get())
                                        on_press=save_meta
                                    />
                                </span>
                            }
                            .into_any()
                        }}
                    </div>
                </div>
            </Menu>
        })}

        <div
            class="chat"
            class:chat--solo=move || !reviewing.get()
            class:is-showing-work=move || reviewing.get()
            on:nilshowconversation=move |_: web_sys::Event| showing.choose_side(Side::Talk)
        >
            <section class="talk" data-active=move || (frame.view.get() == View::Chat && store.current_chat.get() == id).then_some("") aria-label="Conversation">
                <div class="thread" node_ref=scroll on:scroll=on_scroll>
                    <div class="thread__column" aria-live="polite">
                        <For
                            each=move || store.read(id, |s| folded(&s.entries))
                            key=|run| run_key(run)
                            let:run
                        >
                            {shown(store, showing, id, menu, run)}
                        </For>
                        // Something shows the moment a message is sent, before the
                        // model's first thought or word arrives
                        <Show when=move || awaiting.get()>
                            <ThinkingSoon />
                        </Show>
                        <Show when=move || state.get() == State::Fault>
                            <Panel
                                title="Connection failed"
                                fault=true
                                footer=move || view! {
                                    <Button label="Try again" size=Size::Small on_press=retry />
                                }
                            >
                                <p>{move || store.read(id, |s| s.fault.clone().unwrap_or_default())}</p>
                            </Panel>
                        </Show>
                    </div>
                </div>
                <div class="dock">
                    <Show when=move || !pinned_bottom.get()>
                        <div class="jump-latest">
                            <Button
                                label="Jump to latest"
                                tone=Tone::Secondary
                                size=Size::Small
                                on_press=jump_latest
                            />
                        </div>
                    </Show>
                    {move || if !reviewing.get() {
                        asking.get().map(|entry| view! { <div class="dock__ask"><Asking store=store id=id entry=entry /></div> })
                    } else { None }}
                    <div class="composer-stack">
                        <Show when=move || !queued.with(Vec::is_empty)>
                            <ul class="queue-tray rimmed" aria-label="Queued messages">
                                <For each=move || queued.get() key=|item| (item.id, item.mode) let:item>
                                    {
                                        let qid = item.id;
                                        let is_steer = item.mode == BusySendMode::Steer;
                                        let label = if item.text.is_empty() {
                                            item.files.join(", ")
                                        } else {
                                            item.text.clone()
                                        };
                                        let toggle_mode = Callback::new(move |()| {
                                            let next = if is_steer {
                                                BusySendMode::Queue
                                            } else {
                                                BusySendMode::Steer
                                            };
                                            store.set_queued_mode(id, qid, next);
                                        });
                                        let send_now = Callback::new(move |()| {
                                            store.send_queued_now(id, qid);
                                        });
                                        let edit_item = Callback::new(move |()| {
                                            if writing.occupied() {
                                                store.toast("Finish your draft before editing a queued message.", false);
                                                return;
                                            }
                                            if let Some(removed) = store.cancel_queued(id, qid) {
                                                let (words, answer) = unquoted(&removed.text);
                                                quoting.set(words);
                                                draft.set(answer.to_string());
                                                writing.attachments.files.set(removed.files);
                                                replying.set(removed.reply_to);
                                                request_animation_frame(move || {
                                                    if let Ok(Some(active)) = document().query_selector(
                                                        ".talk[data-active] .composer__input"
                                                    ) {
                                                        let _ = active.unchecked_into::<web_sys::HtmlElement>().focus();
                                                    }
                                                });
                                            }
                                        });
                                        let remove_item = Callback::new(move |()| {
                                            let _ = store.cancel_queued(id, qid);
                                        });
                                        view! {
                                            <li class="queue-item" class:is-steer=is_steer>
                                                <div class="queue-item__body">
                                                    <span class="queue-item__tag">
                                                        {move || {
                                                            if !working.get() {
                                                                "Paused in queue"
                                                            } else if is_steer {
                                                                "Steer · after next step"
                                                            } else {
                                                                "Queued · next turn"
                                                            }
                                                        }}
                                                    </span>
                                                    <span class="queue-item__text">{label}</span>
                                                </div>
                                                <div class="queue-item__actions">
                                                    {move || {
                                                        if !working.get() {
                                                            view! {
                                                                <Button
                                                                    label="Send now"
                                                                    tone=Tone::Primary
                                                                    size=Size::Small
                                                                    on_press=send_now
                                                                />
                                                            }
                                                            .into_any()
                                                        } else {
                                                            view! {
                                                                <Button
                                                                    label=if is_steer { "Wait" } else { "Steer" }
                                                                    tone=if is_steer { Tone::Secondary } else { Tone::Quiet }
                                                                    size=Size::Small
                                                                    on_press=toggle_mode
                                                                />
                                                            }
                                                            .into_any()
                                                        }
                                                    }}
                                                    <Button
                                                        label="Edit"
                                                        tone=Tone::Quiet
                                                        size=Size::Small
                                                        icon=Glyph::Edit
                                                        icon_only=true
                                                        on_press=edit_item
                                                    />
                                                    <Button
                                                        label="Remove"
                                                        tone=Tone::Quiet
                                                        size=Size::Small
                                                        icon=Glyph::Close
                                                        icon_only=true
                                                        on_press=remove_item
                                                    />
                                                </div>
                                            </li>
                                        }
                                    }
                                </For>
                            </ul>
                        </Show>
                        <ProviderNotice
                            store=store
                            frame=frame
                            model=Signal::derive(move || store.chat_access.model.get())
                        />
                        <Composer
                            working=working
                            model=store.model_choice(None)
                            draft=draft
                            attachments=writing.attachments
                            editing=Signal::derive(move || editing.get().is_some())
                            active=Signal::derive(move || frame.view.get() == View::Chat && store.current_chat.get() == id)
                            context=context
                            commands=slash_commands
                            on_command=on_command
                            send_on_enter=store.send_on_enter()
                            busy_mode=store.busy_chat_mode()
                            on_queue=queue_send
                            on_steer=steer_send
                            on_dismiss=dismiss
                            on_send=send
                            on_stop=stop
                        />
                    </div>
                </div>
            </section>
            <Show when=move || has_work.get()>
                <ResizeHandle edge=Edge::Side />
                <Work store=store id=id state=state showing=showing reviewing=reviewing asking=asking close_review=close_review />
            </Show>
        </div>
        <SelectionReply session=id on_quote=answer_words />
        {move || {
            menu.get().map(|picked| {
                view! {
                    <MessageMenu
                        store=store
                        session=id
                        picked=picked
                        on_reply=answer_to
                        on_edit=edit_entry
                        on_regenerate=regenerate
                        on_branch=branch
                        deleting=true
                        on_close=close
                    />
                }
            })
        }}
    }
    .into_any()
}

/// Which entries a run holds, and how far each has changed, so that it is
/// drawn again when any of them changes.
fn run_key(run: &[Entry]) -> Vec<(u32, u32)> {
    run.iter().map(|e| (e.id, e.revision)).collect()
}

/// One entry of the conversation, or a run of activity folded into one.
fn shown(
    store: Store,
    showing: Showing,
    session: u32,
    menu: RwSignal<Option<Picked>>,
    mut run: Vec<Entry>,
) -> AnyView {
    if run.len() == 1 {
        return line(store, showing, session, menu, run.remove(0));
    }
    view! { <Activity acts=acts(&run) entry=Some(run[0].id) /> }.into_any()
}

/// One entry of the conversation. Work is only pointed to from here.
fn line(
    store: Store,
    showing: Showing,
    session: u32,
    menu: RwSignal<Option<Picked>>,
    entry: Entry,
) -> AnyView {
    let show = move |tab: Option<Tab>| {
        Callback::new(move |()| {
            showing.open(tab);
        })
    };

    let id = entry.id;
    // What was picked out of a reply, if it is that which is being answered
    let (picked, entry_kind) = match entry.kind {
        Kind::Said { text, files } => {
            let (words, answer) = unquoted(&text);
            (words, Kind::Said { text: answer.to_string(), files })
        }
        kind => (None, kind),
    };
    let quote = match (entry.reply_to, picked) {
        (Some(to), picked) => {
            let (who, text) = untrack(|| store.words(session, to))
                .unwrap_or_else(|| (String::new(), "Message deleted".to_string()));
            let back = Callback::new(move |()| reveal(session, to));
            Some(view! { <Quote who=who text=picked.unwrap_or(text) on_press=back /> })
        }
        (None, Some(words)) => Some(view! { <Quote who="Quoted" text=words /> }),
        (None, None) => None,
    };

    match entry_kind {
        Kind::Said { text, files } => view! {
            <Pickable menu=menu session=session entry=id>
                <div class="entry__quote entry__quote--mine">{quote}</div>
                <Said text=text files=files on_show_files=show(Some(Tab::Files)) />
            </Pickable>
        }
        .into_any(),
        Kind::Reply(text) => view! {
            <Pickable menu=menu session=session entry=id>
                <Reply text=text />
            </Pickable>
        }
        .into_any(),
        Kind::Thinking(block) => view! { <Thinking block=block /> }.into_any(),
        Kind::Streaming(stream) => view! {
            <Pickable menu=menu session=session entry=id>
                <StreamingReply stream=stream />
            </Pickable>
        }
        .into_any(),
        Kind::Plan(plan) => view! {
            <Plan steps=plan.steps state=plan.state />
            <div class="pointer">
                <Button label="Open plan" tone=Tone::Quiet size=Size::Small on_press=show(None) />
            </div>
        }.into_any(),
        Kind::Steps(steps) => view! { <Steps steps=steps entry=Some(id) /> }.into_any(),
        Kind::Change { file, .. } => view! {
            <div class="pointer">
                <Button
                    label=format!("Change to {file}")
                    size=Size::Small
                    icon=Glyph::File
                    on_press=show(Some(Tab::Changes))
                />
            </div>
        }
        .into_any(),
        Kind::Subagent { id: sub_id, role } => {
            let sub_state = Signal::derive(move || {
                store.read(session, |s| {
                    s.subagents
                        .iter()
                        .find(|a| a.id == sub_id)
                        .map_or(State::Idle, |a| a.state)
                })
            });
            view! {
                <div class="pointer">
                    <Status state=sub_state label=format!("Subagent · {role}") />
                    <Button
                        label="Inspect"
                        size=Size::Small
                        icon=Glyph::Bot
                        on_press=show(Some(Tab::Agents))
                    />
                </div>
            }
            .into_any()
        }
        Kind::Ask(request) => match request.answer {
            None => view! {
                <div class="pointer">
                    <Status state=State::Waiting label="Waiting for your answer" />
                    <span class="pointer__show">
                        <Button label="Show" size=Size::Small on_press=show(None) />
                    </span>
                </div>
            }
            .into_any(),
            Some(answer) => {
                let label = match answer {
                    Answer::Allowed => "You allowed this once",
                    Answer::Always => "You allowed this from now on",
                    Answer::Declined => "You declined this",
                };
                view! { <Status label=label /> }.into_any()
            }
        },
        Kind::Handoff { from } => {
            let text = untrack(|| format!("From {}", store.bot_name(from)));
            view! { <Note text=text /> }.into_any()
        }
        Kind::Routine(name) => view! { <Note text=format!("Schedule · {name}") /> }.into_any(),
        Kind::Note(text) => {
            let shown = if text.starts_with("Compacted summary:") {
                "Earlier turns compacted".to_string()
            } else {
                text
            };
            view! { <Note text=shown /> }.into_any()
        }
        Kind::Remembered(fact) => view! { <Remembered store=store fact=fact /> }.into_any(),
    }
}

/// Keep the current task in view even when a short window or a long plan
/// would otherwise fill the entire review area. Explicit choices win on resize.
fn plan_open(override_open: Option<bool>, short: bool, steps: usize) -> bool {
    override_open.unwrap_or(!short && steps <= 6)
}

#[component]
fn WorkPlan(steps: Signal<Vec<PlanStep>>, state: Memo<State>) -> impl IntoView {
    let preference = RwSignal::new(None::<bool>);
    let short = RwSignal::new(false);
    if let Ok(Some(query)) = window().match_media("(max-height: 640px)") {
        short.set(query.matches());
        let update = leptos::wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::MediaQueryListEvent)>::new(
            move |event: web_sys::MediaQueryListEvent| {
                short.try_set(event.matches());
            },
        );
        query.set_onchange(Some(update.as_ref().unchecked_ref()));
        let listener = StoredValue::new_local((query, update));
        on_cleanup(move || {
            listener.try_with_value(|(query, _)| query.set_onchange(None));
        });
    }
    let expanded = Memo::new(move |_| plan_open(preference.get(), short.get(), steps.with(Vec::len)));
    let count = Signal::derive(move || {
        steps.with(|all| {
            let done = all.iter().filter(|step| step.progress == Progress::Done).count();
            format!("{done}/{} done", all.len())
        })
    });
    let active = Signal::derive(move || {
        steps.with(|all| {
            all.iter()
                .find(|step| step.progress == Progress::Now)
                .map(|step| step.title.clone())
                .unwrap_or_default()
        })
    });
    view! {
        <div class="work-plan">
            <button
                class="work-plan__toggle"
                type="button"
                aria-expanded=move || expanded.get().to_string()
                on:click=move |_| preference.set(Some(!expanded.get_untracked()))
            >
                <Icon glyph=Glyph::Chevron />
                "Plan"
                <span class="work-plan__active" title=move || active.get()>
                    {move || (!expanded.get()).then(|| active.get())}
                </span>
                <span class="work-plan__count">{move || count.get()}</span>
            </button>
            <Show when=move || expanded.get()>
                <Plan steps=steps state=state />
            </Show>
        </div>
    }
}

/// The work itself: the plan, what changed, what was printed, what was read, and
/// any question about it.
#[component]
fn Work(store: Store, id: u32, state: Memo<State>, showing: Showing, reviewing: Memo<bool>, asking: Memo<Option<u32>>, close_review: Callback<()>) -> impl IntoView {
    let plan = Signal::derive(move || store.read(id, |s| s.plan.clone()));
    let counts = Memo::new(move |_| {
        store.read(id, |s| {
            (
                s.changes(),
                s.outputs().len(),
                s.files.len(),
                s.subagents.len(),
            )
        })
    });
    let tabs = [
        (Tab::Changes, "Changes"),
        (Tab::Output, "Output"),
        (Tab::Files, "Files"),
        (Tab::Agents, "Agents"),
    ]
    .map(|(tab, name)| {
        let label = Signal::derive(move || {
            let (changes, outputs, files, agents) = counts.get();
            let count = match tab {
                Tab::Changes => changes,
                Tab::Output => outputs,
                Tab::Files => files,
                Tab::Agents => agents,
            };
            if count > 0 {
                format!("{name} {count}")
            } else {
                name.to_string()
            }
        });
        let tone = Signal::derive(move || {
            if showing.tab.get() == tab {
                Tone::Secondary
            } else {
                Tone::Quiet
            }
        });
        let choose = Callback::new(move |()| showing.tab.set(tab));
        view! {
            <Button label=label tone=tone size=Size::Small
                pressed=Signal::derive(move || showing.tab.get() == tab)
                on_press=choose
            />
        }
    })
    .collect_view();

    view! {
        <section
            class="work" aria-label="Work"
            on:keydown=move |event: leptos::ev::KeyboardEvent| {
                if event.key() == "Escape" && !event.default_prevented() {
                    event.stop_propagation();
                    close_review.run(());
                }
            }
        >
            <div class="work__review" role="region" aria-label="Plan and work details" tabindex="0" node_ref=showing.review>
                <Show when=move || !plan.with(Vec::is_empty)>
                    <WorkPlan steps=plan state=state />
                </Show>
                <div class="choice-row" role="group" aria-label="Kind of work">{tabs}</div>
                <div class="work__body">
                    {move || match showing.tab.get() {
                        Tab::Changes => changes(store, id).into_any(),
                        Tab::Output => outputs(store, id).into_any(),
                        Tab::Files => files(store, id).into_any(),
                        Tab::Agents => agents_view(store, id).into_any(),
                    }}
                </div>
            </div>
            {move || if reviewing.get() { asking.get().map(|entry| view! { <Asking store=store id=id entry=entry /> }) } else { None }}
        </section>
    }
}

fn empty(text: &'static str) -> impl IntoView {
    view! { <p class="work__empty">{text}</p> }
}

fn changes(store: Store, id: u32) -> impl IntoView {
    let entries = Memo::new(move |_| {
        store.read(id, |s| {
            s.entries
                .iter()
                .filter_map(|e| match &e.kind {
                    Kind::Change {
                        file,
                        removed,
                        added,
                        reverted,
                    } => Some((
                        e.id,
                        file.clone(),
                        removed.clone(),
                        added.clone(),
                        *reverted,
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
    });
    view! {
        <Show
            when=move || !entries.with(Vec::is_empty)
            fallback=|| empty("No changes to files yet.")
        >
            <For each=move || entries.get() key=|&(eid, _, _, _, rev)| (eid, rev) let:item>
                {
                    let (entry_id, file, removed, added, reverted) = item;
                    let revert = Callback::new(move |()| store.revert_change(id, entry_id));
                    view! {
                        <Change
                            file=file
                            removed=removed
                            added=added
                            reverted=reverted
                            on_revert=revert
                        />
                    }
                }
            </For>
        </Show>
    }
}

fn agents_view(store: Store, session_id: u32) -> impl IntoView {
    let ids = Memo::new(move |_| {
        store.read(session_id, |s| {
            s.subagents.iter().map(|a| a.id.clone()).collect::<Vec<_>>()
        })
    });
    view! {
        <Show
            when=move || !ids.with(Vec::is_empty)
            fallback=|| empty("No subagents spawned in this chat yet.")
        >
            <For each=move || ids.get() key=|id| id.clone() let:sub_id>
                {
                    let init = untrack(|| {
                        store.read(session_id, |s| {
                            s.subagents.iter().find(|a| a.id == sub_id).cloned()
                        })
                    });
                    init.map(|agent| view! { <SubagentCard store=store session_id=session_id agent=agent /> })
                }
            </For>
        </Show>
    }
}

#[component]
pub fn SubagentCard(store: Store, session_id: u32, agent: Subagent) -> impl IntoView {
    let sub_id = agent.id.clone();
    let fallback = StoredValue::new(agent);
    let live_id = sub_id.clone();
    let live = Memo::new(move |_| {
        store
            .read(session_id, |s| {
                s.subagents.iter().find(|a| a.id == live_id).cloned()
            })
            .unwrap_or_else(|| fallback.get_value())
    });

    let draft = RwSignal::new(String::new());
    let blank = Signal::derive(move || draft.with(|d| d.trim().is_empty()));

    let stop_id = sub_id.clone();
    let stop = Callback::new(move |()| store.stop_subagent(session_id, stop_id.clone()));
    let send_id = sub_id.clone();
    let send = Callback::new(move |()| {
        let text = draft.get_untracked();
        if !text.trim().is_empty() {
            store.message_subagent(session_id, send_id.clone(), text);
            draft.set(String::new());
        }
    });

    let title = Signal::derive(move || live.with(|a| a.role.clone()));
    let subtitle = Signal::derive(move || live.with(|a| format!("{} · {}", a.model, a.detail)));
    let is_working = Signal::derive(move || live.with(|a| a.state == State::Working));
    let is_waiting = Signal::derive(move || live.with(|a| a.state == State::Waiting));
    let is_fault = Signal::derive(move || live.with(|a| a.state == State::Fault));

    view! {
        <Panel
            title=title
            subtitle=subtitle
            working=is_working
            waiting=is_waiting
            fault=is_fault
            actions=move || {
                view! {
                    <Show when=move || is_working.get()>
                        <Button label="Stop" tone=Tone::Working size=Size::Small on_press=stop />
                    </Show>
                }
            }
        >
            <div class="subagent">
                <p class="subagent__prompt">{move || live.with(|a| a.prompt.clone())}</p>
                {move || {
                    let steps = live.with(|a| a.steps.clone());
                    (!steps.is_empty()).then(|| view! { <Steps steps=steps /> })
                }}
                {move || {
                    live.with(|a| a.summary.clone()).map(|summary| view! {
                        <p class="subagent__summary">{summary}</p>
                    })
                }}
                {move || {
                    let (role, messages) = live.with(|a| (a.role.clone(), a.messages.clone()));
                    (!messages.is_empty()).then(|| view! {
                        <ul class="subagent__msgs">
                            {messages
                                .into_iter()
                                .map(|msg| {
                                    let who = if msg.from_user {
                                        "You".to_string()
                                    } else {
                                        role.clone()
                                    };
                                    view! {
                                        <li class="subagent__msg" class:is-mine=msg.from_user>
                                            <span class="subagent__who">{who}</span>
                                            <span>{msg.text}</span>
                                        </li>
                                    }
                                })
                                .collect_view()}
                        </ul>
                    })
                }}
                <div class="inline-add">
                    <TextField
                        label="Message subagent"
                        hide_label=true
                        value=draft
                        placeholder="Message or steer this subagent…"
                        size=Size::Small
                        on_submit=send
                    />
                    <Button
                        label="Send"
                        size=Size::Small
                        icon=Glyph::Send
                        icon_only=true
                        disabled=blank
                        on_press=send
                    />
                </div>
            </div>
        </Panel>
    }
}

fn outputs(store: Store, id: u32) -> impl IntoView {
    let all = Memo::new(move |_| store.read(id, |s| s.outputs()));
    move || {
        let all = all.get();
        if all.is_empty() {
            empty("Nothing has printed anything yet.").into_any()
        } else {
            all.into_iter()
                .rev()
                .map(|(title, output)| {
                    let copied = crate::clipboard::CopyFeedback::new();
                    let to_copy = StoredValue::new(output.clone());
                    let copy = Callback::new(move |()| {
                        to_copy.with_value(|text| copied.write(text));
                    });
                    view! {
                        <figure class="output rimmed">
                            <figcaption class="output__head">
                                <span>{title}</span>
                                <Button
                                    label=Signal::derive(move || {
                                        copied.label("Copy", "Copied")
                                    })
                                    tone=Tone::Quiet
                                    size=Size::Small
                                    icon=Glyph::Copy
                                    on_press=copy
                                />
                            </figcaption>
                            <pre tabindex="0">{output}</pre>
                        </figure>
                    }
                })
                .collect_view()
                .into_any()
        }
    }
}

fn files(store: Store, id: u32) -> impl IntoView {
    let all = Memo::new(move |_| store.read(id, |s| (s.workspace.clone(), s.files.clone())));
    move || {
        let (workspace, all) = all.get();
        if all.is_empty() {
            empty("No files in this chat yet. Attach one to a message.").into_any()
        } else {
            view! {
                <div class="files">
                    {all
                        .into_iter()
                        .map(|file| {
                            let ws = workspace.clone();
                            let path = file.clone();
                            let label = file
                                .rsplit(['/', '\\'])
                                .next()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&file)
                                .to_string();
                            view! {
                                <button
                                    type="button"
                                    class="file-chip-btn"
                                    title=file.clone()
                                    on:click=move |_| {
                                        if store.backend_connected.get_untracked() {
                                            store.open_file(ws.clone(), path.clone());
                                        } else {
                                            crate::clipboard::copy(&path, move |ok| {
                                                store.toast(if ok { "Copied file path" } else { "Copy failed" }, !ok);
                                            });
                                        }
                                    }
                                >
                                    <Chip label=label icon=Glyph::File />
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            }
            .into_any()
        }
    }
}

/// The open request, with its three answers.
#[component]
fn Asking(store: Store, id: u32, entry: u32) -> impl IntoView {
    let (question, command) = untrack(|| {
        store.read(id, |s| {
            s.request()
                .map(|(_, r)| (r.question, r.command))
                .unwrap_or_default()
        })
    });
    let answer = move |answer| Callback::new(move |()| store.answer(id, entry, answer));

    view! {
        <div class="work__ask" role="region" aria-label="Permission request">
            <Panel
                title="Permission needed"
                subtitle="“Always allow” lets chats do this without asking"
                waiting=true
                footer=move || view! {
                    <Button label="Not now" tone=Tone::Quiet size=Size::Small on_press=answer(Answer::Declined) />
                    <Button label="Always allow" size=Size::Small on_press=answer(Answer::Always) />
                    <Button label="Allow once" tone=Tone::Primary size=Size::Small on_press=answer(Answer::Allowed) />
                }
            >
                <p>{question}</p>
                {command.map(|cmd| view! { <pre class="ask-cmd" tabindex="0">{cmd}</pre> })}
            </Panel>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::plan_open;

    #[test]
    fn compact_plans_keep_review_visible_and_respect_manual_choices() {
        assert!(plan_open(None, false, 6));
        assert!(!plan_open(None, false, 7));
        assert!(!plan_open(None, true, 2));
        assert!(plan_open(Some(true), true, 30));
        assert!(!plan_open(Some(false), false, 1));
    }
}
