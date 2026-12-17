//! The window's own top edge, drawn by the app in place of the system's: a
//! strip to drag the window by, and its minimize, maximize and close buttons.
//! On a Mac the system's traffic lights stay, at the top of the rail.
//! Its looks are defined in `app.css`.

use std::time::Duration;

use leptos::{ev, leptos_dom::helpers::set_timeout_with_handle, prelude::*, task::spawn_local};

use crate::{
    backend::{on_mac, window_action, window_is_maximized, WindowAction},
    components::{Button, Glyph, Size, Tone},
};

#[component]
pub fn TitleBar() -> impl IntoView {
    let mac = on_mac();
    let maximized = RwSignal::new(false);
    let pending_resize = StoredValue::new(None::<TimeoutHandle>);

    let check = move || {
        spawn_local(async move {
            let next = window_is_maximized().await;
            if maximized.try_get_untracked() != Some(next) {
                maximized.try_set(next);
            }
        });
    };
    if !mac {
        check();
        // Debounce resize IPC checks so window dragging doesn't flood Tauri at 60+ IPCs/sec
        let _resized = window_event_listener(ev::resize, move |_| {
            if let Some(handle) = pending_resize.try_update_value(Option::take).flatten() {
                handle.clear();
            }
            if let Ok(handle) = set_timeout_with_handle(move || check(), Duration::from_millis(100)) {
                let _ = pending_resize.try_set_value(Some(handle));
            }
        });
    }

    let press = |action| Callback::new(move |()| window_action(action));

    view! {
        <header class="titlebar" data-tauri-drag-region="">
            {(!mac).then(|| view! {
                <div class="titlebar__controls">
                    <Button
                        label="Minimize"
                        size=Size::Small
                        icon=Glyph::Minimize
                        icon_only=true
                        tone=Tone::Quiet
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
                                size=Size::Small
                                icon=glyph
                                icon_only=true
                                tone=Tone::Quiet
                                on_press=press(WindowAction::ToggleMaximize)
                            />
                        }
                    }}
                    <span class="titlebar__close">
                        <Button
                            label="Close"
                            size=Size::Small
                            icon=Glyph::Close
                            icon_only=true
                            tone=Tone::Quiet
                            on_press=press(WindowAction::Close)
                        />
                    </span>
                </div>
            })}
        </header>
    }
}
