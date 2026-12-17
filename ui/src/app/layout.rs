//! Persisted sidebar widths and drag-to-resize handles.

use leptos::{ev, html, prelude::*, wasm_bindgen::{closure::Closure, JsCast}};

pub const DEFAULT_RAIL: f64 = 260.0;
pub const MIN_RAIL: f64 = 180.0;
pub const MAX_RAIL: f64 = 400.0;

pub const DEFAULT_SIDE: f64 = 380.0;
pub const MIN_SIDE: f64 = 240.0;
pub const MAX_SIDE: f64 = 640.0;

const RAIL_KEY: &str = "null-agent.rail-width";
const SIDE_KEY: &str = "null-agent.side-width";
const KEY_STEP: f64 = 16.0;

/// User-chosen widths for the left navigation rail and the right side panel.
#[derive(Clone, Copy)]
pub struct Layout {
    pub rail: RwSignal<f64>,
    pub side: RwSignal<f64>,
}

impl Layout {
    pub fn new() -> Self {
        let rail_init = read_width(RAIL_KEY, DEFAULT_RAIL, MIN_RAIL, MAX_RAIL);
        let side_init = read_width(SIDE_KEY, DEFAULT_SIDE, MIN_SIDE, MAX_SIDE);
        let rail = RwSignal::new(rail_init);
        let side = RwSignal::new(side_init);

        set_css_px("--rail-width", rail_init);
        set_css_px("--side-width", side_init);

        // Live CSS var updates only; localStorage writes happen on drag end / explicit changes
        Effect::new(move |prev: Option<f64>| {
            let w = rail.get().round();
            if prev.is_some() && prev != Some(w) {
                set_css_px("--rail-width", w);
            }
            w
        });
        Effect::new(move |prev: Option<f64>| {
            let w = side.get().round();
            if prev.is_some() && prev != Some(w) {
                set_css_px("--side-width", w);
            }
            w
        });

        Self { rail, side }
    }

    pub fn persist(&self) {
        save_width(RAIL_KEY, self.rail.get_untracked().round());
        save_width(SIDE_KEY, self.side.get_untracked().round());
    }

    pub fn is_default(&self) -> bool {
        (self.rail.get() - DEFAULT_RAIL).abs() < 0.5 && (self.side.get() - DEFAULT_SIDE).abs() < 0.5
    }

    pub fn reset(&self) {
        self.rail.set(DEFAULT_RAIL);
        self.side.set(DEFAULT_SIDE);
        self.persist();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Rail,
    Side,
}

impl Edge {
    fn bounds(self) -> (f64, f64, f64) {
        match self {
            Edge::Rail => (DEFAULT_RAIL, MIN_RAIL, MAX_RAIL),
            Edge::Side => (DEFAULT_SIDE, MIN_SIDE, MAX_SIDE),
        }
    }

    fn signal(self, layout: Layout) -> RwSignal<f64> {
        match self {
            Edge::Rail => layout.rail,
            Edge::Side => layout.side,
        }
    }

    /// The handle lives inside the navigation landmark, but its range is
    /// determined by the window grid rather than the rail being resized.
    fn container(self, el: &web_sys::Element) -> Option<web_sys::Element> {
        match self {
            Edge::Rail => el.closest(".app").ok().flatten(),
            Edge::Side => el.parent_element(),
        }
    }

