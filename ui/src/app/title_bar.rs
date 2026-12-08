//! The window's own top edge, drawn by the app in place of the system's: a
//! strip to drag the window by, and its minimize, maximize and close buttons.
//! On a Mac the system's traffic lights stay, so only room is left for them.
//! Its looks are defined in `app.css`.

use leptos::{ev, prelude::*, task::spawn_local};

use crate::{
    backend::{on_mac, window_action, window_is_maximized, WindowAction},
    components::{Button, Glyph, Size, Tone},
};

#[component]
pub fn TitleBar() -> impl IntoView {
    let mac = on_mac();
    let maximized = RwSignal::new(false);
    let check = move || {
        spawn_local(async move {
            maximized.try_set(window_is_maximized().await);
        });
    };
    check();
    // Maximizing or restoring resizes the page too, which is the cue to look again
    let _resized = window_event_listener(ev::resize, move |_| check());

    let press = |action| Callback::new(move |()| window_action(action));

    view! {
        <header class="titlebar" class:titlebar--mac=mac data-tauri-drag-region="">
            {(!mac).then(|| view! {
                <div class="titlebar__controls">
                    <Button
                        label="Minimize"
                        icon=Glyph::Minimize
                        icon_only=true
                        tone=Tone::Quiet
                        size=Size::Small
                        on_press=press(WindowAction::Minimize)
                    />
                    {move || {
                        let (label, glyph) = if maximized.get() {
                            ("Restore", Glyph::Restore)
                        } else {
                            ("Maximize", Glyph::Maximize)
                        };
                        view! {
                            <Button
                                label=label
                                icon=glyph
                                icon_only=true
                                tone=Tone::Quiet
                                size=Size::Small
                                on_press=press(WindowAction::ToggleMaximize)
                            />
                        }
                    }}
                    <span class="titlebar__close">
                        <Button
                            label="Close"
                            icon=Glyph::Close
                            icon_only=true
                            tone=Tone::Quiet
                            size=Size::Small
                            on_press=press(WindowAction::Close)
                        />
                    </span>
                </div>
            })}
        </header>
    }
}
