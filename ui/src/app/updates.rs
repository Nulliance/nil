//! Telling you when a newer Nil Agent is out: a look at the project's newest
//! release once a day, when switched on, and from Settings whenever asked.

use leptos::prelude::*;
use serde::Deserialize;

use super::store::Store;
use crate::backend;

/// How long between looks, in milliseconds.
const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
const LAST_LOOK: &str = "null-agent.update-checked";

/// This app's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub url: String,
    #[serde(default)]
    pub notes: String,
}

/// What is known about updates, shared across the app.
#[derive(Clone, Copy)]
pub struct Updates {
    pub found: RwSignal<Option<Update>>,
    pub looking: RwSignal<bool>,
    /// The outcome of the last look asked for, in words.
    pub said: RwSignal<String>,
}

impl Updates {
    pub fn new() -> Self {
        Self {
            found: RwSignal::new(None),
            looking: RwSignal::new(false),
            said: RwSignal::new(String::new()),
        }
    }

    /// Looks for a newer release. A look asked for says how it went; one made
    /// by itself speaks only to say a release was found.
    pub fn look(self, store: Store, asked: bool) {
        if !backend::is_tauri() {
            if asked {
                self.said.set("Updates are looked for in the desktop app.".into());
            }
            return;
        }
        if self.looking.get_untracked() {
            return;
        }
        self.looking.set(true);
        if let Some(storage) = window().local_storage().ok().flatten() {
            let _ = storage.set_item(LAST_LOOK, &web_sys::js_sys::Date::now().to_string());
        }
        wasm_bindgen_futures::spawn_local(async move {
            let result = backend::invoke::<_, Option<Update>>(
                backend::commands::CHECK_UPDATE,
                &serde_json::json!({}),
            )
            .await;
            self.looking.set(false);
            match result {
                Ok(Some(update)) => {
                    self.said.set(format!("Nil Agent {} is out.", update.version));
                    if !asked {
                        store.toast(
                            format!(
                                "Nil Agent {} is out. Get it from Settings → Data & System.",
                                update.version
                            ),
                            false,
                        );
                    }
                    self.found.set(Some(update));
                }
                Ok(None) => {
                    self.found.set(None);
                    self.said.set("No newer release found.".into());
                }
                Err(err) => {
                    if asked {
                        self.said.set(format!("Could not look for updates: {err}"));
                    }
                }
            }
        });
    }

    /// Looks by itself, at most once a day, where that is switched on.
    pub fn look_daily(self, store: Store) {
        let on = store.settings.with_untracked(|s| s.diagnostics.check_updates);
        if !on {
            return;
        }
        let last = window()
            .local_storage()
            .ok()
            .flatten()
            .and_then(|s| s.get_item(LAST_LOOK).ok().flatten())
            .and_then(|raw| raw.parse::<f64>().ok())
            .unwrap_or(0.0);
        if web_sys::js_sys::Date::now() - last >= DAY_MS {
            self.look(store, false);
        }
    }

    /// Opens the release's page, where its installers are.
    pub fn open(self) {
        let Some(update) = self.found.get_untracked() else {
            return;
        };
        wasm_bindgen_futures::spawn_local(async move {
            let _ = backend::invoke::<_, ()>(
                backend::commands::OPEN_RELEASE,
                &serde_json::json!({ "url": update.url }),
            )
            .await;
        });
    }
}
