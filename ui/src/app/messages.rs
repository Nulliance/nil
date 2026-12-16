//! A conversation with a bot or a group of them, messaged the way a person is:
//! bubbles on both sides, replies, reactions, receipts, and whatever they do or
//! ask as cards between.

use leptos::{html, prelude::*};

use super::{
    cards::ProviderNotice,
    memory::Remembered,
    message_menu::{anchor, reveal, MessageMenu, Picked},
    store::{acts, folded, Answer, Entry, Kind, Pinned, Store},
    Frame,
};
use crate::components::{
    glide, phase_of, presence, Activity, Bubble, Button, Change, Changing, Composer, Glyph, Note,
    Panel, Phase, Reaction, Size, SlashCommand, Speaker, State, Status, Steps, StreamingBubble,
    Submission, Tone, Typing,
};

/// An entry, with what its neighbours say about how to draw it.
#[derive(Clone)]
struct Line {
    entry: Entry,
    /// The first and last of a run of messages from one speaker.
    first: bool,
    last: bool,
    /// The newest thing you said, which says whether it was read.
    receipt: bool,
    /// The activity this entry shows: itself, and what follows it with nothing
    /// said between. Empty for anything else.
    run: Vec<Entry>,
    /// Shown by an earlier entry's run, so not drawn on its own.
    folded: bool,
}

/// Which entries a run holds, and how far each has changed.
fn run_key(run: &[Entry]) -> Vec<(u32, u32)> {
    run.iter().map(|e| (e.id, e.revision)).collect()
}

/// Two readings of an entry are the same if nothing has changed it or its place.
/// Zero-allocation comparison (avoids building temporary `Vec<(u32, u32)>` per line).
impl PartialEq for Line {
    fn eq(&self, other: &Self) -> bool {
        let of = |l: &Line| {
            (
                l.entry.id,
                l.entry.revision,
                l.first,
                l.last,
                l.receipt,
                l.folded,
            )
        };
        of(self) == of(other)
            && self.run.len() == other.run.len()
            && self
                .run
                .iter()
                .zip(other.run.iter())
                .all(|(a, b)| a.id == b.id && a.revision == b.revision)
    }
}

/// Who a message is from, for entries that are messages: you, or a bot.
fn speaker(entry: &Entry) -> Option<(bool, Option<u32>)> {
    match entry.kind {
        Kind::Said { .. } => Some((true, None)),
        Kind::Reply(_) => Some((false, entry.from)),
        _ => None,
    }
}

fn lines(entries: &[Entry]) -> Vec<Line> {
    let newest_said = entries
        .iter()
        .rposition(|e| matches!(e.kind, Kind::Said { .. }));
    let mut runs = std::collections::HashMap::new();
    let mut inside = std::collections::HashSet::new();
    for run in folded(entries) {
        if matches!(run[0].kind, Kind::Steps(_) | Kind::Thinking(_)) {
            inside.extend(run.iter().skip(1).map(|e| e.id));
            runs.insert(run[0].id, run);
        }
    }
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let who = speaker(entry);
            let before = index.checked_sub(1).and_then(|i| entries.get(i));
            let first = who.is_some()
                && (entry.at.is_some() || before.is_none_or(|before| speaker(before) != who));
            let last = who.is_some()
                && entries
                    .get(index + 1)
                    .is_none_or(|next| next.at.is_some() || speaker(next) != who);
            Line {
                entry: entry.clone(),
                first,
                last,
                receipt: Some(index) == newest_said,
                run: runs.remove(&entry.id).unwrap_or_default(),
                folded: inside.contains(&entry.id),
            }
        })
        .collect()
}

/// What is being written, and what it is about.
#[derive(Clone, Copy)]
struct Drafting {
    draft: RwSignal<String>,
    replying: RwSignal<Option<u32>>,
    editing: RwSignal<Option<u32>>,
    menu: RwSignal<Option<Picked>>,
}

impl Drafting {
    fn new(buffer: super::drafts::Draft) -> Self {
        Self {
            draft: buffer.text,
            replying: buffer.replying,
            editing: buffer.editing,
            menu: RwSignal::new(None),
        }
    }

