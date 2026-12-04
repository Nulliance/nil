//! One open chat: the conversation on one side, the work itself on the other.
//! A request is answered beside the work it is about, and nowhere else.

use leptos::{ev, html, prelude::*};

use super::{
    cards::{state_word, Header},
    layout::{Edge, ResizeHandle},
    memory::Remembered,
    message_menu::{reveal, MessageMenu, Pickable, Picked},
    store::{Answer, Entry, Kind, Store},
};
use crate::components::{
    choices, Button, Change, Chip, Composer, Glyph, Note, Panel, Plan, Quote, Reply, Said, Size,
    State, Status, Steps, StreamingReply, Submission, Tone,
};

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
}

/// What the screen is showing of its chat.
#[derive(Clone, Copy)]
struct Showing {
    side: RwSignal<Side>,
    tab: RwSignal<Tab>,
}

#[component]
pub fn ChatView(store: Store, id: u32) -> impl IntoView {
    let title = Signal::derive(move || store.read(id, |s| s.title.clone()));
    let subtitle = Signal::derive(move || store.read(id, |s| s.workspace.clone()));
    let state = Memo::new(move |_| store.read(id, |s| s.state()));
    let working = Signal::derive(move || state.get() == State::Working);
    let state_label = Signal::derive(move || state_word(state.get()).to_string());
    let has_work = Memo::new(move |_| store.read(id, |s| s.has_work()));

    let showing = untrack(|| {
        let (asking, changes, output) = store.read(id, |s| {
            (
                s.request().is_some(),
                s.changes() > 0,
                !s.outputs().is_empty(),
            )
        });
        Showing {
            side: RwSignal::new(if asking { Side::Work } else { Side::Talk }),
            tab: RwSignal::new(match (changes, output) {
                (true, _) => Tab::Changes,
                (false, true) => Tab::Output,
                _ => Tab::Files,
            }),
        }
    });

    // What is being answered, and the message a menu is open on
    let replying = RwSignal::new(None::<u32>);
    let menu = RwSignal::new(None::<Picked>);
    let answer_to = Callback::new(move |entry: u32| replying.set(Some(entry)));
    let dismiss = Callback::new(move |()| replying.set(None));
    let close = Callback::new(move |()| menu.set(None));
    let context = Signal::derive(move || {
        replying.get().and_then(|entry| {
            store
                .words(id, entry)
                .map(|(who, text)| (format!("Replying to {who}"), text))
        })
    });

    let send = Callback::new(move |submission: Submission| {
        let to = replying.get_untracked();
        replying.set(None);
        store.send(id, submission, to);
    });
    let stop = Callback::new(move |()| store.stop(id));
    let retry = Callback::new(move |()| store.retry(id));

    // Keeps the newest part of the conversation in view
    let scroll = NodeRef::<html::Div>::new();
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
        request_animation_frame(move || {
            // The view may be gone by now
            if let Some(el) = scroll.try_get_untracked().flatten() {
                // The scroller is reversed in `app.css`, so zero is the newest
                el.set_scroll_top(0);
            }
        });
    });

    let (brief, brief_files) = untrack(|| store.read(id, |s| s.brief()));
    // The first thing said stays above the conversation, so it is not repeated
    let first = untrack(|| {
        store.read(id, |s| {
            s.entries
                .iter()
                .find(|e| matches!(e.kind, Kind::Said { .. }))
                .map(|e| e.id)
        })
    });

    view! {
        <Header title=title subtitle=subtitle>
            <Status framed=true state=state label=state_label />
        </Header>

        <div
            class="chat"
            class:chat--solo=move || !has_work.get()
            class:is-showing-work=move || showing.side.get() == Side::Work
        >
            <Show when=move || has_work.get()>
                <div class="chat__sides choice-row" role="group" aria-label="Show">
                    {choices(&[("Conversation", Side::Talk), ("Work", Side::Work)], showing.side)}
                </div>
            </Show>
            <section class="talk" aria-label="Conversation">
                <div
                    class="brief"
                    on:contextmenu=move |event: ev::MouseEvent| {
                        if let Some(first) = first {
                            event.prevent_default();
                            menu.set(Some(Picked::new(first, (event.client_x(), event.client_y()))));
                        }
                    }
                >
                    <Said text=brief files=brief_files />
                </div>
                <div class="thread" node_ref=scroll>
                    <div class="thread__column" aria-live="polite">
                        <For
                            each=move || {
                                store.read(id, |s| {
                                    s.entries
                                        .iter()
                                        .filter(|e| Some(e.id) != first)
                                        .cloned()
                                        .collect::<Vec<_>>()
                                })
                            }
                            key=|entry| (entry.id, entry.revision)
                            let:entry
                        >
                            {line(store, showing, id, menu, entry)}
                        </For>
                        <Show when=move || state.get() == State::Fault>
                            <Panel
                                title="Connection failed"
                                fault=true
                                footer=move || view! {
                                    <Button label="Try again" size=Size::Small on_press=retry />
                                }
                            >
                                <p>{move || store.read(id, |s| s.fault.unwrap_or_default().to_string())}</p>
                            </Panel>
                        </Show>
                    </div>
                </div>
                <div class="dock">
                    <Composer
                        working=working
                        model=store.model_choice(None)
                        detail=Signal::derive(move || store.permissions_of(None).to_string())
                        context=context
                        on_dismiss=dismiss
                        on_send=send
                        on_stop=stop
                    />
                </div>
            </section>
            <Show when=move || has_work.get()>
                <ResizeHandle edge=Edge::Side />
                <Work store=store id=id state=state showing=showing />
            </Show>
        </div>
        {move || {
            menu.get().map(|picked| {
                // What started the chat stays
                let deleting = Some(picked.entry) != first;
                view! {
                    <MessageMenu
                        store=store
                        session=id
                        picked=picked
                        on_reply=answer_to
                        deleting=deleting
                        on_close=close
                    />
                }
            })
        }}
    }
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
            if let Some(tab) = tab {
                showing.tab.set(tab);
            }
            showing.side.set(Side::Work);
        })
    };

    let id = entry.id;
    let quote = entry.reply_to.map(|to| {
        let (who, text) = untrack(|| store.words(session, to))
            .unwrap_or_else(|| (String::new(), "Message deleted".to_string()));
        let back = Callback::new(move |()| reveal(session, to));
        view! { <Quote who=who text=text on_press=back /> }
    });

    match entry.kind {
        Kind::Said { text, files } => view! {
            <Pickable menu=menu session=session entry=id>
                <div class="entry__quote entry__quote--mine">{quote}</div>
                <Said text=text files=files />
            </Pickable>
        }
        .into_any(),
        Kind::Reply(text) => view! {
            <Pickable menu=menu session=session entry=id>
                <Reply text=text />
            </Pickable>
        }
        .into_any(),
        Kind::Streaming(stream) => view! {
            <Pickable menu=menu session=session entry=id>
                <StreamingReply stream=stream />
            </Pickable>
        }
        .into_any(),
        Kind::Plan(plan) => view! { <Plan steps=plan.steps state=plan.state /> }.into_any(),
        Kind::Steps(steps) => view! { <Steps steps=steps /> }.into_any(),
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
        Kind::Remembered(fact) => view! { <Remembered store=store fact=fact /> }.into_any(),
    }
}

