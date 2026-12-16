//! Clipboard writes are asynchronous. Never report success before the platform
//! accepts a write, and never include the copied data in a failure notice.

use std::time::Duration;

use leptos::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};

pub(crate) fn copy(text: &str, finished: impl FnOnce(bool) + 'static) {
    let clipboard = window().navigator().clipboard();
    if clipboard.is_undefined() || clipboard.is_null() {
        finished(false);
        return;
    }
    // Start from the click itself: WebKit may require transient activation.
    let pending = clipboard.write_text(text);
    spawn_local(async move {
        finished(JsFuture::from(pending).await.is_ok());
    });
}

/// Feedback belongs to the current copy, not the last button press to finish.
/// Late results after a context switch or a component unmount are ignored.
#[derive(Clone, Copy)]
pub(crate) struct CopyFeedback {
    generation: StoredValue<u64>,
    accepted: RwSignal<Option<bool>>,
}

impl CopyFeedback {
    pub fn new() -> Self {
        Self {
            generation: StoredValue::new(0),
            accepted: RwSignal::new(None),
        }
    }

    pub fn clear(self) {
        self.generation.update_value(|n| *n = n.wrapping_add(1));
        self.accepted.set(None);
    }

    pub fn write(self, text: &str) {
        self.clear();
        let generation = self.generation.get_value();
        copy(text, move |accepted| {
            if self.generation.try_get_value() != Some(generation) {
                return;
            }
            self.accepted.try_set(Some(accepted));
            set_timeout(
                move || {
                    if self.generation.try_get_value() == Some(generation) {
                        self.accepted.try_set(None);
                    }
                },
                Duration::from_millis(if accepted { 1800 } else { 4000 }),
            );
        });
    }

    pub fn label(self, idle: &str, copied: &str) -> String {
        match self.accepted.get() {
            Some(true) => copied,
            Some(false) => "Copy failed",
            None => idle,
        }
        .to_string()
    }
}
