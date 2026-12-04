//! The composer: where the person tells the agent what to do.

use leptos::{ev, html, prelude::*};

use super::{
    light::follow_pointer, Button, Chip, EmojiPicker, Glyph, Kbd, Menu, ModelChoice, ModelPicker,
    Size, Tone,
};

/// What the person sent.
#[derive(Clone)]
pub struct Submission {
    pub text: String,
    pub files: Vec<String>,
}

/// How wide the emoji menu is, so that it can be set against its button.
const PICKER_WIDTH: i32 = 332;

/// Looks are defined in `composer.css`.
#[component]
pub fn Composer(
    /// True while the agent is working on the last submission.
    #[prop(into)]
    working: Signal<bool>,
    /// The model that will answer, and the others that could.
    model: ModelChoice,
    /// A short reading beside the model, such as where the work will happen.
    #[prop(into, optional)]
    detail: Signal<String>,
    #[prop(into, optional)] placeholder: Signal<String>,
    /// One line, as in a messaging app: emoji to hand, and no model choice or
    /// key hint.
    #[prop(optional)]
    compact: bool,
    /// The text being written, where something else needs to set it.
    #[prop(optional)]
    draft: Option<RwSignal<String>>,
    /// What the next message answers or changes: a heading and a line of it.
    #[prop(into, optional)]
    context: Signal<Option<(String, String)>>,
    /// Gives up the context.
    #[prop(optional)]
    on_dismiss: Option<Callback<()>>,
    /// Names that can be called out with `@`.
    #[prop(into, optional)]
    mentions: Signal<Vec<String>>,
    on_send: Callback<Submission>,
    on_stop: Callback<()>,
) -> impl IntoView {
    let draft = draft.unwrap_or_else(|| RwSignal::new(String::new()));
    // Names only for now. Reading file contents belongs to the agent core.
    let files = RwSignal::new(Vec::<String>::new());

    let input = NodeRef::<html::Textarea>::new();
    let picker = NodeRef::<html::Input>::new();
    let smile = NodeRef::<html::Span>::new();
    // Where the emoji menu is open
    let emoji_at = RwSignal::new(None::<(i32, i32)>);
    // The suggested name the keyboard is on, and whether they were waved away
    let marked = RwSignal::new(0usize);
    let waved = RwSignal::new(false);

    let empty =
        Memo::new(move |_| draft.with(|d| d.trim().is_empty()) && files.with(Vec::is_empty));

    let focus_input = move || {
        if let Some(el) = input.get_untracked() {
            let _ = el.focus();
        }
    };

    // Replying or editing starts with the keyboard in the box
    let heading = Memo::new(move |_| context.with(|c| c.as_ref().map(|c| c.0.clone())));
    Effect::new(move |_| {
        if heading.get().is_some() {
            request_animation_frame(move || {
                if let Some(el) = input.try_get_untracked().flatten() {
                    let _ = el.focus();
                }
            });
        }
    });

    // Names that finish the `@` being typed at the end of the draft
    let suggested = Memo::new(move |_| {
        let names = mentions.get();
        if names.is_empty() || waved.get() {
            return Vec::new();
        }
        draft.with(|draft| {
            let Some(at) = draft.rfind('@') else {
                return Vec::new();
            };
            let opens = at == 0 || draft[..at].ends_with(char::is_whitespace);
            let begun = draft[at + 1..].to_lowercase();
            if !opens || begun.contains(char::is_whitespace) {
                return Vec::new();
            }
            names
                .into_iter()
                .chain(["all".to_string()])
                .filter(|name| {
                    let name = name.to_lowercase();
                    name.starts_with(&begun) && name != begun
                })
                .collect::<Vec<_>>()
        })
    });
    let complete = move |name: String| {
        draft.update(|draft| {
            if let Some(at) = draft.rfind('@') {
                draft.truncate(at);
                draft.push('@');
                draft.push_str(&name);
                draft.push(' ');
            }
        });
        marked.set(0);
        focus_input();
    };

    // Puts an emoji where the caret is
    let insert = Callback::new(move |emoji: String| {
        emoji_at.set(None);
        let Some(el) = input.get_untracked() else {
            return;
        };
        let caret = el.selection_start().ok().flatten();
        let mut placed = 0;
        draft.update(|draft| {
            let mut units: Vec<u16> = draft.encode_utf16().collect();
            let at = caret.map_or(units.len(), |c| (c as usize).min(units.len()));
            let added: Vec<u16> = emoji.encode_utf16().collect();
            placed = (at + added.len()) as u32;
            units.splice(at..at, added);
            *draft = String::from_utf16_lossy(&units);
        });
        request_animation_frame(move || {
            if let Some(el) = input.try_get_untracked().flatten() {
                let _ = el.focus();
                let _ = el.set_selection_range(placed, placed);
            }
        });
    });
    let open_emoji = Callback::new(move |()| {
        if let Some(el) = smile.get_untracked() {
            let place = el.get_bounding_client_rect();
            emoji_at.set(Some((
                place.right() as i32 - PICKER_WIDTH,
                place.top() as i32 - 8,
            )));
        }
    });

    let submit = move || {
        if working.get_untracked() || empty.get_untracked() {
            return;
        }
        let submission = Submission {
            text: draft.get_untracked().trim().to_string(),
            files: files.get_untracked(),
        };
        draft.set(String::new());
        files.set(Vec::new());
        on_send.run(submission);
        focus_input();
    };

    let dismiss = Callback::new(move |()| {
        if let Some(on_dismiss) = on_dismiss {
            on_dismiss.run(());
        }
        focus_input();
    });

    let on_keydown = move |event: ev::KeyboardEvent| {
        let names = suggested.get_untracked();
        if !names.is_empty() {
            let count = names.len();
            match event.key().as_str() {
                "ArrowDown" => {
                    event.prevent_default();
                    marked.update(|m| *m = (*m + 1) % count);
                    return;
                }
                "ArrowUp" => {
                    event.prevent_default();
                    marked.update(|m| *m = (*m + count - 1) % count);
                    return;
                }
                "Enter" | "Tab" if !event.shift_key() => {
                    event.prevent_default();
                    complete(names[marked.get_untracked().min(count - 1)].clone());
                    return;
                }
                "Escape" => {
                    event.prevent_default();
                    event.stop_propagation();
                    waved.set(true);
                    return;
                }
                _ => {}
            }
        }
        match event.key().as_str() {
            // `is_composing` keeps Enter free for confirming IME input
            "Enter" if !event.shift_key() && !event.is_composing() => {
                event.prevent_default();
                submit();
            }
            "Escape" if context.with_untracked(Option::is_some) => {
                event.prevent_default();
                dismiss.run(());
            }
            "Escape" if working.get_untracked() => on_stop.run(()),
            _ => {}
        }
    };

    let attach = Callback::new(move |()| {
        if let Some(el) = picker.get_untracked() {
            el.click();
        }
    });

    let on_files_picked = move |_| {
        let Some(el) = picker.get_untracked() else {
            return;
        };
        if let Some(list) = el.files() {
            files.update(|names| {
                for file in (0..list.length()).filter_map(|i| list.get(i)) {
                    let name = file.name();
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
            });
        }
        // Reset so that picking the same file again still fires `change`
        el.set_value("");
        focus_input();
    };

    let send = Callback::new(move |()| submit());
    let stop = Callback::new(move |()| {
        on_stop.run(());
        focus_input();
    });

    view! {
        <div
            class="composer rimmed spotted"
            class=("composer--compact", compact)
            class:is-working=move || working.get()
            on:pointermove=follow_pointer
        >
            <span class="composer__strip" aria-hidden="true"></span>
            <Show when=move || !suggested.with(Vec::is_empty)>
                <div class="composer__mentions rimmed" role="listbox" aria-label="Mention">
                    {move || {
                        suggested
                            .get()
                            .into_iter()
                            .enumerate()
                            .map(|(index, name)| {
                                let chosen = name.clone();
                                view! {
                                    <button
                                        type="button"
                                        class="menu__item"
                                        class:is-marked=move || marked.get() == index
                                        role="option"
                                        aria-selected=move || (marked.get() == index).to_string()
                                        on:click=move |_| complete(chosen.clone())
                                    >
                                        {format!("@{name}")}
                                    </button>
                                }
                            })
                            .collect_view()
                    }}
                </div>
            </Show>
            <Show when=move || context.with(Option::is_some)>
                <div class="composer__context">
                    <div class="composer__quoted">
                        <span class="quote__who">
                            {move || context.get().map(|c| c.0).unwrap_or_default()}
                        </span>
                        <span class="composer__line">
                            {move || context.get().map(|c| c.1).unwrap_or_default()}
                        </span>
                    </div>
                    <Button
                        label="Cancel"
                        tone=Tone::Quiet
                        size=Size::Small
                        icon=Glyph::Close
                        icon_only=true
                        on_press=dismiss
                    />
                </div>
            </Show>
            <Show when=move || !files.with(Vec::is_empty)>
                <ul class="composer__files" aria-label="Attached files">
                    <For each=move || files.get() key=|name| name.clone() let:name>
                        <li>
                            <Chip
                                label=name.clone()
                                icon=Glyph::File
                                on_remove=Callback::new(move |()| {
                                    files.update(|names| names.retain(|n| *n != name));
                                    focus_input();
                                })
                            />
                        </li>
                    </For>
                </ul>
            </Show>

            // The hidden copy of the text sizes the box, so it grows with it
            <div class="composer__grow" data-value=move || draft.get()>
                <textarea
                    class="composer__input"
                    node_ref=input
                    rows="1"
                    aria-label="Message"
                    placeholder=move || {
                        let own = placeholder.get();
                        if own.is_empty() {
                            "Ask a question, or describe some work".to_string()
                        } else {
                            own
                        }
                    }
                    prop:value=move || draft.get()
                    on:input=move |event| {
                        waved.set(false);
                        marked.set(0);
                        draft.set(event_target_value(&event));
                    }
                    on:keydown=on_keydown
                ></textarea>
            </div>

            <div class="composer__bar">
                <input type="file" multiple hidden node_ref=picker on:change=on_files_picked />
                <span class="composer__attach">
                    <Button
                        label="Attach files"
                        tone=Tone::Quiet
                        icon=Glyph::Attach
                        icon_only=true
                        on_press=attach
                    />
                </span>
                {(!compact).then(|| view! {
                    <ModelPicker choice=model on_close=Callback::new(move |()| focus_input()) />
                })}
                <span class="composer__detail">{move || detail.get()}</span>
                <span class="composer__hint">
                    {move || {
                        if working.get() {
                            view! { <Kbd>"Esc"</Kbd>" to stop" }.into_any()
                        } else {
                            view! { <Kbd>"Enter"</Kbd>" to send" }.into_any()
                        }
                    }}
                </span>
                {compact.then(|| view! {
                    <span class="composer__emoji" node_ref=smile>
                        <Button
                            label="Emoji"
                            tone=Tone::Quiet
                            icon=Glyph::Smile
                            icon_only=true
                            on_press=open_emoji
                        />
                    </span>
                })}
                <span class="composer__send">
                    <Show
                        when=move || working.get()
                        fallback=move || view! {
                            <Button
                                label="Send"
                                tone=Tone::Primary
                                icon=Glyph::Send
                                icon_only=compact
                                disabled=empty
                                on_press=send
                            />
                        }
                    >
                        <Button label="Stop" tone=Tone::Working icon=Glyph::Stop on_press=stop />
                    </Show>
                </span>
            </div>
            {move || {
                emoji_at
                    .get()
                    .map(|at| view! {
                        <Menu
                            at=at
                            label="Emoji"
                            rising=true
                            on_close=Callback::new(move |()| {
                                emoji_at.set(None);
                                focus_input();
                            })
                        >
                            <EmojiPicker on_pick=insert />
                        </Menu>
                    })
            }}
        </div>
    }
}