    fn max_for_container(self, container_width: f64) -> f64 {
        let (_, min, max) = self.bounds();
        let reserve = match self {
            Edge::Rail => 420.0,
            Edge::Side => 360.0,
        };
        if container_width > 0.0 {
            (container_width - reserve).clamp(min, max)
        } else {
            max
        }
    }
}

/// Draggable border between a sidebar and the main content area.
#[component]
pub fn ResizeHandle(edge: Edge) -> impl IntoView {
    let layout = expect_context::<Layout>();
    let dragging = RwSignal::new(false);
    let handle = NodeRef::<html::Div>::new();
    let (_, min, max) = edge.bounds();
    let limit = RwSignal::new(max);
    // A saved preference can be wider than a restored window. Report and
    // resize from the actual split without rewriting that preference on resize.
    let observer = StoredValue::new_local(None);
    Effect::new(move |_| {
        let Some(parent) = handle.get().and_then(|el| edge.container(&el)) else {
            return;
        };
        let measured = parent.clone();
        let update = Closure::<dyn FnMut()>::new(move || {
            let width = measured.client_width();
            if width > 0 {
                limit.try_set(edge.max_for_container(f64::from(width)));
            }
        });
        if let Ok(ro) = web_sys::ResizeObserver::new(update.as_ref().unchecked_ref()) {
            ro.observe(&parent);
            observer.set_value(Some((ro, update)));
        }
    });
    on_cleanup(move || {
        if let Some((ro, _)) = observer.try_update_value(Option::take).flatten() {
            ro.disconnect();
        }
    });
    // (pointer_id, start_x, start_width, max_width)
    let drag = StoredValue::new(None::<(i32, f64, f64, f64)>);

    on_cleanup(move || {
        if dragging.try_get_untracked() == Some(true) {
            set_resizing(false);
        }
    });

    let finish = move |el: Option<web_sys::Element>, pointer_id: Option<i32>| {
        if drag.get_value().is_none() {
            return;
        }
        drag.set_value(None);
        dragging.set(false);
        set_resizing(false);
        layout.persist();
        if let (Some(el), Some(pid)) = (el, pointer_id) {
            let _ = el.release_pointer_capture(pid);
        }
    };

    let on_down = move |event: ev::PointerEvent| {
        if event.button() != 0 {
            return;
        }
        event.prevent_default();

        let container_w = event
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .and_then(|el| {
                let _ = el.set_pointer_capture(event.pointer_id());
                edge.container(&el)
            })
            .map(|parent| parent.get_bounding_client_rect().width())
            .unwrap_or(0.0);

        let (_, min, _) = edge.bounds();
        let max_w = edge.max_for_container(container_w);
        let start_w = edge.signal(layout).get_untracked().clamp(min, max_w);

        drag.set_value(Some((
            event.pointer_id(),
            event.client_x() as f64,
            start_w,
            max_w,
        )));
        dragging.set(true);
        set_resizing(true);
    };

    let on_move = move |event: ev::PointerEvent| {
        let Some((pid, start_x, start_w, max_w)) = drag.get_value() else {
            return;
        };
        if event.pointer_id() != pid {
            return;
        }
        let (_, min, _) = edge.bounds();
        let dx = event.client_x() as f64 - start_x;
        let next = match edge {
            Edge::Rail => start_w + dx,
            Edge::Side => start_w - dx,
        }
        .clamp(min, max_w)
        .round();
        let sig = edge.signal(layout);
        if (sig.get_untracked() - next).abs() >= 0.5 {
            sig.set(next);
        }
    };

    let on_up = move |event: ev::PointerEvent| {
        let el = event
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        finish(el, Some(event.pointer_id()));
    };

    let on_lost = move |_event: ev::PointerEvent| {
        finish(None, None);
    };

    let on_dblclick = move |_| {
        let (default, _, _) = edge.bounds();
        edge.signal(layout).set(default);
        layout.persist();
    };

    let on_keydown = move |event: ev::KeyboardEvent| {
        let (default, min, _) = edge.bounds();
        let max = limit.get_untracked();
        let signal = edge.signal(layout);
        match event.key().as_str() {
            "ArrowLeft" => {
                event.prevent_default();
                let delta = match edge {
                    Edge::Rail => -KEY_STEP,
                    Edge::Side => KEY_STEP,
                };
                signal.update(|w| *w = (w.min(max) + delta).clamp(min, max).round());
                layout.persist();
            }
            "ArrowRight" => {
                event.prevent_default();
                let delta = match edge {
                    Edge::Rail => KEY_STEP,
                    Edge::Side => -KEY_STEP,
                };
                signal.update(|w| *w = (w.min(max) + delta).clamp(min, max).round());
                layout.persist();
            }
            "Home" => {
                event.prevent_default();
                signal.set(default);
                layout.persist();
            }
            _ => {}
        }
    };

    let (class, label) = match edge {
        Edge::Rail => ("resizer resizer--rail", "Resize navigation sidebar"),
        Edge::Side => ("resizer resizer--side", "Resize side panel"),
    };

    view! {
        <div
            class=class
            class:is-dragging=move || dragging.get()
            node_ref=handle
            role="separator"
            aria-valuemin=min
            aria-valuemax=move || limit.get()
            aria-valuenow=move || edge.signal(layout).get().min(limit.get())
            aria-valuetext=move || format!("{:.0} pixels", edge.signal(layout).get().min(limit.get()))
            aria-orientation="vertical"
            aria-label=label
            tabindex="0"
            title="Drag or use arrow keys to resize. Double-click or press Home to reset."
            on:pointerdown=on_down
            on:pointermove=on_move
            on:pointerup=on_up
            on:pointercancel=on_up
            on:lostpointercapture=on_lost
            on:dblclick=on_dblclick
            on:keydown=on_keydown
        />
    }
}

fn read_width(key: &str, default: f64, min: f64, max: f64) -> f64 {
    window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|storage| storage.get_item(key).ok().flatten())
        .and_then(|raw| raw.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(min, max).round())
        .unwrap_or(default)
}

fn save_width(key: &str, value: f64) {
    if let Some(storage) = window().local_storage().ok().flatten() {
        let _ = storage.set_item(key, &format!("{value:.0}"));
    }
}

fn set_css_px(name: &str, value: f64) {
    if let Some(root) = document()
        .document_element()
        .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = root.style().set_property(name, &format!("{value:.0}px"));
    }
}

fn set_resizing(active: bool) {
    if let Some(root) = document().document_element() {
        if active {
            let _ = root.set_attribute("data-resizing", "true");
        } else {
            let _ = root.remove_attribute("data-resizing");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_limits_reserve_a_readable_conversation_without_losing_saved_width() {
        assert_eq!(Edge::Side.max_for_container(701.0), 341.0);
        assert_eq!(Edge::Side.max_for_container(836.0), 476.0);
        assert_eq!(Edge::Side.max_for_container(1200.0), MAX_SIDE);
        assert_eq!(Edge::Rail.max_for_container(861.0), MAX_RAIL);
        assert_eq!(Edge::Side.max_for_container(0.0), MAX_SIDE);
    }
}

pub fn read_switch(key: &str) -> bool {
    window().local_storage().ok().flatten()
        .and_then(|storage| storage.get_item(key).ok().flatten())
        .is_some_and(|value| value == "true")
}

pub fn save_switch(key: &str, value: bool) {
    if let Some(storage) = window().local_storage().ok().flatten() {
        let _ = storage.set_item(key, if value { "true" } else { "false" });
    }
}
