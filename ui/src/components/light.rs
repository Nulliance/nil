use std::cell::RefCell;

use leptos::{ev, prelude::request_animation_frame, wasm_bindgen::JsCast};

struct PendingPointer {
    el: web_sys::HtmlElement,
    client_x: f64,
    client_y: f64,
}

thread_local! {
    static QUEUE: RefCell<Vec<PendingPointer>> = const { RefCell::new(Vec::new()) };
    static SCHEDULED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Hands the pointer position to CSS, which draws the highlights there.
/// Coalesces into a single rAF with strict READ-then-WRITE batching so nested
/// bubbling targets (e.g. Button inside Panel/Composer) never trigger forced
/// synchronous layouts, and work is capped at display refresh rate.
pub fn follow_pointer(event: ev::PointerEvent) {
    let Some(element) = event
        .current_target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    let cx = f64::from(event.client_x());
    let cy = f64::from(event.client_y());
    QUEUE.with(|q| {
        let mut q = q.borrow_mut();
        if let Some(existing) = q.iter_mut().find(|p| p.el.is_same_node(Some(&element))) {
            existing.client_x = cx;
            existing.client_y = cy;
        } else {
            q.push(PendingPointer {
                el: element,
                client_x: cx,
                client_y: cy,
            });
        }
    });
    if !SCHEDULED.with(|s| s.replace(true)) {
        request_animation_frame(|| {
            SCHEDULED.with(|s| s.set(false));
            let batch = QUEUE.with(|q| std::mem::take(&mut *q.borrow_mut()));
            if batch.is_empty() {
                return;
            }
            // Pass 1: all layout reads together
            let coords: Vec<(web_sys::HtmlElement, f64, f64)> = batch
                .into_iter()
                .map(|p| {
                    let rect = p.el.get_bounding_client_rect();
                    (p.el, p.client_x - rect.left(), p.client_y - rect.top())
                })
                .collect();
            // Pass 2: all style writes together
            for (el, x, y) in coords {
                let style = web_sys::HtmlElement::style(&el);
                let _ = style.set_property("--mx", &format!("{x:.1}px"));
                let _ = style.set_property("--my", &format!("{y:.1}px"));
            }
        });
    }
}
