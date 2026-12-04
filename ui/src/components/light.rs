use leptos::{ev, wasm_bindgen::JsCast};

/// Hands the pointer position to CSS, which draws the highlights there.
pub fn follow_pointer(event: ev::PointerEvent) {
    let Some(element) = event
        .current_target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    let rect = element.get_bounding_client_rect();
    let x = f64::from(event.client_x()) - rect.left();
    let y = f64::from(event.client_y()) - rect.top();
    let style = web_sys::HtmlElement::style(&element);
    let _ = style.set_property("--mx", &format!("{x}px"));
    let _ = style.set_property("--my", &format!("{y}px"));
}
