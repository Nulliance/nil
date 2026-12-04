//! A conversation with a bot or a group of them, messaged the way a person is:
//! bubbles on both sides, replies, reactions, receipts, and whatever they do or
//! ask as cards between.

use leptos::{html, prelude::*};

use super::{
    memory::Remembered,
    message_menu::{anchor, reveal, MessageMenu, Picked},
    store::{Answer, Entry, Kind, Pinned, Store},
};
use crate::components::{
    glide, phase_of, presence, Bubble, Button, Change, Changing, Composer, Note, Panel, Phase,
    Reaction, Size, Speaker, State, Steps, Submission, Tone, Typing,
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
}

/// Two readings of an entry are the same if nothing has changed it or its place.
impl PartialEq for Line {
    fn eq(&self, other: &Self) -> bool {
        let of = |l: &Line| (l.entry.id, l.entry.revision, l.first, l.last, l.receipt);
        of(self) == of(other)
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
    fn new() -> Self {
        Self {
            draft: RwSignal::new(String::new()),
            replying: RwSignal::new(None),
            editing: RwSignal::new(None),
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
pub fn Conversation(store: Store, session: u32) -> impl IntoView {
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

    let writing = Drafting::new();
    let reply = Callback::new(move |entry: u32| {
        writing.clear();
        writing.replying.set(Some(entry));
    });
    let edit = Callback::new(move |entry: u32| {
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
        let editing = writing
            .editing
            .get_untracked()
            .filter(|&entry| untrack(|| store.words(session, entry)).is_some());
        writing.editing.set(None);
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
    let close = Callback::new(move |()| writing.menu.set(None));

    // What the thread holds, in order, the sign of writing or of trouble last
    let all = Memo::new(move |_| store.read(session, |s| lines(&s.entries)));
    let items = Memo::new(move |_| {
        let mut items: Vec<Item> = all.with(|lines| lines.iter().map(|l| item(&l.entry)).collect());
        if working.get() {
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
            Item::Entry { .. } => draw(store, session, grouped, writing, all, wanted),
            Item::Typing(bot) => {
                let name = Signal::derive(move || store.bot_name(bot));
                let look = grouped.then(|| Signal::derive(move || store.look(bot)));
                view! { <Typing name=name look=look /> }.into_any()
            }
            Item::Fault => {
                let why = Memo::new(move |last: Option<&String>| {
                    store
                        .read(session, |s| s.fault.map(str::to_string))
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

    // Keeps the newest message in view. A reaction further up moves nothing
    let scroll = NodeRef::<html::Div>::new();
    let newest = Memo::new(move |_| {
        store.read(session, |s| {
            (s.entries.len(), s.entries.last().map(|e| e.id), s.typing)
        })
    });
    Effect::new(move |_| {
        newest.track();
        working.track();
        request_animation_frame(move || {
            // The view may be gone by now
            if let Some(el) = scroll.try_get_untracked().flatten() {
                // The scroller is reversed in `app.css`, so zero is the newest
                el.set_scroll_top(0);
            }
        });
    });

    view! {
        <section class="talk" aria-label="Conversation">
            <div class="thread thread--messages" node_ref=scroll>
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
                <Composer
                    compact=true
                    working=Signal::stored(false)
                    model=store.model_choice(bot)
                    placeholder=Signal::derive(move || format!("Message {}", name.get()))
                    draft=writing.draft
                    context=context
                    on_dismiss=dismiss
                    mentions=mentions
                    on_send=send
                    on_stop=Callback::new(|()| {})
                />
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
        reply_by: entry.from.filter(|_| matches!(entry.kind, Kind::Reply(_))),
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
    let time = start.entry.at.map(|at| {
        let at = if at == "Now" { "Today" } else { at };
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
        kind => {
            // A card stays put while what it shows changes, so that it can grow
            let carded = matches!(kind, Kind::Steps(_) | Kind::Change { .. })
                || matches!(kind, Kind::Ask(request) if request.answer.is_none());
            let shown = move || card(store, session, grouped, line.get().entry);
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
fn card(store: Store, session: u32, grouped: bool, entry: Entry) -> AnyView {
    let id = entry.id;
    let from = entry.from;
    match entry.kind {
        Kind::Said { .. } | Kind::Reply(_) | Kind::Streaming(_) | Kind::Plan(_) => ().into_any(),
        Kind::Steps(steps) => view! { <Steps steps=steps /> }.into_any(),
        Kind::Change {
            file,
            removed,
            added,
        } => view! { <Change file=file removed=removed added=added /> }.into_any(),
        Kind::Ask(request) => match request.answer {
            None => {
                let answer =
                    move |answer| Callback::new(move |()| store.answer(session, id, answer));
                let question = request.question;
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
        Kind::Remembered(fact) => view! { <Remembered store=store fact=fact /> }.into_any(),
    }
}
