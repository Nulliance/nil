//! Messages between a person and bots: a bubble on each side, quotes, reactions,
//! the typing sign and the small centred lines between them. Looks are defined
//! in `bubble.css`.

use leptos::wasm_bindgen::JsCast;
use leptos::{ev, prelude::*};

use super::{
    motion::{phase_of, presence, Phase},
    thread::{ChunkStyle, TextStream},
    Avatar, Changing, Chip, Glyph, Icon, Look, Markdown,
};

fn has_markdown(text: &str) -> bool {
    text.contains("```")
        || text.contains("**")
        || text.contains("~~")
        || text.contains('`')
        || text.contains("](http")
        || text.lines().any(|l| {
            let t = l.trim_start();
            t.starts_with("- ")
                || t.starts_with("* ")
                || t.starts_with("# ")
                || t.starts_with("## ")
                || t.starts_with("### ")
                || t.starts_with("#### ")
                || t.starts_with("> ")
                || (t.starts_with('|') && t.contains("---"))
        })
}

/// One emoji on a message, with everyone who put it there.
#[derive(Clone, PartialEq)]
pub struct Reaction {
    pub emoji: String,
    pub who: String,
    pub count: usize,
    /// You are one of them, so pressing it takes yours off.
    pub yours: bool,
}

/// Who is speaking, where more than one could be.
#[derive(Clone)]
pub struct Speaker {
    pub name: String,
    pub look: Look,
}

/// The message being answered, shown above the answer.
#[component]
pub fn Quote(
    #[prop(into)] who: String,
    #[prop(into)] text: String,
    /// Leads back to the message.
    #[prop(optional)]
    on_press: Option<Callback<()>>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="quote"
            on:click=move |event: ev::MouseEvent| {
                event.stop_propagation();
                if let Some(on_press) = on_press {
                    on_press.run(());
                }
            }
        >
            <span class="quote__who">{who}</span>
            <span class="quote__text">{text}</span>
        </button>
    }
}

/// Splits text so that the names called out in it can be marked.
fn marked(text: &str, names: &[String]) -> Vec<(String, bool)> {
    if names.is_empty() {
        return vec![(text.to_string(), false)];
    }
    let calls: Vec<String> = names
        .iter()
        .map(String::as_str)
        .chain(["all", "everyone"])
        .map(|name| format!("@{}", name.to_ascii_lowercase()))
        .collect();
    let lower = text.to_ascii_lowercase();
    let mut parts = Vec::new();
    let (mut from, mut at) = (0, 0);
    while let Some(found) = lower[at..].find('@').map(|i| at + i) {
        match calls
            .iter()
            .find(|call| lower[found..].starts_with(call.as_str()))
        {
            Some(call) => {
                parts.push((text[from..found].to_string(), false));
                parts.push((text[found..found + call.len()].to_string(), true));
                from = found + call.len();
                at = from;
            }
            None => at = found + 1,
        }
    }
    parts.push((text[from..].to_string(), false));
    parts
}

/// The reactions pinned to a message. Each settles on, and lifts off again.
#[component]
fn Reactions(
    reactions: Signal<Vec<Reaction>>,
    on_react: Option<Callback<String>>,
) -> impl IntoView {
    let emojis = Memo::new(move |_| {
        reactions.with(|all| all.iter().map(|r| r.emoji.clone()).collect::<Vec<_>>())
    });
    let shown = presence(emojis, |_, _| false);
    view! {
        <div class="reactions" class=("is-held", move || shown.with(|all| !all.is_empty()))>
            <For each=move || shown.get() key=|(emoji, _)| emoji.clone() let:item>
                {pin(reactions, shown, item.0, on_react)}
            </For>
        </div>
    }
}

/// One emoji, with how many put it there.
fn pin(
    reactions: Signal<Vec<Reaction>>,
    shown: RwSignal<Vec<(String, Phase)>>,
    emoji: String,
    on_react: Option<Callback<String>>,
) -> impl IntoView {
    let phase = phase_of(shown, emoji.clone());
    // What it last said, which it goes on saying while it leaves
    let held = {
        let emoji = emoji.clone();
        Memo::new(move |last: Option<&Option<Reaction>>| {
            reactions
                .with(|all| all.iter().find(|r| r.emoji == emoji).cloned())
                .or_else(|| last.cloned().flatten())
        })
    };
    let yours = move || held.with(|r| r.as_ref().is_some_and(|r| r.yours));
    let told = move || {
        held.with(|r| {
            r.as_ref()
                .map(|r| format!("{} reacted {}", r.who, r.emoji))
                .unwrap_or_default()
        })
    };
    // A count is only worth saying above one, and fades out still saying it
    let count = Memo::new(move |last: Option<&String>| {
        match held.with(|r| r.as_ref().map_or(0, |r| r.count)) {
            0 | 1 => last.cloned().unwrap_or_default(),
            several => several.to_string(),
        }
    });
    let several = move || held.with(|r| r.as_ref().is_some_and(|r| r.count > 1));
    let pressed = emoji.clone();
    view! {
        <button
            type="button"
            class="reaction rimmed"
            class=("is-yours", yours)
            class=("is-arriving", move || phase.get() == Phase::Arriving)
            class=("is-leaving", move || phase.get() == Phase::Leaving)
            aria-pressed=move || yours().to_string()
            aria-hidden=move || (phase.get() == Phase::Leaving).then_some("true")
            aria-label=told
            title=told
            on:click=move |event: ev::MouseEvent| {
                event.stop_propagation();
                if let Some(on_react) = on_react {
                    on_react.run(pressed.clone());
                }
            }
        >
            <span class="reaction__emoji">{emoji}</span>
            <span class="reaction__count" class=("is-shown", several)>
                <Changing value=count />
            </span>
        </button>
    }
}