    /// Goes back to writing something new.
    fn clear(&self) {
        if self.editing.get_untracked().is_some() {
            self.editing.set(None);
            self.draft.set(String::new());
        }
        self.replying.set(None);
    }
}

/// The conversation of a bot, or of a group.
#[component]
pub fn Conversation(
    store: Store,
    frame: Frame,
    session: u32,
    #[prop(optional)] on_inspect_subagent: Option<Callback<()>>,
) -> impl IntoView {
    let bot = untrack(|| store.read(session, |s| s.bot));
    let grouped = bot.is_none();
    let name = Signal::derive(move || match bot {
        Some(bot) => store.bot_name(bot),
        None => store.group_name(session),
    });
    let working = Memo::new(move |_| store.read(session, |s| s.state()) == State::Working);
    let faulted = Memo::new(move |_| store.read(session, |s| s.fault.is_some()));
    let empty = Memo::new(move |_| store.read(session, |s| s.entries.is_empty()));
    // In a group, whoever is writing or at work
    let writer = Memo::new(move |_| {
        store
            .read(session, |s| s.typing.or(s.bot))
            .or_else(|| store.members(session).first().copied())
    });
    let mentions = Signal::derive(move || {
        if grouped {
            store
                .members(session)
                .into_iter()
                .map(|bot| store.bot_name(bot))
                .collect()
        } else {
            Vec::new()
        }
    });

    let buffer = frame.drafts.for_session(session);
    let writing = Drafting::new(buffer);
    let reply = Callback::new(move |entry: u32| {
        if writing.editing.get_untracked().is_some() {
            store.toast("Save or cancel your edit before replying.", false);
            return;
        }
        writing.replying.set(Some(entry));
    });
    let edit = Callback::new(move |entry: u32| {
        if buffer.occupied() {
            store.toast("Finish your draft before editing another message.", false);
            return;
        }
        let said = untrack(|| {
            store.read(session, |s| match s.entry(entry).map(|e| &e.kind) {
                Some(Kind::Said { text, .. }) => Some(text.clone()),
                _ => None,
            })
        });
        if let Some(said) = said {
            writing.clear();
            writing.editing.set(Some(entry));
            writing.draft.set(said);
        }
    });
    let context = Signal::derive(move || {
        if let Some(entry) = writing.editing.get() {
            return store
                .words(session, entry)
                .map(|(_, text)| ("Editing".to_string(), text));
        }
        writing.replying.get().and_then(|entry| {
            store
                .words(session, entry)
                .map(|(who, text)| (format!("Replying to {who}"), text))
        })
    });
    let dismiss = Callback::new(move |()| writing.clear());

    let send = Callback::new(move |submission: Submission| {
        let editing = writing.editing.get_untracked();
        writing.editing.set(None);
        if editing.is_some_and(|entry| untrack(|| store.words(session, entry)).is_none()) {
            writing.draft.set(submission.text);
            store.toast("The original message is gone. Your edit is now a draft.", true);
            return;
        }
        match editing {
            Some(entry) => store.rewrite(session, entry, submission.text),
            None => {
                let to = writing.replying.get_untracked();
                writing.replying.set(None);
                store.message(session, submission, to);
            }
        }
    });
    let retry = Callback::new(move |()| store.retry(session));
    let stop = Callback::new(move |()| store.stop(session));
    let regenerate = Callback::new(move |entry: u32| store.regenerate(session, entry));
    let close = Callback::new(move |()| writing.menu.set(None));
    let bot_commands = Signal::stored(vec![
        SlashCommand {
            name: "compact",
            description: "Checkpoint context (keeps full scrollback searchable)",
        },
        SlashCommand {
            name: "stop",
            description: "Stop the active response",
        },
    ]);
    let on_command = Callback::new(move |cmd: &'static str| match cmd {
        "compact" => store.compact_session(session),
        "stop" => store.stop(session),
        _ => {}
    });

    // What the thread holds, in order, the sign of writing or of trouble last
    let all = Memo::new(move |_| store.read(session, |s| lines(&s.entries)));
    let items = Memo::new(move |_| {
        let mut items: Vec<Item> = all.with(|lines| {
            lines
                .iter()
                .filter(|l| !l.folded)
                .map(|l| item(&l.entry))
                .collect()
        });
        let has_live_stream = all.with(|lines| {
            lines.iter().any(|l| match l.entry.kind {
                Kind::Streaming(s) => s.is_streaming_untracked(),
                _ => false,
            })
        });
        if working.get() && !has_live_stream {
            items.extend(writer.get().map(Item::Typing));
        } else if faulted.get() {
            items.push(Item::Fault);
        }
        items
    });
    let shown = presence(items, grows_from);
    let place = move |wanted: Item| {
        let phase = phase_of(shown, wanted);
        let held = match wanted {
            Item::Entry { .. } => draw(
                store,
                session,
                grouped,
                writing,
                all,
                wanted,
                on_inspect_subagent,
            ),
            Item::Typing(bot) => {
                let name = Signal::derive(move || store.bot_name(bot));
                let look = grouped.then(|| Signal::derive(move || store.look(bot)));
                view! { <Typing name=name look=look /> }.into_any()
            }
            Item::Fault => {
                let why = Memo::new(move |last: Option<&String>| {
                    store
                        .read(session, |s| s.fault.clone())
                        .or_else(|| last.cloned())
                        .unwrap_or_default()
                });
                view! {
                    <div class="message-card">
                        <Panel
                            title="Not answering"
                            fault=true
                            footer=move || view! {
                                <Button label="Try again" size=Size::Small on_press=retry />
                            }
                        >
                            <p>{move || why.get()}</p>
                        </Panel>
                    </div>
                }
                .into_any()
            }
        };
        view! {
            <div
                class="line"
                class=("is-arriving", move || phase.get() == Phase::Arriving)
                class=("is-replacing", move || phase.get() == Phase::Replacing)
                class=("is-leaving", move || phase.get() == Phase::Leaving)
                aria-hidden=move || (phase.get() == Phase::Leaving).then_some("true")
            >
                {held}
            </div>
        }
    };

    // Whatever changes in the thread, what is in it is carried to its new place
    let column = NodeRef::<html::Div>::new();
    glide(column);

    // Keeps the newest message in view unless the user scrolled up to read earlier messages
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
    let newest = Memo::new(move |_| {
        store.read(session, |s| {
            (s.entries.len(), s.entries.last().map(|e| e.id), s.typing)
        })
    });
    Effect::new(move |_| {
        newest.track();
        working.track();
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

    let bg_queue = Memo::new(move |_| store.read(session, |s| s.background_queue.clone()));

    view! {
        <section class="talk" aria-label="Conversation">
            <div class="thread thread--messages" node_ref=scroll on:scroll=on_scroll>
                <div class="thread__column thread__column--messages" node_ref=column aria-live="polite">
                    <Show when=move || empty.get()>
                        <Note text=Signal::derive(move || {
                            if grouped {
                                "Say hello. Call a bot with @, or everyone with @all.".to_string()
                            } else {
                                format!("Say hello, or tell {} what the job involves.", name.get())
                            }
                        }) />
                    </Show>
                    <For each=move || shown.get() key=|(item, _)| *item let:held>
                        {place(held.0)}
                    </For>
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
                <div class="composer-stack">
                    <Show when=move || !bg_queue.with(Vec::is_empty)>
                        <ul class="queue-tray rimmed" aria-label="Queued background tasks">
                            <For each=move || bg_queue.get() key=|task| task.id let:task>
                                {
                                    let tid = task.id;
                                    let dismiss_task = Callback::new(move |()| {
                                        store.dismiss_background_task(session, tid);
                                    });
                                    view! {
                                        <li class="queue-item">
                                            <div class="queue-item__body">
                                                <span class="queue-item__tag">"Waiting behind you"</span>
                                                <span class="queue-item__text">{task.label}</span>
                                            </div>
                                            <div class="queue-item__actions">
                                                <Button
                                                    label="Dismiss"
                                                    tone=Tone::Quiet
                                                    size=Size::Small
                                                    icon=Glyph::Close
                                                    icon_only=true
                                                    on_press=dismiss_task
                                                />
                                            </div>
                                        </li>
                                    }
                                }
                            </For>
                        </ul>
                    </Show>
                    {bot.map(|bot_id| view! {
                        <ProviderNotice
                            store=store
                            frame=frame
                            model=Signal::derive(move || store.access(Some(bot_id)).model.get())
                        />
                    })}
                    <Composer
                        compact=true
                        working=Signal::stored(false)
                        stop_when=Signal::derive(move || working.get())
                        model=store.model_choice(bot)
                        placeholder=Signal::derive(move || {
                            if working.get() {
                                format!("Message {} to interrupt or redirect…", name.get())
                            } else {
                                format!("Message {}", name.get())
                            }
                        })
                        draft=writing.draft
                        attachments=buffer.attachments
                        editing=Signal::derive(move || writing.editing.get().is_some())
                        active=Signal::derive(move || match bot {
                            Some(id) => frame.view.get() == super::View::Bot && store.current_bot.get() == id,
                            None => frame.view.get() == super::View::Group && store.current_group.get() == session,
                        })
                        context=context
                        commands=bot_commands
                        on_command=on_command
                        send_on_enter=store.send_on_enter()
                        on_dismiss=dismiss
                        mentions=mentions
                        on_send=send
                        on_stop=stop
                    />
                </div>
            </div>
            {move || {
                writing.menu.get().map(|picked| view! {
                    <MessageMenu
                        store=store
                        session=session
                        picked=picked
                        reacting=true
                        on_reply=reply
                        on_edit=edit
                        on_regenerate=regenerate
                        deleting=true
                        on_close=close
                    />
                })
            }}
        </section>
    }
}

/// Gathers the reactions on a message, one for each emoji.
fn tally(store: Store, pinned: &[Pinned]) -> Vec<Reaction> {
    let mut all: Vec<(String, Vec<String>, bool)> = Vec::new();
    for reaction in pinned {
        let who = match reaction.by {
            Some(bot) => untrack(|| store.bot_name(bot)),
            None => "You".to_string(),
        };
        let yours = reaction.by.is_none();
        match all.iter_mut().find(|(emoji, ..)| *emoji == reaction.emoji) {
            Some((_, names, mine)) => {
                names.push(who);
                *mine |= yours;
            }
            None => all.push((reaction.emoji.clone(), vec![who], yours)),
        }
    }
    all.into_iter()
        .map(|(emoji, names, yours)| Reaction {
            emoji,
            count: names.len(),
            who: names.join(", "),
            yours,
        })
        .collect()
}

/// One thing in the thread. Whatever stands for something is kept while it
/// stands, so that it can change, arrive and leave without being drawn afresh.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Item {
    Entry {
        id: u32,
        /// A request that has been answered is a new thing in the old one's place.
        answered: bool,
        /// The bot whose words these are, where they are a bot's.
        reply_by: Option<u32>,
    },
    Typing(u32),
    Fault,
}

