//! The composer: where the person tells the agent what to do.

use leptos::{
    ev, html,
    leptos_dom::helpers::WindowListenerHandle,
    prelude::*,
    wasm_bindgen::{JsCast, JsValue},
};
use web_sys::js_sys::{Array, Reflect};

use crate::{
    backend::{self, BusySendMode},
    voice::{self, Recorder},
};

use super::{
    is_image, light::follow_pointer, Button, Chip, EmojiPicker, Glyph, MarkdownLine, Menu,
    ModelChoice, Picture, ModelPicker,
    Size, Tone,
};

/// What the person sent.
#[derive(Clone)]
pub struct Submission {
    pub text: String,
    pub files: Vec<String>,
}

/// File state is bound to the same draft as the text. Background imports use
/// the Arc handles so they can finish even if the original view is evicted.
#[derive(Clone, Copy, Default)]
pub struct Attachments {
    pub files: RwSignal<Vec<String>>,
    pub pending: RwSignal<usize>,
    pub failed: RwSignal<bool>,
}

fn append_paths(existing: &mut Vec<String>, paths: Vec<String>) {
    for path in paths {
        if !path.trim().is_empty() && !existing.contains(&path) {
            existing.push(path);
        }
    }
}

/// A slash command offered when typing `/` at the start of the composer.
#[derive(Clone, PartialEq, Eq)]
pub struct SlashCommand {
    pub name: &'static str,
    pub description: &'static str,
}

/// Where speaking into the composer stands.
#[derive(Clone, PartialEq)]
enum Voice {
    Idle,
    /// Waiting for the microphone to be granted.
    Asking,
    Listening,
    /// The recording is being written down.
    Writing,
    Fault(String),
}