/// One message. What can change about it while it is on the page is a signal, so
/// that it changes where it stands.
#[component]
pub fn Bubble(
    #[prop(into)] text: Signal<String>,
    #[prop(optional)] files: Vec<String>,
    /// Yours sit to the right, a bot's to the left.
    #[prop(optional)]
    mine: bool,
    /// The last of a run from one side carries the tail.
    #[prop(into, optional)]
    last: Signal<bool>,
    /// The first of a run from one side.
    #[prop(into, optional)]
    first: Signal<bool>,
    /// Its place on the page, so that a quote can lead back to it.
    #[prop(into, optional)]
    anchor: String,
    /// Among several bots: who is speaking.
    #[prop(optional_no_strip)]
    speaker: Option<Speaker>,
    /// The look of the bot a message of yours is said to, whose color it takes.
    #[prop(optional_no_strip)]
    tint: Option<Signal<Look>>,
    /// Who said what this answers, and what that was.
    #[prop(into, optional)]
    quote: Signal<Option<(String, String)>>,
    /// Leads back to what is quoted.
    #[prop(optional_no_strip)]
    on_quote: Option<Callback<()>>,
    #[prop(into, optional)] edited: Signal<bool>,
    #[prop(into, optional)] reactions: Signal<Vec<Reaction>>,
    /// Names that are marked where the text calls them out.
    #[prop(optional)]
    mentions: Vec<String>,
    /// Asked for by a right click, or Enter, at these coordinates.
    #[prop(optional)]
    on_menu: Option<Callback<(i32, i32)>>,
    #[prop(optional)] on_react: Option<Callback<String>>,
) -> impl IntoView {
    let grouped = speaker.is_some() && !mine;
    let tint = tint.filter(|_| mine);
    let say = move || tint.map(|look| look.get().hex()).unwrap_or_default();
    let pale = move || tint.is_some_and(|look| look.get().is_pale());
    let said_by = match &speaker {
        _ if mine => "You: ".to_string(),
        Some(speaker) => format!("{}: ", speaker.name),
        None => "Bot: ".to_string(),
    };
    let speaker = speaker.filter(|_| grouped);
    let name = speaker.as_ref().map(|s| s.name.clone());
    let named = move || name.clone().filter(|_| first.get());
    let mentions = StoredValue::new(mentions);
    let wordless = Memo::new(move |_| text.with(String::is_empty));

    let on_contextmenu = move |event: ev::MouseEvent| {
        if let Some(on_menu) = on_menu {
            event.prevent_default();
            event.stop_propagation();
            on_menu.run((event.client_x(), event.client_y()));
        }
    };
    let on_keydown = move |event: ev::KeyboardEvent| {
        let Some(on_menu) = on_menu else { return };
        if event.key() != "Enter" {
            return;
        }
        let target = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        if let Some(target) = target.filter(|t| t.class_list().contains("msg__body")) {
            event.prevent_default();
            let place = target.get_bounding_client_rect();
            on_menu.run((place.left() as i32, place.bottom() as i32));
        }
    };

    view! {
        <div
            class="msg"
            id=(!anchor.is_empty()).then_some(anchor)
            class=("msg--mine", mine)
            class=("msg--last", move || last.get())
            class=("msg--grouped", grouped)
            class=("msg--tinted", tint.is_some())
            class=("msg--pale", pale)
            style:--say=say
        >
            <span class="visually-hidden">{said_by}</span>
            {move || {
                named().map(|name| view! { <span class="msg__who" aria-hidden="true">{name}</span> })
            }}
            <div class="msg__line">
                {speaker.map(|speaker| view! {
                    <span class="msg__face" class=("is-away", move || !last.get())>
                        <Avatar look=Signal::stored(speaker.look) />
                    </span>
                })}
                <div
                    class="msg__body"
                    tabindex=on_menu.map(|_| "0")
                    on:contextmenu=on_contextmenu
                    on:keydown=on_keydown
                >
                    {move || {
                        quote.get().map(|(who, text)| match on_quote {
                            Some(back) => {
                                view! { <Quote who=who text=text on_press=back /> }.into_any()
                            }
                            None => view! { <Quote who=who text=text /> }.into_any(),
                        })
                    }}
                    {(!files.is_empty()).then(|| view! {
                        <div class="msg__files">
                            {files
                                .into_iter()
                                .map(|name| view! { <Chip label=name icon=Glyph::File /> })
                                .collect_view()}
                        </div>
                    })}
                    <div class="msg__said">
                        <Reactions reactions=reactions on_react=on_react />
                        {move || {
                            (!wordless.get()).then(|| {
                                let raw = text.get();
                                if !mine && has_markdown(&raw) {
                                    view! {
                                        <div class="bubble bubble--md rimmed">
                                            <Markdown text=raw />
                                        </div>
                                    }
                                    .into_any()
                                } else {
                                    view! {
                                        <p class="bubble rimmed">
                                            <span class="bubble__words">
                                                {mentions
                                                    .with_value(|names| marked(&raw, names))
                                                    .into_iter()
                                                    .map(|(part, called)| {
                                                        if called {
                                                            view! { <span class="mention">{part}</span> }
                                                                .into_any()
                                                        } else {
                                                            part.into_any()
                                                        }
                                                    })
                                                    .collect_view()}
                                            </span>
                                        </p>
                                    }
                                    .into_any()
                                }
                            })
                        }}
                    </div>
                </div>
            </div>
            {move || edited.get().then(|| view! { <span class="msg__edited">"Edited"</span> })}
        </div>
    }
}