fn item(entry: &Entry) -> Item {
    Item::Entry {
        id: entry.id,
        answered: matches!(&entry.kind, Kind::Ask(request) if request.answer.is_some()),
        reply_by: entry
            .from
            .filter(|_| matches!(entry.kind, Kind::Reply(_) | Kind::Streaming(_))),
    }
}

/// The words a bot was writing take the place of the sign that it was writing.
fn grows_from(gone: &Item, new: &Item) -> bool {
    matches!(
        (gone, new),
        (Item::Typing(writer), Item::Entry { reply_by: Some(by), .. }) if writer == by
    )
}

fn find(lines: &[Line], wanted: Item) -> Option<Line> {
    lines.iter().find(|l| item(&l.entry) == wanted).cloned()
}

/// What an entry looks like in the thread, following it as it changes.
fn draw(
    store: Store,
    session: u32,
    grouped: bool,
    writing: Drafting,
    all: Memo<Vec<Line>>,
    wanted: Item,
    on_inspect_subagent: Option<Callback<()>>,
) -> AnyView {
    let Some(start) = all.with_untracked(|lines| find(lines, wanted)) else {
        return ().into_any();
    };
    // Once it has gone from the conversation it stays as it was while it leaves
    let line = {
        let start = start.clone();
        Memo::new(move |last: Option<&Line>| {
            all.with(|lines| find(lines, wanted))
                .unwrap_or_else(|| last.unwrap_or(&start).clone())
        })
    };
    let time = start.entry.at.clone().map(|at| {
        let at = if at == "Now" { "Today".to_string() } else { at };
        view! { <Note text=at /> }
    });
    let body = match &start.entry.kind {
        Kind::Said { .. } => {
            let shown = move || line.with(|l| l.receipt);
            let reading = Signal::derive(move || {
                if line.with(|l| l.entry.read) {
                    "Read".to_string()
                } else {
                    "Delivered".to_string()
                }
            });
            view! {
                {message(store, session, grouped, writing, line, true)}
                <p
                    class="receipt"
                    class=("is-shown", shown)
                    aria-hidden=move || (!shown()).then_some("true")
                >
                    <Changing value=reading />
                </p>
            }
            .into_any()
        }
        Kind::Reply(_) => message(store, session, grouped, writing, line, false).into_any(),
        Kind::Streaming(stream) => {
            let stream = *stream;
            let speaker = start.entry.from.filter(|_| grouped).map(|bot| {
                untrack(|| Speaker {
                    name: store.bot_name(bot),
                    look: store.look(bot),
                })
            });
            view! { <StreamingBubble stream=stream speaker=speaker /> }.into_any()
        }
        Kind::Thinking(_) | Kind::Steps(_) => {
            // Drawn again only when its run changes, which is when it grows
            let run = Memo::new(move |_| line.with(|l| run_key(&l.run)));
            view! {
                <div class="message-card">
                    {move || {
                        run.track();
                        let run = line.with_untracked(|l| l.run.clone());
                        view! { <Activity acts=acts(&run) entry=run.first().map(|e| e.id) /> }
                    }}
                </div>
            }
            .into_any()
        }
        kind => {
            // A card stays put while what it shows changes, so that it can grow
            let carded = matches!(kind, Kind::Steps(_) | Kind::Change { .. })
                || matches!(kind, Kind::Ask(request) if request.answer.is_none());
            let shown = move || {
                card(
                    store,
                    session,
                    grouped,
                    line.get().entry,
                    on_inspect_subagent,
                )
            };
            if carded {
                view! { <div class="message-card">{shown}</div> }.into_any()
            } else {
                shown.into_any()
            }
        }
    };

    view! {
        {time}
        {body}
    }
    .into_any()
}

