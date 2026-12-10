//! An image, from the web or from a file on this computer, drawn once it has
//! loaded. Pressing it shows it whole. Looks are defined in `picture.css`.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
};

use leptos::{ev, html, portal::Portal, prelude::*};

use super::{Chip, Glyph};
use crate::backend;

/// Images already read from disk, so a conversation drawn again does not read
/// them again.
const KEPT: usize = 48;

thread_local! {
    static LOADED: RefCell<(HashMap<String, String>, VecDeque<String>)> =
        RefCell::new((HashMap::new(), VecDeque::new()));
}

/// Whether a file's name says it is an image that can be shown.
pub fn is_image(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let lower = lower.split(['?', '#']).next().unwrap_or_default();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// The last part of a path or address.
fn file_name(src: &str) -> String {
    src.split(['?', '#'])
        .next()
        .unwrap_or(src)
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(src)
        .to_string()
}

#[component]
pub fn Picture(
    /// An `https:` or `data:` address, or a path on this computer.
    #[prop(into)]
    src: String,
    #[prop(into, optional)] alt: String,
    /// A thumbnail, as attachments are shown.
    #[prop(optional)]
    small: bool,
) -> impl IntoView {
    let address = RwSignal::new(None::<String>);
    let failed = RwSignal::new(false);
    let whole = RwSignal::new(false);
    let name = file_name(&src);
    let label = if alt.trim().is_empty() { name.clone() } else { alt.clone() };

    let remote = ["https://", "http://", "data:image/"]
        .iter()
        .any(|scheme| src.starts_with(scheme));
    if remote {
        address.set(Some(src.clone()));
    } else if let Some(hit) = LOADED.with(|kept| kept.borrow().0.get(&src).cloned()) {
        address.set(Some(hit));
    } else if backend::is_tauri() {
        let path = src.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let read = backend::invoke::<_, String>(
                backend::commands::READ_IMAGE,
                &serde_json::json!({ "path": path }),
            )
            .await;
            match read {
                Ok(url) => {
                    LOADED.with(|kept| {
                        let mut kept = kept.borrow_mut();
                        if !kept.0.contains_key(&path) {
                            if kept.0.len() >= KEPT {
                                if let Some(oldest) = kept.1.pop_front() {
                                    kept.0.remove(&oldest);
                                }
                            }
                            kept.1.push_back(path.clone());
                        }
                        kept.0.insert(path, url.clone());
                    });
                    let _ = address.try_set(Some(url));
                }
                Err(_) => {
                    let _ = failed.try_set(true);
                }
            }
        });
    } else {
        // The browser preview cannot read files on this computer
        failed.set(true);
    }

    let viewer = NodeRef::<html::Div>::new();
    Effect::new(move |_| {
        if whole.get() {
            request_animation_frame(move || {
                if let Some(el) = viewer.get_untracked() {
                    let _ = el.focus();
                }
            });
        }
    });

    let shown_label = label.clone();
    let open_label = format!("Show {label} whole");
    let label = StoredValue::new(label);
    view! {
        {move || {
            if failed.get() {
                return view! { <Chip label=name.clone() icon=Glyph::File /> }.into_any();
            }
            match address.get() {
                Some(url) => view! {
                    <button
                        type="button"
                        class="picture"
                        class=("picture--small", small)
                        aria-label=open_label.clone()
                        title=shown_label.clone()
                        on:click=move |event: ev::MouseEvent| {
                            event.stop_propagation();
                            whole.set(true);
                        }
                    >
                        <img
                            src=url
                            alt=shown_label.clone()
                            loading="lazy"
                            on:error=move |_| failed.set(true)
                        />
                    </button>
                }
                .into_any(),
                None => view! {
                    <span class="picture picture--waiting" class=("picture--small", small)></span>
                }
                .into_any(),
            }
        }}
        <Show when=move || whole.get()>
            <Portal>
                <div
                    class="viewer"
                    node_ref=viewer
                    role="dialog"
                    aria-label=label.get_value()
                    tabindex="-1"
                    on:click=move |_| whole.set(false)
                    on:keydown=move |event: ev::KeyboardEvent| {
                        if event.key() == "Escape" {
                            event.prevent_default();
                            event.stop_propagation();
                            whole.set(false);
                        }
                    }
                >
                    <img src=move || address.get().unwrap_or_default() alt=label.get_value() />
                </div>
            </Portal>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_known_by_their_names() {
        assert!(is_image("C:\\shots\\Screen.PNG"));
        assert!(is_image("https://example.com/cat.webp?size=2"));
        assert!(!is_image("notes.md"));
        assert_eq!(file_name("https://example.com/a/cat.jpg?x=1"), "cat.jpg");
        assert_eq!(file_name("C:\\shots\\one.png"), "one.png");
    }
}