/// The work itself: the plan, what changed, what was printed, what was read, and
/// any question about it.
#[component]
fn Work(store: Store, id: u32, state: Memo<State>, showing: Showing) -> impl IntoView {
    let plan = Signal::derive(move || store.read(id, |s| s.plan.clone()));
    let counts =
        Memo::new(move |_| store.read(id, |s| (s.changes(), s.outputs().len(), s.files.len())));
    let asking = Memo::new(move |_| store.read(id, |s| s.request().map(|(entry, _)| entry)));

    let tabs = move || {
        let (changes, outputs, files) = counts.get();
        [
            (Tab::Changes, "Changes", changes),
            (Tab::Output, "Output", outputs),
            (Tab::Files, "Files", files),
        ]
        .map(|(tab, name, count)| {
            let label = if count > 0 {
                format!("{name} {count}")
            } else {
                name.to_string()
            };
            let tone = Signal::derive(move || {
                if showing.tab.get() == tab {
                    Tone::Secondary
                } else {
                    Tone::Quiet
                }
            });
            let choose = Callback::new(move |()| showing.tab.set(tab));
            view! { <Button label=label tone=tone size=Size::Small on_press=choose /> }
        })
        .collect_view()
    };

    view! {
        <section class="work" aria-label="Work">
            <Show when=move || !plan.with(Vec::is_empty)>
                <Plan steps=plan state=state />
            </Show>
            <div class="choice-row" role="group" aria-label="Kind of work">{tabs}</div>
            <div class="work__body">
                {move || match showing.tab.get() {
                    Tab::Changes => changes(store, id).into_any(),
                    Tab::Output => outputs(store, id).into_any(),
                    Tab::Files => files(store, id).into_any(),
                }}
            </div>
            {move || asking.get().map(|entry| view! { <Asking store=store id=id entry=entry /> })}
        </section>
    }
}

fn empty(text: &'static str) -> impl IntoView {
    view! { <p class="work__empty">{text}</p> }
}

fn changes(store: Store, id: u32) -> impl IntoView {
    let entries = move || {
        store.read(id, |s| {
            s.entries
                .iter()
                .filter_map(|e| match &e.kind {
                    Kind::Change {
                        file,
                        removed,
                        added,
                    } => Some((file.clone(), removed.clone(), added.clone())),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
    };
    move || {
        let all = entries();
        if all.is_empty() {
            empty("No changes to files yet.").into_any()
        } else {
            all.into_iter()
                .map(|(file, removed, added)| {
                    view! { <Change file=file removed=removed added=added /> }
                })
                .collect_view()
                .into_any()
        }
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
                    view! {
                        <figure class="output rimmed">
                            <figcaption>{title}</figcaption>
                            <pre>{output}</pre>
                        </figure>
                    }
                })
                .collect_view()
                .into_any()
        }
    }
}

fn files(store: Store, id: u32) -> impl IntoView {
    let all = Memo::new(move |_| store.read(id, |s| s.files.clone()));
    move || {
        let all = all.get();
        if all.is_empty() {
            empty("No files in this chat yet. Attach one to a message.").into_any()
        } else {
            view! {
                <div class="files">
                    {all
                        .into_iter()
                        .map(|file| view! { <Chip label=file icon=Glyph::File /> })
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
    let question = untrack(|| {
        store.read(id, |s| {
            s.request().map(|(_, r)| r.question).unwrap_or_default()
        })
    });
    let answer = move |answer| Callback::new(move |()| store.answer(id, entry, answer));

    view! {
        <div class="work__ask">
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
            </Panel>
        </div>
    }
}
