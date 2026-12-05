use std::sync::atomic::{AtomicUsize, Ordering};

use leptos::{ev, html, prelude::*};

use super::{light::follow_pointer, Button, Glyph, Icon, Size, Tone};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

/// A labelled place to type. Looks are defined in `field.css`.
#[component]
pub fn TextField(
    #[prop(into)] label: String,
    value: RwSignal<String>,
    #[prop(into, optional)] placeholder: String,
    /// Help shown under the field.
    #[prop(into, optional)]
    hint: String,
    /// When present, the field is invalid and this replaces the hint.
    /// Say what to do to fix it.
    #[prop(into, optional)]
    error: Signal<Option<String>>,
    #[prop(optional)] size: Size,
    #[prop(optional)] icon: Option<Glyph>,
    /// Several lines, growing with the text.
    #[prop(optional)]
    multiline: bool,
    /// Offers a clear button, and clears on Escape.
    #[prop(optional)]
    clearable: bool,
    /// Masks the value as a password, with a reveal button.
    #[prop(optional)]
    secret: bool,
    /// Uses the monospace face, for paths, addresses, keys and expressions.
    #[prop(optional)]
    mono: bool,
    #[prop(optional)] disabled: bool,
    #[prop(optional)] read_only: bool,
    /// For places where the surroundings already say what the field is.
    #[prop(optional)]
    hide_label: bool,
    /// Takes the keyboard as soon as it appears.
    #[prop(optional)]
    autofocus: bool,
    /// Called when pressing Enter in a single-line field.
    #[prop(optional)]
    on_submit: Option<Callback<()>>,
) -> impl IntoView {
    let id = format!("field-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
    let note_id = format!("{id}-note");
    let editable = !disabled && !read_only;

    let input = NodeRef::<html::Input>::new();
    let area = NodeRef::<html::Textarea>::new();
    let focus = move || {
        if let Some(el) = input.get_untracked() {
            let _ = el.focus();
        }
        if let Some(el) = area.get_untracked() {
            let _ = el.focus();
        }
    };
    if autofocus {
        Effect::new(move |_| {
            request_animation_frame(move || {
                if let Some(el) = input.try_get_untracked().flatten() {
                    let _ = el.focus();
                }
                if let Some(el) = area.try_get_untracked().flatten() {
                    let _ = el.focus();
                }
            });
        });
    }
    let revealed = RwSignal::new(false);
    let toggle_reveal = Callback::new(move |()| revealed.update(|shown| *shown = !*shown));
    let clear = Callback::new(move |()| {
        value.set(String::new());
        focus();
    });
    let can_clear = move || clearable && editable && !value.with(String::is_empty);

    let on_keydown = move |event: ev::KeyboardEvent| {
        if event.key() == "Escape" && can_clear() {
            event.prevent_default();
            clear.run(());
        } else if !multiline
            && event.key() == "Enter"
            && !event.is_composing()
            && !event.shift_key()
        {
            if let Some(submit) = on_submit {
                event.prevent_default();
                submit.run(());
            }
        }
    };
    let on_input = move |event| value.set(event_target_value(&event));
    let invalid = move || error.with(Option::is_some);
    let note = {
        let hint = hint.clone();
        move || error.get().unwrap_or_else(|| hint.clone())
    };
    let has_note = {
        let hint = hint.clone();
        move || invalid() || !hint.is_empty()
    };
    let described_by = {
        let note_id = note_id.clone();
        let has_note = has_note.clone();
        move || has_note().then(|| note_id.clone())
    };

    let control = if multiline {
        view! {
            // The hidden copy of the text sizes the box, so it grows with it
            <div class="field__grow" data-value=move || value.get()>
                <textarea
                    class="field__input"
                    id=id.clone()
                    node_ref=area
                    rows="1"
                    placeholder=placeholder
                    disabled=disabled
                    readonly=read_only
                    aria-invalid=move || invalid().then_some("true")
                    aria-describedby=described_by
                    prop:value=move || value.get()
                    on:input=on_input
                    on:keydown=on_keydown
                ></textarea>
            </div>
        }
        .into_any()
    } else {
        view! {
            <input
                class="field__input"
                type=move || if secret && !revealed.get() { "password" } else { "text" }
                id=id.clone()
                node_ref=input
                placeholder=placeholder
                autocomplete=if secret { "new-password" } else { "off" }
                spellcheck=if secret || mono { "false" } else { "true" }
                disabled=disabled
                readonly=read_only
                aria-invalid=move || invalid().then_some("true")
                aria-describedby=described_by
                prop:value=move || value.get()
                on:input=on_input
                on:keydown=on_keydown
            />
        }
        .into_any()
    };

    let mut class = String::from("field");
    if matches!(size, Size::Small) {
        class.push_str(" field--small");
    }
    if multiline {
        class.push_str(" field--multiline");
    }
    if mono {
        class.push_str(" field--mono");
    }
    if disabled {
        class.push_str(" is-disabled");
    }
    if read_only {
        class.push_str(" is-read-only");
    }

    view! {
        <div class=class class:is-invalid=invalid>
            <label class="field__label" class=("visually-hidden", hide_label) for=id>{label}</label>
            <div class="field__box" on:pointermove=follow_pointer>
                {icon.map(|glyph| view! {
                    // Clicking the icon is clicking the field
                    <span
                        class="field__icon"
                        on:mousedown=move |event: ev::MouseEvent| {
                            event.prevent_default();
                            focus();
                        }
                    >
                        <Icon glyph=glyph />
                    </span>
                })}
                {control}
                {secret.then(|| view! {
                    <span class="field__action">
                        {move || {
                            if revealed.get() {
                                view! {
                                    <Button
                                        label="Hide"
                                        tone=Tone::Quiet
                                        size=Size::Small
                                        icon=Glyph::EyeOff
                                        icon_only=true
                                        on_press=toggle_reveal
                                    />
                                }
                                .into_any()
                            } else {
                                view! {
                                    <Button
                                        label="Show"
                                        tone=Tone::Quiet
                                        size=Size::Small
                                        icon=Glyph::Eye
                                        icon_only=true
                                        on_press=toggle_reveal
                                    />
                                }
                                .into_any()
                            }
                        }}
                    </span>
                })}
                <Show when=can_clear>
                    <span class="field__action">
                        <Button
                            label="Clear"
                            tone=Tone::Quiet
                            size=Size::Small
                            icon=Glyph::Close
                            icon_only=true
                            on_press=clear
                        />
                    </span>
                </Show>
            </div>
            <Show when=has_note>
                <p class="field__note" id=note_id.clone() aria-live="polite">
                    {move || invalid().then(|| view! { <Icon glyph=Glyph::Alert /> })}
                    <span>{note.clone()}</span>
                </p>
            </Show>
        </div>
    }
}