/// Something you or a bot said.
fn message(
    store: Store,
    session: u32,
    grouped: bool,
    writing: Drafting,
    line: Memo<Line>,
    mine: bool,
) -> impl IntoView {
    let entry = line.with_untracked(|l| l.entry.clone());
    let id = entry.id;
    let files = match &entry.kind {
        Kind::Said { files, .. } => files.clone(),
        _ => Vec::new(),
    };
    let text = Memo::new(move |_| {
        line.with(|l| match &l.entry.kind {
            Kind::Said { text, .. } | Kind::Reply(text) => text.clone(),
            _ => String::new(),
        })
    });
    let speaker = entry.from.filter(|_| grouped && !mine).map(|bot| {
        untrack(|| Speaker {
            name: store.bot_name(bot),
            look: store.look(bot),
        })
    });
    let tint = entry
        .from
        .filter(|_| mine)
        .map(|bot| Signal::derive(move || store.look(bot)));
    // Read again whenever the line changes, as it does when what it quotes does
    let quote = Memo::new(move |_| {
        line.with(|l| l.entry.reply_to).map(|to| {
            untrack(|| store.words(session, to))
                .unwrap_or_else(|| (String::new(), "Message deleted".to_string()))
        })
    });
    let back = entry
        .reply_to
        .map(|to| Callback::new(move |()| reveal(session, to)));
    let mentions = if grouped {
        untrack(|| {
            store
                .members(session)
                .into_iter()
                .map(|bot| store.bot_name(bot))
                .collect()
        })
    } else {
        Vec::new()
    };
    let first = Memo::new(move |_| line.with(|l| l.first));
    let last = Memo::new(move |_| line.with(|l| l.last));
    let edited = Memo::new(move |_| line.with(|l| l.entry.edited));
    let reactions = Memo::new(move |_| line.with(|l| tally(store, &l.entry.reactions)));
    let open = Callback::new(move |at| writing.menu.set(Some(Picked::new(id, at))));
    let react = Callback::new(move |emoji: String| store.react(session, id, &emoji));
    view! {
        <Bubble
            text=text
            files=files
            mine=mine
            first=first
            last=last
            anchor=anchor(session, id)
            speaker=speaker
            tint=tint
            quote=quote
            on_quote=back
            edited=edited
            reactions=reactions
            mentions=mentions
            on_menu=open
            on_react=react
        />
    }
}