/// A count of seconds as minutes and seconds: 0:07.
fn clock(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Keeps a pasted or dropped file on disk through the desktop app, and says
/// where, so it is attached like a picked one.
async fn keep_file(file: web_sys::File, name: String) -> Result<String, String> {
    use base64::Engine;
    let buffer = wasm_bindgen_futures::JsFuture::from(file.array_buffer())
        .await
        .map_err(|_| "The file could not be read.".to_string())?;
    let bytes = web_sys::js_sys::Uint8Array::new(&buffer).to_vec();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    backend::invoke::<_, String>(
        backend::commands::SAVE_ATTACHMENT,
        &serde_json::json!({ "name": name, "data": data }),
    )
    .await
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
    #[prop(optional)] attachments: Attachments,
    /// Rewriting a sent message changes words only, never its files.
    #[prop(into, optional)] editing: Signal<bool>,
    /// A cached, hidden composer must not keep the microphone open.
    #[prop(into, optional)] active: Option<Signal<bool>>,
    /// What the next message answers or changes: a heading and a line of it.
    #[prop(into, optional)]
    context: Signal<Option<(String, String)>>,
    /// Gives up the context.
    #[prop(optional)]
    on_dismiss: Option<Callback<()>>,
    /// Names that can be called out with `@`.
    #[prop(into, optional)]
    mentions: Signal<Vec<String>>,
    /// Quick `/` commands offered when typing a slash at the start of the box.
    #[prop(into, optional)]
    commands: Signal<Vec<SlashCommand>>,
    /// Called when the user picks or submits a `/` command.
    #[prop(optional)]
    on_command: Option<Callback<&'static str>>,
    /// Allows pressing Escape to stop an active run even when `working` is kept false (e.g. bots).
    #[prop(into, optional)]
    stop_when: Signal<bool>,
    /// When true (default), Enter sends and Shift+Enter makes a new line.
    /// When false, Ctrl/Cmd+Enter sends and Enter makes a new line.
    #[prop(into, optional)]
    send_on_enter: Option<Signal<bool>>,
    /// Default delivery mode when submitting while `working` is true.
    #[prop(into, optional)]
    busy_mode: Signal<BusySendMode>,
    /// Called when submitting a queued follow-up while `working` is true.
    #[prop(optional)]
    on_queue: Option<Callback<Submission>>,
    /// Called when submitting a mid-run steering message while `working` is true.
    #[prop(optional)]
    on_steer: Option<Callback<Submission>>,
    on_send: Callback<Submission>,
    on_stop: Callback<()>,
) -> impl IntoView {
    let send_on_enter = send_on_enter.unwrap_or_else(|| Signal::stored(true));
    let draft = draft.unwrap_or_else(|| RwSignal::new(String::new()));
    // Full OS paths when picked via Tauri `pick_files`, or filenames in browser preview.
    let Attachments { files, pending, failed } = attachments;
    let importing = Memo::new(move |_| pending.get() > 0);
    let dropping = RwSignal::new(false);

    let root = NodeRef::<html::Div>::new();
    let input = NodeRef::<html::Textarea>::new();
    let picker = NodeRef::<html::Input>::new();
    let smile = NodeRef::<html::Span>::new();
    // Where the emoji menu is open
    let emoji_at = RwSignal::new(None::<(i32, i32)>);
    // The suggested name the keyboard is on, and whether they were waved away
    let marked = RwSignal::new(0usize);
    let waved = RwSignal::new(false);

    let empty = Memo::new(move |_| {
        importing.get() || failed.get()
            || (draft.with(|d| d.trim().is_empty()) && files.with(Vec::is_empty))
    });

    let focus_input = move || {
        if let Some(el) = input.get_untracked() {
            let _ = el.focus();
        }
    };

    // Speaking: the microphone is recorded, then written down into the draft
    let voice = RwSignal::new(Voice::Idle);
    let level = RwSignal::new(0.0f32);
    let heard_for = RwSignal::new(0u32);
    let recorder = StoredValue::new_local(None::<Recorder>);
    let ticker = StoredValue::new(None::<IntervalHandle>);
    let stop_ticker = move || {
        if let Some(handle) = ticker.try_update_value(Option::take).flatten() {
            handle.clear();
        }
    };
    let cancel_voice = move || {
        stop_ticker();
        if let Some(recording) = recorder.try_update_value(Option::take).flatten() {
            recording.release();
        }
        level.set(0.0);
        voice.set(Voice::Idle);
    };
    let finish_voice = Callback::new(move |()| {
        stop_ticker();
        let Some(recording) = recorder.try_update_value(Option::take).flatten() else {
            return;
        };
        level.set(0.0);
        let wav = recording.finish();
        voice.set(Voice::Writing);
        wasm_bindgen_futures::spawn_local(async move {
            let heard = if backend::is_tauri() {
                use base64::Engine;
                let audio = base64::engine::general_purpose::STANDARD.encode(&wav);
                backend::invoke::<_, String>(
                    backend::commands::TRANSCRIBE,
                    &serde_json::json!({ "audio": audio }),
                )
                .await
            } else {
                Err("Voice input writes down what you say in the desktop app.".to_string())
            };
            // Cancelled while it was being written down
            if voice.try_get_untracked() != Some(Voice::Writing) {
                return;
            }
            match heard {
                Ok(text) if text.trim().is_empty() => {
                    voice.set(Voice::Fault("Nothing was heard.".into()));
                }
                Ok(text) => {
                    draft.update(|draft| {
                        if !draft.is_empty() && !draft.ends_with(char::is_whitespace) {
                            draft.push(' ');
                        }
                        draft.push_str(text.trim());
                    });
                    voice.set(Voice::Idle);
                    focus_input();
                }
                Err(fault) => voice.set(Voice::Fault(fault)),
            }
        });
    });
    let start_voice = move || {
        voice.set(Voice::Asking);
        wasm_bindgen_futures::spawn_local(async move {
            let started = Recorder::start(move |loud| {
                let _ = level.try_set(loud);
            })
            .await;
            match started {
                // Cancelled while the microphone was being asked for
                Ok(recording) if voice.try_get_untracked() != Some(Voice::Asking) => {
                    recording.release();
                }
                Ok(recording) => {
                    recorder.set_value(Some(recording));
                    heard_for.set(0);
                    voice.set(Voice::Listening);
                    focus_input();
                    let handle = set_interval_with_handle(
                        move || {
                            heard_for.update(|seconds| *seconds += 1);
                            if heard_for.get_untracked() >= voice::LONGEST {
                                finish_voice.run(());
                            }
                        },
                        std::time::Duration::from_secs(1),
                    )
                    .ok();
                    ticker.set_value(handle);
                }
                Err(fault) => {
                    let _ = voice.try_set(Voice::Fault(fault));
                }
            }
        });
    };
    let speak = Callback::new(move |()| match voice.get_untracked() {
        Voice::Listening => finish_voice.run(()),
        Voice::Asking | Voice::Writing => {}
        Voice::Idle | Voice::Fault(_) => start_voice(),
    });
    on_cleanup(cancel_voice);

    // Hidden pages stay mounted. Release a microphone on navigation rather
    // than waiting for cache eviction, and never put focus in a hidden field.
    Effect::new(move |_| {
        if active.is_some_and(|a| !a.get()) {
            dropping.set(false);
            if matches!(voice.get_untracked(), Voice::Asking | Voice::Listening) {
                cancel_voice();
            }
            return;
        }
        // Wait only for reactive DOM updates. A delayed animation frame can
        // otherwise steal focus back from a search field the user just chose.
        leptos::leptos_dom::helpers::queue_microtask(move || {
            if let Some(el) = input.try_get_untracked().flatten() {
                let _ = el.focus();
            }
        });
    });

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
        if waved.get() {
            return Vec::new();
        }
        let begun = draft.with(|draft| {
            let at = draft.rfind('@')?;
            let opens = at == 0 || draft[..at].ends_with(char::is_whitespace);
            let begun = draft[at + 1..].to_lowercase();
            (opens && !begun.contains(char::is_whitespace)).then_some(begun)
        });
        let Some(begun) = begun else {
            return Vec::new();
        };
        mentions.with(|names| {
            if names.is_empty() {
                return Vec::new();
            }
            names
                .iter()
                .map(String::as_str)
                .chain(["all"])
                .filter(|name| {
                    let lower = name.to_lowercase();
                    lower.starts_with(&begun) && lower != begun
                })
                .map(str::to_string)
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

    // Slash commands that finish a leading `/` in the draft
    let suggested_cmds = Memo::new(move |_| {
        if editing.get() || waved.get() {
            return Vec::new();
        }
        let needle = draft.with(|draft| {
            let trimmed = draft.trim_start();
            let rest = trimmed.strip_prefix('/')?;
            (!rest.contains(char::is_whitespace)).then(|| rest.to_ascii_lowercase())
        });
        let Some(needle) = needle else {
            return Vec::new();
        };
        commands.with(|all| {
            all.iter()
                .filter(|cmd| cmd.name.starts_with(&needle))
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    let run_command = move |name: &'static str| {
        draft.set(String::new());
        marked.set(0);
        if let Some(cb) = on_command {
            cb.run(name);
        }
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

    let take_submission = move || -> Option<Submission> {
        if empty.get_untracked() {
            return None;
        }
        let submission = Submission {
            text: draft.get_untracked().trim().to_string(),
            files: files.get_untracked(),
        };
        draft.set(String::new());
        files.set(Vec::new());
        Some(submission)
    };

    let submit_with = move |forced: Option<BusySendMode>| {
        if importing.get_untracked() || failed.get_untracked() {
            return;
        }
        if let Some(cb) = on_command.filter(|_| !editing.get_untracked()) {
            let trimmed = draft.with_untracked(|d| d.trim().to_string());
            if let Some(cmd_name) = trimmed.strip_prefix('/') {
                if let Some(found) = commands
                    .with_untracked(|all| all.iter().find(|c| c.name.eq_ignore_ascii_case(cmd_name)).cloned())
                {
                    draft.set(String::new());
                    cb.run(found.name);
                    focus_input();
                    return;
                }
            }
        }
        let is_working = working.get_untracked() && !editing.get_untracked();
        if is_working && on_queue.is_none() && on_steer.is_none() {
            return;
        }
        let Some(submission) = take_submission() else {
            return;
        };
        if is_working {
            let mode = forced.unwrap_or_else(|| busy_mode.get_untracked());
            match mode {
                BusySendMode::Steer => {
                    if let Some(cb) = on_steer.or(on_queue) {
                        cb.run(submission);
                    }
                }
                BusySendMode::Queue => {
                    if let Some(cb) = on_queue.or(on_steer) {
                        cb.run(submission);
                    }
                }
            }
        } else {
            on_send.run(submission);
        }
        focus_input();
    };

    let submit = move || submit_with(None);

    let dismiss = Callback::new(move |()| {
        if let Some(on_dismiss) = on_dismiss {
            on_dismiss.run(());
        }
        focus_input();
    });

    let reveal_option = move || request_animation_frame(move || {
        let Some(el) = root.try_get_untracked().flatten() else { return };
        if let Ok(Some(option)) = el.query_selector(".composer__mentions .is-marked") {
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Nearest);
            option.scroll_into_view_with_scroll_into_view_options(&options);
        }
    });
    let on_keydown = move |event: ev::KeyboardEvent| {
        // Enter and the arrows may belong to an IME candidate menu, including
        // while composing a slash command or a name after @.
        if event.is_composing() {
            return;
        }
        let cmds = suggested_cmds.get_untracked();
        if !cmds.is_empty() {
            let count = cmds.len();
            match event.key().as_str() {
                "ArrowDown" => {
                    event.prevent_default();
                    marked.update(|m| *m = (*m + 1) % count);
                    reveal_option();
                    return;
                }
                "ArrowUp" => {
                    event.prevent_default();
                    marked.update(|m| *m = (*m + count - 1) % count);
                    reveal_option();
                    return;
                }
                "Enter" if !event.shift_key() => {
                    event.prevent_default();
                    run_command(cmds[marked.get_untracked().min(count - 1)].name);
                    return;
                }
                "Tab" if !event.shift_key() => {
                    event.prevent_default();
                    let picked = cmds[marked.get_untracked().min(count - 1)].name;
                    draft.set(format!("/{picked}"));
                    marked.set(0);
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
        let names = suggested.get_untracked();
        if !names.is_empty() {
            let count = names.len();
            match event.key().as_str() {
                "ArrowDown" => {
                    event.prevent_default();
                    marked.update(|m| *m = (*m + 1) % count);
                    reveal_option();
                    return;
                }
                "ArrowUp" => {
                    event.prevent_default();
                    marked.update(|m| *m = (*m + count - 1) % count);
                    reveal_option();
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
            "Enter" => {
                let enter_sends = send_on_enter.get_untracked();
                let wants_send = if enter_sends {
                    !event.shift_key()
                } else {
                    event.ctrl_key() || event.meta_key()
                };
                if wants_send {
                    event.prevent_default();
                    submit();
                }
            }
            "Escape" if voice.with_untracked(|v| *v != Voice::Idle) => {
                event.prevent_default();
                cancel_voice();
            }
            "Escape" if context.with_untracked(Option::is_some) => {
                event.prevent_default();
                dismiss.run(());
            }
            "Escape" if working.get_untracked() || stop_when.get_untracked() => on_stop.run(()),
            _ => {}
        }
    };

    let attach = Callback::new(move |()| {
        if editing.get_untracked() {
            return;
        }
        if backend::is_tauri() {
            let files = ArcRwSignal::from(files);
            let pending = ArcRwSignal::from(pending);
            pending.update(|n| *n += 1);
            let picker_fallback = picker;
            wasm_bindgen_futures::spawn_local(async move {
                match backend::invoke::<_, Vec<String>>(
                    backend::commands::PICK_FILES,
                    &serde_json::json!({}),
                )
                .await
                {
                    Ok(paths) if !paths.is_empty() => {
                        files.update(|existing| append_paths(existing, paths));
                    }
                    Ok(_) => {}
                    Err(_) => {
                        // Backend command not registered yet: fall back to native HTML file input
                        if let Some(el) = picker_fallback.try_get_untracked().flatten() {
                            el.click();
                        }
                    }
                }
                pending.update(|n| *n -= 1);
            });
        } else if let Some(el) = picker.get_untracked() {
            el.click();
        }
    });

    let on_dragover = move |event: ev::DragEvent| {
        event.prevent_default();
        dropping.set(!editing.get_untracked());
    };
    let on_dragleave = move |_event: ev::DragEvent| {
        dropping.set(false);
    };
    let add_paths = move |paths: Vec<String>| {
        if !editing.get_untracked() {
            files.update(|existing| append_paths(existing, paths));
        }
    };
    // Files handed to the page itself, by a paste or a drop. The desktop app
    // keeps each on disk, so it can be attached; the browser preview can only
    // name them.
    let take_files = move |list: web_sys::FileList| {
        if editing.get_untracked() {
            return;
        }
        let picked: Vec<web_sys::File> = (0..list.length()).filter_map(|i| list.get(i)).collect();
        for file in picked {
            let raw = file.name();
            // A pasted screenshot comes without a name of its own
            let name = if raw.trim().is_empty() || raw == "image.png" {
                "pasted-image.png".to_string()
            } else {
                raw
            };
            if backend::is_tauri() {
                let files = ArcRwSignal::from(files);
                let pending = ArcRwSignal::from(pending);
                let failed = ArcRwSignal::from(failed);
                pending.update(|n| *n += 1);
                wasm_bindgen_futures::spawn_local(async move {
                    match keep_file(file, name).await {
                        Ok(path) if !path.is_empty() => {
                            files.update(|existing| append_paths(existing, vec![path]));
                        }
                        _ => failed.set(true),
                    }
                    pending.update(|n| *n -= 1);
                });
            } else {
                add_paths(vec![name]);
            }
        }
        focus_input();
    };
    let on_drop = move |event: ev::DragEvent| {
        event.prevent_default();
        dropping.set(false);
        if let Some(list) = event.data_transfer().and_then(|dt| dt.files()) {
            take_files(list);
        }
    };
    let on_paste = move |event: ev::ClipboardEvent| {
        let Some(list) = event.clipboard_data().and_then(|dt| dt.files()) else {
            return;
        };
        if list.length() == 0 {
            return;
        }
        event.prevent_default();
        take_files(list);
    };

    // The desktop window takes dropped files itself, with their real paths. A
    // drop goes to the composer it lands on, or to the only one there is.
    let lands_here = move |detail: &JsValue| -> bool {
        let Some(el) = root.get_untracked() else { return false };
        let rect = el.get_bounding_client_rect();
        if rect.width() <= 0.0 || rect.height() <= 0.0 || editing.get_untracked() {
            return false;
        }
        // Cached pages also contain composers. Only count the visible ones.
        let visible = document().query_selector_all(".composer").ok().map(|all| {
            (0..all.length())
                .filter_map(|i| all.get(i)?.dyn_into::<web_sys::Element>().ok())
                .filter(|el| el.client_width() > 0 && el.client_height() > 0)
                .take(2)
                .count()
        });
        if visible == Some(1) {
            return true;
        }
        let read = |key: &str| Reflect::get(detail, &key.into()).ok().and_then(|v| v.as_f64());
        let (Some(x), Some(y)) = (read("x"), read("y")) else {
            return false;
        };
        x >= rect.left() && x <= rect.right() && y >= rect.top() && y <= rect.bottom()
    };
    let listeners = StoredValue::new_local(Vec::<WindowListenerHandle>::new());
    if backend::is_tauri() {
        let hover = window_event_listener_untyped(backend::FILE_HOVER, move |event| {
            let detail = event.unchecked_ref::<web_sys::CustomEvent>().detail();
            dropping.set(!detail.is_null() && lands_here(&detail));
        });
        let drop = window_event_listener_untyped(backend::FILE_DROP, move |event| {
            dropping.set(false);
            let detail = event.unchecked_ref::<web_sys::CustomEvent>().detail();
            if !lands_here(&detail) {
                return;
            }
            let paths = Reflect::get(&detail, &"paths".into())
                .ok()
                .map(|v| Array::from(&v))
                .map(|all| all.iter().filter_map(|p| p.as_string()).collect())
                .unwrap_or_default();
            add_paths(paths);
            focus_input();
        });
        listeners.set_value(vec![hover, drop]);
    }
    on_cleanup(move || {
        listeners.update_value(|all| all.drain(..).for_each(WindowListenerHandle::remove));
    });

    let on_files_picked = move |_| {
        let Some(el) = picker.get_untracked() else {
            return;
        };
        if let Some(list) = el.files() {
            take_files(list);
        }
        // Reset so that picking the same file again still fires `change`
        el.set_value("");
        focus_input();
    };

    let send = Callback::new(move |()| submit_with(None));
    let queue_now = Callback::new(move |()| submit_with(Some(BusySendMode::Queue)));
    let steer_now = Callback::new(move |()| submit_with(Some(BusySendMode::Steer)));
    let can_busy_submit = on_queue.is_some() || on_steer.is_some();
    let stop = Callback::new(move |()| {
        on_stop.run(());
        focus_input();
    });

    view! {
        <div
            class="composer rimmed spotted"
            node_ref=root
            class=("composer--compact", compact)
            class:is-working=move || working.get()
            class:is-dropping=move || dropping.get()
            on:pointermove=follow_pointer
            on:dragover=on_dragover
            on:dragleave=on_dragleave
            on:drop=on_drop
        >
            <span class="composer__strip edge-light" aria-hidden="true"></span>
            <Show when=move || !suggested_cmds.with(Vec::is_empty)>
                <div class="composer__mentions rimmed" role="listbox" aria-label="Commands">
                    {move || {
                        suggested_cmds
                            .get()
                            .into_iter()
                            .enumerate()
                            .map(|(index, cmd)| {
                                view! {
                                    <button
                                        type="button"
                                        class="menu__item composer__cmd"
                                        class:is-marked=move || marked.get() == index
                                        role="option"
                                        aria-selected=move || (marked.get() == index).to_string()
                                        on:click=move |_| run_command(cmd.name)
                                    >
                                        <span class="composer__cmd-name">{format!("/{}", cmd.name)}</span>
                                        <span class="composer__cmd-desc">{cmd.description}</span>
                                    </button>
                                }
                            })
                            .collect_view()
                    }}
                </div>
            </Show>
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
                            <MarkdownLine text=Signal::derive(move || {
                                context.get().map(|c| c.1).unwrap_or_default()
                            }) />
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
            <Show when=move || voice.with(|v| *v != Voice::Idle)>
                <div
                    class="composer__context composer__voice"
                    class:is-fault=move || matches!(voice.get(), Voice::Fault(_))
                    role="status"
                >
                    <Show when=move || voice.get() == Voice::Listening>
                        <span
                            class="composer__level"
                            style=move || format!("--level: {:.2}", level.get())
                            aria-hidden="true"
                        ></span>
                    </Show>
                    <div class="composer__quoted">
                        <span class="quote__who">
                            {move || match voice.get() {
                                Voice::Listening => format!("Listening {}", clock(heard_for.get())),
                                Voice::Writing => "Writing it down".to_string(),
                                _ => "Voice input".to_string(),
                            }}
                        </span>
                        <span class="composer__line">
                            {move || match voice.get() {
                                Voice::Asking => "Waiting for the microphone".to_string(),
                                Voice::Listening => "Press the microphone again when you're done".to_string(),
                                Voice::Writing => "Turning what you said into text".to_string(),
                                Voice::Fault(fault) => fault,
                                Voice::Idle => String::new(),
                            }}
                        </span>
                    </div>
                    <Button
                        label="Cancel"
                        tone=Tone::Quiet
                        size=Size::Small
                        icon=Glyph::Close
                        icon_only=true
                        on_press=Callback::new(move |()| {
                            cancel_voice();
                            focus_input();
                        })
                    />
                </div>
            </Show>
            <Show when=move || importing.get() || failed.get() || !files.with(Vec::is_empty)>
                <div class="composer__attachments">
                    <Show when=move || importing.get() || failed.get()>
                        <div class="composer__transfer" role="status">
                            {move || if failed.get() {
                                "A file couldn’t be attached. Dismiss this message to try again."
                            } else {
                                "Attaching files…"
                            }}
                            <Show when=move || failed.get()>
                                <Button
                                    label="Dismiss attachment error"
                                    size=Size::Small
                                    icon=Glyph::Close
                                    icon_only=true
                                    tone=Tone::Quiet
                                    on_press=Callback::new(move |()| {
                                        failed.set(false);
                                        focus_input();
                                    })
                                />
                            </Show>
                        </div>
                    </Show>
                    <Show when=move || { files.with(Vec::len) > 1 }>
                        <span class="composer__count" role="status">
                            {move || format!("{} files", files.with(Vec::len))}
                        </span>
                    </Show>
                    <ul class="composer__files" aria-label="Attached files">
                        <For each=move || files.get() key=|path| path.clone() let:path>
                            {
                                let label = path
                                    .rsplit(['/', '\\'])
                                    .next()
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(&path)
                                    .to_string();
                                let remove_path = path.clone();
                                let remove = Callback::new(move |()| {
                                    files.update(|names| names.retain(|n| *n != remove_path));
                                    focus_input();
                                });
                                // An image on disk shows itself; anything else is named
                                let shown = is_image(&path) && backend::is_tauri();
                                view! {
                                    <li title=path.clone() class:composer__thumb=shown>
                                        {if shown {
                                            view! {
                                                <Picture src=path.clone() alt=label small=true />
                                                <Button
                                                    label="Remove"
                                                    tone=Tone::Secondary
                                                    size=Size::Small
                                                    icon=Glyph::Close
                                                    icon_only=true
                                                    on_press=remove
                                                />
                                            }
                                            .into_any()
                                        } else {
                                            view! { <Chip label=label icon=Glyph::File on_remove=remove /> }
                                                .into_any()
                                        }}
                                    </li>
                                }
                            }
                        </For>
                    </ul>
                </div>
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
                        if matches!(voice.get_untracked(), Voice::Fault(_)) {
                            voice.set(Voice::Idle);
                        }
                        if waved.get_untracked() {
                            waved.set(false);
                        }
                        if marked.get_untracked() != 0 {
                            marked.set(0);
                        }
                        draft.set(event_target_value(&event));
                    }
                    on:keydown=on_keydown
                    on:paste=on_paste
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
                        disabled=editing
                        on_press=attach
                    />
                    <Button
                        label=Signal::derive(move || {
                            if voice.get() == Voice::Listening { "Finish speaking" } else { "Speak" }
                                .to_string()
                        })
                        tone=Signal::derive(move || {
                            if voice.get() == Voice::Listening { Tone::Working } else { Tone::Quiet }
                        })
                        icon=Glyph::Mic
                        icon_only=true
                        disabled=Signal::derive(move || {
                            matches!(voice.get(), Voice::Asking | Voice::Writing)
                        })
                        on_press=speak
                    />
                </span>
                {(!compact).then(|| view! {
                    <ModelPicker choice=model on_close=Callback::new(move |()| focus_input()) />
                })}
                <span class="composer__detail" title=move || detail.get()>{move || detail.get()}</span>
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
                        when=move || working.get() && !editing.get()
                        fallback=move || view! {
                            <Button
                                label=Signal::derive(move || if editing.get() { "Save edit" } else { "Send" }.to_string())
                                tone=Tone::Primary
                                icon=Glyph::Send
                                icon_only=true
                                disabled=empty
                                on_press=send
                            />
                        }
                    >
                        {move || {
                            if can_busy_submit && !empty.get() {
                                match busy_mode.get() {
                                    BusySendMode::Queue => view! {
                                        <Button
                                            label="Stop"
                                            tone=Tone::Working
                                            icon=Glyph::Stop
                                            icon_only=true
                                            on_press=stop
                                        />
                                        <Button
                                            label="Steer"
                                            tone=Tone::Quiet
                                            on_press=steer_now
                                        />
                                        <Button
                                            label="Queue"
                                            tone=Tone::Primary
                                            icon=Glyph::Send
                                            on_press=queue_now
                                        />
                                    }
                                    .into_any(),
                                    BusySendMode::Steer => view! {
                                        <Button
                                            label="Stop"
                                            tone=Tone::Working
                                            icon=Glyph::Stop
                                            icon_only=true
                                            on_press=stop
                                        />
                                        <Button
                                            label="Queue"
                                            tone=Tone::Quiet
                                            on_press=queue_now
                                        />
                                        <Button
                                            label="Steer"
                                            tone=Tone::Primary
                                            icon=Glyph::Send
                                            on_press=steer_now
                                        />
                                    }
                                    .into_any(),
                                }
                            } else {
                                view! {
                                    <Button
                                        label="Stop"
                                        tone=Tone::Working
                                        icon=Glyph::Stop
                                        icon_only=true
                                        on_press=stop
                                    />
                                }
                                .into_any()
                            }
                        }}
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
