//! Interface zoom: Ctrl+= and Ctrl+- make everything larger or smaller, and
//! Ctrl+0 puts it back. The level is remembered on this computer.

use leptos::{prelude::*, wasm_bindgen::JsCast};

use super::store::Store;
use crate::backend;

/// The steps zoom moves through, as browsers have them.
const LEVELS: [f64; 13] = [
    0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
];
const NORMAL: usize = 5;
const KEY: &str = "null-agent.zoom";

/// Which way to move.
#[derive(Clone, Copy)]
pub enum Zoom {
    In,
    Out,
    Reset,
}

impl Zoom {
    /// The zoom a shortcut asks for, if a key pressed with Ctrl is one.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "=" | "+" => Some(Zoom::In),
            "-" | "_" => Some(Zoom::Out),
            "0" => Some(Zoom::Reset),
            _ => None,
        }
    }
}

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

/// The level now, as an index into `LEVELS`.
fn current() -> usize {
    storage()
        .and_then(|s| s.get_item(KEY).ok().flatten())
        .and_then(|raw| raw.parse::<f64>().ok())
        .and_then(|scale| LEVELS.iter().position(|level| (level - scale).abs() < 0.001))
        .unwrap_or(NORMAL)
}

fn apply(scale: f64) {
    if backend::is_tauri() {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = backend::invoke::<_, ()>(
                backend::commands::SET_ZOOM,
                &serde_json::json!({ "scale": scale }),
            )
            .await;
        });
    } else if let Some(root) = document()
        .document_element()
        .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    {
        // The browser preview has no webview to zoom, so the page zooms itself
        let value = if (scale - 1.0).abs() < 0.001 { String::new() } else { scale.to_string() };
        let _ = root.style().set_property("zoom", &value);
    }
}

/// Puts the remembered zoom back, at start.
pub fn restore() {
    let at = current();
    if at != NORMAL {
        apply(LEVELS[at]);
    }
}

/// Zooms in, out or back to normal, and says how far it now is.
pub fn change(store: Store, how: Zoom) {
    let at = current();
    let next = match how {
        Zoom::In => (at + 1).min(LEVELS.len() - 1),
        Zoom::Out => at.saturating_sub(1),
        Zoom::Reset => NORMAL,
    };
    let scale = LEVELS[next];
    if let Some(s) = storage() {
        let _ = s.set_item(KEY, &scale.to_string());
    }
    apply(scale);
    store.toast(format!("Zoom {:.0}%", scale * 100.0), false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_name_their_zoom() {
        assert!(matches!(Zoom::from_key("="), Some(Zoom::In)));
        assert!(matches!(Zoom::from_key("+"), Some(Zoom::In)));
        assert!(matches!(Zoom::from_key("-"), Some(Zoom::Out)));
        assert!(matches!(Zoom::from_key("0"), Some(Zoom::Reset)));
        assert!(Zoom::from_key("k").is_none());
        assert_eq!(LEVELS[NORMAL], 1.0);
    }
}