/// Whatever happens between messages: work, requests, and notes of events.
fn card(
    store: Store,
    session: u32,
    grouped: bool,
    entry: Entry,
    on_inspect_subagent: Option<Callback<()>>,
) -> AnyView {
    let id = entry.id;
    let from = entry.from;
    match entry.kind {
        Kind::Said { .. }
        | Kind::Reply(_)
        | Kind::Thinking(_)
        | Kind::Streaming(_)
        | Kind::Plan(_) => ().into_any(),
        Kind::Steps(steps) => view! { <Steps steps=steps entry=Some(id) /> }.into_any(),
        Kind::Change {
            file,
            removed,
            added,
            reverted,
        } => {
            let revert = Callback::new(move |()| store.revert_change(session, id));
            view! {
                <Change
                    file=file
                    removed=removed
                    added=added
                    reverted=reverted
                    on_revert=revert
                />
            }
            .into_any()
        }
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
                    {on_inspect_subagent.map(|inspect| view! {
                        <Button
                            label="Inspect"
                            size=Size::Small
                            icon=Glyph::Bot
                            on_press=inspect
                        />
                    })}
                </div>
            }
            .into_any()
        }
        Kind::Ask(request) => match request.answer {
            None => {
                let answer =
                    move |answer| Callback::new(move |()| store.answer(session, id, answer));
                let question = request.question;
                let command = request.command;
                let asker = from
                    .filter(|_| grouped)
                    .map(|bot| untrack(|| format!("{} is asking", store.bot_name(bot))))
                    .unwrap_or_default();
                view! {
                    <Panel
                        title="Permission needed"
                        subtitle=asker
                        waiting=true
                        footer=move || view! {
                            <Button label="Not now" tone=Tone::Quiet size=Size::Small on_press=answer(Answer::Declined) />
                            <Button label="Always allow" size=Size::Small on_press=answer(Answer::Always) />
                            <Button label="Allow once" tone=Tone::Primary size=Size::Small on_press=answer(Answer::Allowed) />
                        }
                    >
                        <p>{question}</p>
                        {command.map(|cmd| view! { <pre class="ask-cmd">{cmd}</pre> })}
                    </Panel>
                }
                .into_any()
            }
            Some(answer) => {
                let text = match answer {
                    Answer::Allowed => "You allowed this once",
                    Answer::Always => "You allowed this from now on",
                    Answer::Declined => "You declined this",
                };
                view! { <Note text=text /> }.into_any()
            }
        },
        Kind::Handoff { from: giver } => {
            let text = untrack(|| match from {
                Some(taker) => format!(
                    "{} handed work to {}",
                    store.bot_name(giver),
                    store.bot_name(taker)
                ),
                None => format!("{} handed work on", store.bot_name(giver)),
            });
            view! { <Note text=text /> }.into_any()
        }
        Kind::Routine(name) => view! { <Note text=format!("Schedule · {name}") /> }.into_any(),
        Kind::Note(text) => {
            let shown = if text.starts_with("Compacted summary:") {
                "Earlier context compacted · full history searchable".to_string()
            } else {
                text
            };
            view! { <Note text=shown /> }.into_any()
        }
        Kind::Remembered(fact) => view! { <Remembered store=store fact=fact /> }.into_any(),
    }
}
