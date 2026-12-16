//! A menu at the pointer, as opened by a right click. Looks are defined in
//! `menu.css`.

use leptos::wasm_bindgen::{JsCast, JsValue};
use leptos::{ev, html, portal::Portal, prelude::*};

use super::{leave_behind, Glyph, Icon};

/// Keep Tab within a blocking surface. Leave ordinary forward/backward
/// navigation to the browser, only handling the wrap at each end.
pub(crate) fn cycle_tab(root: NodeRef<html::Div>, event: &ev::KeyboardEvent) {
    let Some(el) = root.get_untracked() else { return };
    let Ok(candidates) = el.query_selector_all(
        "button, input, textarea, select, a[href], [tabindex]",
    ) else {
        return;
    };
    let mut stops = (0..candidates.length()).filter_map(|index| {
        let node = candidates.item(index)?.dyn_into::<web_sys::HtmlElement>().ok()?;
        (node.tab_index() >= 0
            && !node.has_attribute("disabled")
            && node.offset_width() > 0
            && node.offset_height() > 0)
            .then_some(node)
    });
    let Some(first) = stops.next() else {
        event.prevent_default();
        return;
    };
    let last = stops.next_back().unwrap_or_else(|| first.clone());
    let (edge, to) = if event.shift_key() { (first, last) } else { (last, first) };
    if let Some(active) = document().active_element() {
        if edge.is_same_node(Some(&active)) || el.is_same_node(Some(&active)) {
            event.prevent_default();
            let _ = to.focus();
        }
    }
}

/// Only return to the original control when the overlay really leaves focus
/// stranded. A command that opened another view owns its new focus.
pub(crate) fn return_focus() {
    let trigger = StoredValue::new_local(document().active_element());
    on_cleanup(move || {
        let Some(previous) = trigger.try_get_value().flatten() else { return };
        request_animation_frame(move || {
            let stranded = document().active_element().is_none_or(|el| el.tag_name() == "BODY");
            if stranded && previous.is_connected() {
                if let Ok(el) = previous.dyn_into::<web_sys::HtmlElement>() {
                    let _ = el.focus();
                }
            }
        });
    });
}

/// How close to the edge of the window a menu may come.
const MARGIN: f64 = 8.0;

#[component]
pub fn Menu(
    /// Where it was asked for.
    at: (i32, i32),
    #[prop(into)] label: String,
    /// Changes whenever the menu changes size, so that it is placed again.
    #[prop(into, optional)]
    grown: Signal<bool>,
    /// Opens upward, with the point as its lower edge.
    #[prop(optional)]
    rising: bool,
    /// Holds a panel of its own, which brings its own padding and scrolling.
    #[prop(optional)]
    flush: bool,
    /// Hangs leftward, with the point as its right edge, as under a button at
    /// the end of a header.
    #[prop(optional)]
    align_end: bool,
    on_close: Callback<()>,
    children: ChildrenFn,
) -> impl IntoView {
    let menu = NodeRef::<html::Div>::new();
    leave_behind(menu);
    return_focus();
    let place = RwSignal::new((f64::from(at.0), f64::from(at.1)));
    // Unseen until it has found its place, so it arrives there rather than
    // jumping to it
    let placed = RwSignal::new(false);

    // Keeps it inside the window, and gives it the keyboard
    let settle = move |focus: bool| {
        request_animation_frame(move || {
            let Some(el) = menu.try_get_untracked().flatten() else {
                return;
            };
            let size = el.get_bounding_client_rect();
            let room = |read: Result<JsValue, JsValue>| {
                read.ok().and_then(|v| v.as_f64()).unwrap_or_default()
            };
            let width = room(window().inner_width());
            let height = room(window().inner_height());
            let top = f64::from(at.1) - if rising { size.height() } else { 0.0 };
            let left = f64::from(at.0) - if align_end { size.width() } else { 0.0 };
            place.set((
                left.min(width - size.width() - MARGIN).max(MARGIN),
                top.min(height - size.height() - MARGIN).max(MARGIN),
            ));
            placed.set(true);
            // Something inside may have taken the keyboard already
            if focus && !el.contains(document().active_element().as_deref()) {
                let _ = el.focus();
            }
        });
    };
    Effect::new(move |before: Option<()>| {
        grown.track();
        settle(before.is_none());
    });

    // A menu opened at a large window's edge must stay usable on restore.
    let resized = window_event_listener(ev::resize, move |_| settle(false));
    on_cleanup(move || resized.remove());

    // Up and down walk through whatever can be pressed
    let walk = move |step: i32| {
        let Some(el) = menu.get_untracked() else {
            return;
        };
        let Ok(buttons) = el.query_selector_all("button:not(:disabled)") else {
            return;
        };
        let count = buttons.length() as i32;
        if count == 0 {
            return;
        }
        let focused = document().active_element();
        let here = (0..count).find(|&i| {
            buttons
                .item(i as u32)
                .zip(focused.as_ref())
                .is_some_and(|(button, focused)| focused.is_same_node(Some(&button)))
        });
        let next = match here {
            Some(here) => (here + step).rem_euclid(count),
            None if step > 0 => 0,
            None => count - 1,
        };
        if let Some(button) = buttons
            .item(next as u32)
            .and_then(|node| node.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = button.focus();
        }
    };

    let on_keydown = move |event: ev::KeyboardEvent| {
        if event.is_composing() || event.default_prevented() {
            return;
        }
        let in_input = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|el| {
                let tag = el.tag_name();
                matches!(tag.as_str(), "INPUT" | "TEXTAREA" | "SELECT")
            });
        match event.key().as_str() {
            "Tab" => cycle_tab(menu, &event),
            "Escape" => {
                event.prevent_default();
                event.stop_propagation();
                on_close.run(());
            }
            "ArrowDown" if !in_input => {
                event.prevent_default();
                walk(1);
            }
            "ArrowUp" if !in_input => {
                event.prevent_default();
                walk(-1);
            }
            _ => {}
        }
    };

    view! {
        <Portal>
            <div
                class="menu__scrim"
                aria-hidden="true"
                on:click=move |_| on_close.run(())
                on:contextmenu=move |event: ev::MouseEvent| {
                    event.prevent_default();
                    on_close.run(());
                }
            ></div>
            <div
                class="menu rimmed"
                class=("menu--flush", flush)
                class=("menu--rising", rising)
                class=("menu--end", align_end)
                class:is-placed=move || placed.get()
                node_ref=menu
                role=if flush { "dialog" } else { "menu" }
                tabindex="-1"
                aria-label=label.clone()
                style:left=move || format!("{}px", place.get().0)
                style:top=move || format!("{}px", place.get().1)
                on:keydown=on_keydown
                on:contextmenu=move |event: ev::MouseEvent| event.prevent_default()
            >
                {children()}
            </div>
        </Portal>
    }
}

/// One thing a menu can do.
#[component]
pub fn MenuItem(
    #[prop(into)] label: Signal<String>,
    icon: Glyph,
    on_press: Callback<()>,
) -> impl IntoView {
    view! {
        <button type="button" class="menu__item" role="menuitem" on:click=move |_| on_press.run(())>
            <Icon glyph=icon />
            <span>{move || label.get()}</span>
        </button>
    }
}

/// Hairline separator between logical groups inside a context menu.
#[component]
pub fn MenuSeparator() -> impl IntoView {
    view! { <div class="menu__sep" role="separator"></div> }
}