/// A live-streaming bot bubble with per-token blur-in animation.
#[component]
pub fn StreamingBubble(
    stream: TextStream,
    #[prop(optional_no_strip)] speaker: Option<Speaker>,
) -> impl IntoView {
    let grouped = speaker.is_some();
    let name = speaker.as_ref().map(|s| s.name.clone());
    let look = speaker.map(|s| s.look);

    view! {
        <div class="msg msg--first msg--last" class=("msg--grouped", grouped)>
            {name.map(|name| view! { <span class="msg__who">{name}</span> })}
            <div class="msg__line">
                {look.map(|look| view! {
                    <span class="msg__face">
                        <Avatar look=look state=super::State::Working />
                    </span>
                })}
                <div class="bubble bubble--md rimmed">
                    {move || {
                        if stream.is_streaming() {
                            view! {
                                <p class="reply__stream">
                                    <For each=move || stream.styled_chunks() key=|chunk| chunk.id let:chunk>
                                        {match chunk.style {
                                            ChunkStyle::Plain => {
                                                view! { <span class="reply__chunk">{chunk.text}</span> }.into_any()
                                            }
                                            ChunkStyle::Strong => {
                                                view! { <strong class="reply__chunk">{chunk.text}</strong> }.into_any()
                                            }
                                            ChunkStyle::Code => {
                                                view! { <code class="reply__chunk md__code">{chunk.text}</code> }.into_any()
                                            }
                                        }}
                                    </For>
                                </p>
                            }
                            .into_any()
                        } else {
                            view! { <Markdown text=stream.text() /> }.into_any()
                        }
                    }}
                </div>
            </div>
        </div>
    }
}

/// The sign that an answer is being written.
#[component]
pub fn Typing(
    #[prop(into)] name: Signal<String>,
    /// Among several bots, whose mark shows which is writing.
    #[prop(optional_no_strip)]
    look: Option<Signal<Look>>,
) -> impl IntoView {
    view! {
        <div class="msg msg--last" class=("msg--grouped", look.is_some())>
            <div class="msg__line">
                {look.map(|look| view! {
                    <span class="msg__face">
                        <Avatar look=look state=super::State::Working />
                    </span>
                })}
                <div
                    class="bubble bubble--typing rimmed"
                    role="status"
                    aria-label=move || format!("{} is typing", name.get())
                >
                    <i></i>
                    <i></i>
                    <i></i>
                </div>
            </div>
        </div>
    }
}

/// A quiet centred line: a time, or something that happened.
#[component]
pub fn Note(
    #[prop(into)] text: Signal<String>,
    #[prop(optional)] icon: Option<Glyph>,
    /// Makes the line a control that opens more about it.
    #[prop(optional)]
    on_press: Option<Callback<()>>,
) -> impl IntoView {
    let line = move || {
        view! {
            {icon.map(|glyph| view! { <Icon glyph=glyph /> })}
            <span class="note__text">{move || text.get()}</span>
        }
    };
    match on_press {
        Some(press) => view! {
            <button
                type="button"
                class="note note--press"
                on:click=move |event: ev::MouseEvent| {
                    event.stop_propagation();
                    press.run(());
                }
            >
                {line()}
            </button>
        }
        .into_any(),
        None => view! { <p class="note">{line()}</p> }.into_any(),
    }
}
