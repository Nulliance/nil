//! How a thread of messages moves. Its layout always lands where it belongs at
//! once; what is seen is then carried there from where it just was. So nothing
//! is squeezed, clipped or scaled on the way, whatever caused the change, and a
//! change that interrupts another simply adds to it.
//!
//! Only bubbles and cards truly change size, when a reply grows out of the sign
//! that it was being written or what they hold changes, and they keep their
//! border all the way.
//!
//! Coordinates are kept purely thread-local (offset relative to `thread`), so
//! scrolling never invalidates positions and needs zero scroll listeners.
//! Geometry and text signatures live in JS `WeakMap`s instead of DOM attributes,
//! all layout reads are strictly batched ahead of writes, observers coalesce
//! per animation frame, and off-screen lines are skipped.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use leptos::{
    html,
    prelude::*,
    wasm_bindgen::{closure::Closure, JsCast, JsValue},
};
use web_sys::{
    js_sys, Element, HtmlElement, MutationObserver, MutationObserverInit, ResizeObserver,
};

/// Everything in a thread that is seen to move: the lines, and what is in them.
const PIECES: &str = ".line, .note, .msg__who, .quote, .msg__files, .bubble, .reactions, \
                      .reaction, .msg__face, .msg__edited, .receipt, .message-card";

/// Extra margin above and below the viewport (px) where lines still animate.
const VIEWPORT_MARGIN: f64 = 400.0;

thread_local! {
    static SEEN_MAP: js_sys::WeakMap = js_sys::WeakMap::new();
    static SAID_MAP: js_sys::WeakMap = js_sys::WeakMap::new();
    static OBSERVED_LINES: js_sys::WeakSet = js_sys::WeakSet::new();
    static CACHED_TIMING: RefCell<Option<(f64, Option<Timing>)>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy)]
struct Place {
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
}

impl Place {
    /// Where the layout puts a piece in thread-local coordinates (invariant under
    /// scrolling, and zero `getBoundingClientRect` calls!). None while hidden.
    fn of(piece: &HtmlElement, thread: &HtmlElement) -> Option<Self> {
        let (mut x, mut y) = (piece.offset_left(), piece.offset_top());
        let mut parent = piece.offset_parent()?;
        while !parent.is_same_node(Some(thread)) {
            let held = parent.dyn_into::<HtmlElement>().ok()?;
            x += held.offset_left() + held.client_left();
            y += held.offset_top() + held.client_top();
            parent = held.offset_parent()?;
        }
        let left = f64::from(x);
        let top = f64::from(y);
        Some(Self {
            top,
            bottom: top + f64::from(piece.offset_height()),
            left,
            right: left + f64::from(piece.offset_width()),
        })
    }

    fn to_js(&self) -> JsValue {
        let arr = js_sys::Array::new_with_length(4);
        arr.set(0, JsValue::from_f64(self.top));
        arr.set(1, JsValue::from_f64(self.bottom));
        arr.set(2, JsValue::from_f64(self.left));
        arr.set(3, JsValue::from_f64(self.right));
        arr.into()
    }

    fn from_js(val: JsValue) -> Option<Self> {
        let arr = val.dyn_into::<js_sys::Array>().ok()?;
        Some(Self {
            top: arr.get(0).as_f64()?,
            bottom: arr.get(1).as_f64()?,
            left: arr.get(2).as_f64()?,
            right: arr.get(3).as_f64()?,
        })
    }

    fn shifted(self, dx: f64, dy: f64) -> Self {
        Self {
            top: self.top + dy,
            bottom: self.bottom + dy,
            left: self.left + dx,
            right: self.right + dx,
        }
    }

    /// How far back it has to start to be where it was. Of two opposite sides
    /// the one that moved less tells, so that growing is not taken for moving.
    fn since(&self, before: &Self) -> (f64, f64) {
        let less = |a: f64, b: f64| if a.abs() <= b.abs() { a } else { b };
        (
            less(before.left - self.left, before.right - self.right),
            less(before.top - self.top, before.bottom - self.bottom),
        )
    }
}

/// Fast FNV-1a 64-bit signature of a text string (stored in `SAID_MAP` as f64
/// pair `[len, hash]` so we never copy entire messages into DOM attributes).
fn text_signature(s: &str) -> (f64, f64) {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    (s.len() as f64, (hash & 0x001f_ffff_ffff_ffff) as f64)
}

fn get_said(el: &Element) -> Option<(f64, f64)> {
    let obj: &js_sys::Object = el.unchecked_ref();
    let val = SAID_MAP.with(|m| m.get(obj));
    if val.is_undefined() {
        return None;
    }
    let arr = val.dyn_into::<js_sys::Array>().ok()?;
    Some((arr.get(0).as_f64()?, arr.get(1).as_f64()?))
}

fn set_said(el: &Element, sig: (f64, f64)) {
    let obj: &js_sys::Object = el.unchecked_ref();
    let arr = js_sys::Array::of2(&JsValue::from_f64(sig.0), &JsValue::from_f64(sig.1));
    SAID_MAP.with(|m| {
        m.set(obj, &arr);
    });
}

fn seen(piece: &Element) -> Option<Place> {
    let obj: &js_sys::Object = piece.unchecked_ref();
    let val = SEEN_MAP.with(|m| m.get(obj));
    if val.is_undefined() {
        None
    } else {
        Place::from_js(val)
    }
}

fn set_seen(piece: &Element, place: Option<Place>) {
    let obj: &js_sys::Object = piece.unchecked_ref();
    SEEN_MAP.with(|m| match place {
        Some(p) => {
            m.set(obj, &p.to_js());
        }
        None => {
            m.delete(obj);
        }
    });
}

/// How movement is timed, as the stylesheets have it.
#[derive(Clone)]
struct Timing {
    glide: f64,
    ease: String,
    typing: (String, String),
}

impl Timing {
    /// None where movement is not wanted. Cached briefly to avoid calling
    /// `getComputedStyle` on every mutation.
    fn of(thread: &HtmlElement) -> Option<Self> {
        if super::motion::prefers_reduced_motion() {
            return None;
        }
        let now = js_sys::Date::now();
        let cached = CACHED_TIMING.with(|cell| {
            let guard = cell.borrow();
            guard
                .as_ref()
                .filter(|(at, _)| now - *at < 2000.0)
                .map(|(_, t)| t.clone())
        });
        if let Some(hit) = cached {
            return hit;
        }
        let computed = Self::read_uncached(thread);
        CACHED_TIMING.with(|cell| {
            *cell.borrow_mut() = Some((now, computed.clone()));
        });
        computed
    }

    fn read_uncached(thread: &HtmlElement) -> Option<Self> {
        let style = window().get_computed_style(thread).ok().flatten()?;
        let token = |name: &str| {
            style
                .get_property_value(name)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let glide = token("--glide")?;
        let glide = match glide.strip_suffix("ms") {
            Some(millis) => millis.parse().ok()?,
            None => glide.strip_suffix('s')?.parse::<f64>().ok()? * 1000.0,
        };
        Some(Self {
            glide,
            ease: token("--ease")?,
            typing: (token("--typing-width")?, token("--typing-height")?),
        })
    }

    /// Moves a property of an element from one value to another.
    fn run(&self, element: &Element, changes: &[(&str, &str, &str)], adding: bool) {
        let set = |of: &js_sys::Object, name: &str, value: &JsValue| {
            let _ = js_sys::Reflect::set(of, &JsValue::from_str(name), value);
        };
        let frames = js_sys::Object::new();
        for (property, from, to) in changes {
            let ends = js_sys::Array::of2(&JsValue::from_str(from), &JsValue::from_str(to));
            set(&frames, property, &ends);
        }
        let options = js_sys::Object::new();
        set(&options, "duration", &JsValue::from_f64(self.glide));
        set(&options, "easing", &JsValue::from_str(&self.ease));
        if adding {
            set(&options, "composite", &JsValue::from_str("add"));
        }
        let animate = js_sys::Reflect::get(element, &JsValue::from_str("animate"))
            .and_then(|animate| animate.dyn_into::<js_sys::Function>());
        if let Ok(animate) = animate {
            let _ = animate.call2(element, &frames, &options);
        }
    }

    fn carry(&self, element: &Element, (x, y): (f64, f64)) {
        if x.abs() >= 1.0 || y.abs() >= 1.0 {
            let from = format!("{x:.1}px {y:.1}px");
            self.run(element, &[("translate", &from, "0px 0px")], true);
        }
    }

    fn resize_measured(
        &self,
        element: &HtmlElement,
        from: (&str, &str),
        to: (i32, i32),
        words: Option<(HtmlElement, i32)>,
    ) {
        let wide = format!("{}px", to.0);
        let tall = format!("{}px", to.1);
        if let Some((w_el, w_px)) = words {
            let full = format!("{w_px}px");
            self.run(&w_el, &[("width", &full, &full)], false);
        }
        self.run(
            element,
            &[
                ("width", from.0, &wide),
                ("height", from.1, &tall),
                ("minHeight", "0px", "0px"),
                ("overflow", "clip", "clip"),
            ],
            false,
        );
    }

    fn fade_in(&self, element: &Element) {
        self.run(element, &[("opacity", "0", "1")], false);
    }
}

fn all(within: &Element, selector: &str) -> Vec<HtmlElement> {
    let Ok(found) = within.query_selector_all(selector) else {
        return Vec::new();
    };
    let len = found.length();
    let mut out = Vec::with_capacity(len as usize);
    for i in 0..len {
        if let Some(el) = found.get(i).and_then(|node| node.dyn_into().ok()) {
            out.push(el);
        }
    }
    out
}

fn thread_origin(thread: &HtmlElement) -> (f64, f64) {
    let rect = thread.get_bounding_client_rect();
    (rect.left(), rect.top())
}

/// Takes the lines that are going out of the layout and leaves them where they
/// stood, so that the rest can close up at once instead of waiting for them and
/// then shifting again.
fn lift(thread: &HtmlElement, prev_origin: (f64, f64)) {
    // One that has come back takes its place again
    for line in all(thread, ".line[data-lifted]:not(.is-leaving)") {
        let _ = line.remove_attribute("data-lifted");
        let _ = line.remove_attribute("style");
    }
    let going: Vec<(HtmlElement, Place)> = all(thread, ".line.is-leaving:not([data-lifted])")
        .into_iter()
        .filter_map(|line| seen(&line).map(|at| (line, at)))
        .collect();
    if going.is_empty() {
        return;
    }
    let put = |line: &HtmlElement, property: &str, value: &str| {
        let _ = line.style().set_property(property, value);
    };
    for (line, at) in &going {
        let _ = line.set_attribute("data-lifted", "");
        put(line, "position", "absolute");
        put(line, "margin", "0");
        put(line, "width", &format!("{}px", at.right - at.left));
    }
    // Only now that they are all out is it known where the thread starts
    let origin = thread_origin(thread);
    for (line, at) in &going {
        put(line, "left", &format!("{}px", prev_origin.0 + at.left - origin.0));
        put(line, "top", &format!("{}px", prev_origin.1 + at.top - origin.1));
    }
}

/// Sizes what has changed under its border: bubbles with new words, replies that
/// have just taken the place of the sign of writing, and cards that have more or
/// less to show. Strictly batches all layout reads before any animations start.
fn size(
    thread: &HtmlElement,
    timing: Option<&Timing>,
    vis_range: Option<(f64, f64)>,
    prev_origin: (f64, f64),
) {
    enum ResizeOp {
        Typing(HtmlElement, (i32, i32), Option<(HtmlElement, i32)>),
        From(
            HtmlElement,
            String,
            String,
            (i32, i32),
            Option<(HtmlElement, i32)>,
        ),
    }

    let mut ops = Vec::new();
    for held in all(thread, ".msg__body .bubble, .message-card") {
        // Skip live streaming bubbles while tokens are arriving at 60fps
        if held.query_selector(".stream").ok().flatten().is_some() {
            continue;
        }
        let says = held.text_content().unwrap_or_default();
        let sig = text_signature(&says);
        let prev_sig = get_said(&held);
        if prev_sig != Some(sig) {
            set_said(&held, sig);
        }
        let Some(_) = timing else { continue };
        let changed = prev_sig.is_some_and(|old| old != sig);
        let prev_place = seen(&held);
        if let (Some((lo, hi)), Some(p)) = (vis_range, prev_place) {
            if prev_origin.1 + p.bottom < lo || prev_origin.1 + p.top > hi {
                continue;
            }
        }
        let bordered = if held.class_list().contains("message-card") {
            held.first_element_child()
                .and_then(|inner| inner.dyn_into::<HtmlElement>().ok())
        } else {
            Some(held.clone())
        };
        let Some(bordered) = bordered else { continue };
        let replying =
            prev_sig.is_none() && held.closest(".line.is-replacing").ok().flatten().is_some();
        if replying || (changed && prev_place.is_some()) {
            let to = (bordered.offset_width(), bordered.offset_height());
            let words = bordered
                .query_selector(".bubble__words")
                .ok()
                .flatten()
                .and_then(|w| w.dyn_into::<HtmlElement>().ok())
                .map(|w| {
                    let px = w.offset_width();
                    (w, px)
                });
            if replying {
                ops.push(ResizeOp::Typing(bordered, to, words));
            } else if let Some(was) = prev_place {
                ops.push(ResizeOp::From(
                    bordered,
                    format!("{}px", was.right - was.left),
                    format!("{}px", was.bottom - was.top),
                    to,
                    words,
                ));
            }
        }
    }

    if let Some(timing) = timing {
        for op in ops {
            match op {
                ResizeOp::Typing(el, to, words) => {
                    timing.resize_measured(&el, (&timing.typing.0, &timing.typing.1), to, words);
                }
                ResizeOp::From(el, w, h, to, words) => {
                    timing.resize_measured(&el, (&w, &h), to, words);
                }
            }
        }
    }
}

/// Notes where everything is and, if asked to, carries whatever has moved from
/// where it was before. All layout reads finish in Pass 1 before any animations
/// are triggered in Pass 2 — zero forced synchronous layouts!
fn settle(
    thread: &HtmlElement,
    scroller: &Element,
    last_origin: &Cell<(f64, f64)>,
    moving: bool,
) {
    // Hidden (e.g. cached in background LRU tab): do zero work
    if thread.offset_height() == 0 {
        return;
    }
    let prev_origin = last_origin.get();
    let timing = moving.then(|| Timing::of(thread)).flatten();
    let vis_range = if moving {
        let rect = scroller.get_bounding_client_rect();
        Some((rect.top() - VIEWPORT_MARGIN, rect.bottom() + VIEWPORT_MARGIN))
    } else {
        None
    };

    // Lift & size before measuring final coordinates
    if timing.is_some() {
        lift(thread, prev_origin);
    }
    size(thread, timing.as_ref(), vis_range, prev_origin);

    // Pass 1: Read thread origin ONCE + all thread-local geometry with ZERO DOM writes
    let cur_origin = thread_origin(thread);
    last_origin.set(cur_origin);
    let shift = (cur_origin.0 - prev_origin.0, cur_origin.1 - prev_origin.1);

    let pieces = all(thread, PIECES);
    let mut measured: Vec<(HtmlElement, Option<Place>, Option<Place>)> =
        Vec::with_capacity(pieces.len());
    for piece in pieces {
        let before = seen(&piece);
        let now = Place::of(&piece, thread);
        set_seen(&piece, now);
        measured.push((piece, before, now));
    }

    // Pass 2: Start Web Animations only for visible/near-viewport pieces that moved
    let Some(timing) = &timing else { return };
    let mut standing = false;
    let mut above = None;
    let mut row = (0.0, 0.0);
    for (piece, before, now) in measured {
        let in_view = match (vis_range, now, before) {
            (Some((lo, hi)), Some(p), _) => {
                cur_origin.1 + p.bottom >= lo && cur_origin.1 + p.top <= hi
            }
            (Some((lo, hi)), None, Some(p)) => {
                prev_origin.1 + p.bottom >= lo && prev_origin.1 + p.top <= hi
            }
            _ => true,
        };
        let classes = piece.class_list();
        let moved = before
            .zip(now)
            .map(|(b, n)| n.since(&b.shifted(-shift.0, -shift.1)));
        if classes.contains("reactions") {
            row = moved.unwrap_or_default();
        }
        if classes.contains("line") {
            standing = before.is_some();
            if in_view {
                let new = before.is_none()
                    && (classes.contains("is-arriving") || classes.contains("is-replacing"));
                if let (true, Some(now)) = (new, now) {
                    timing.carry(&piece, (0.0, above.unwrap_or(now.bottom - now.top)));
                }
            }
        } else if !in_view {
            continue;
        } else if let Some((x, y)) = moved {
            if classes.contains("reaction") {
                timing.carry(&piece, (x - row.0, y - row.1));
            } else {
                if piece.closest(".line.is-leaving").ok().flatten().is_none() {
                    above = Some(y);
                }
                timing.carry(&piece, (x, y));
            }
        } else if standing && now.is_some() && !has_own_entrance(&piece) {
            timing.fade_in(&piece);
        }
    }
}

/// The room a thread has: its own height, and the size of the window.
#[derive(PartialEq)]
struct Room {
    height: i32,
    window: (i32, i32),
}

impl Room {
    fn of(scroller: &Element) -> Self {
        let window = document()
            .document_element()
            .map_or((0, 0), |page| (page.client_width(), page.client_height()));
        Self {
            height: scroller.client_height(),
            window,
        }
    }
}

/// Reactions and receipts come in as the stylesheets say.
fn has_own_entrance(piece: &Element) -> bool {
    let classes = piece.class_list();
    ["reactions", "reaction", "receipt"]
        .iter()
        .any(|class| classes.contains(class))
}

fn observe_new_lines(thread: &HtmlElement, sizes: &ResizeObserver) {
    for line in all(thread, ".line") {
        let obj: &js_sys::Object = line.unchecked_ref();
        let already = OBSERVED_LINES.with(|set| set.has(obj));
        if !already {
            OBSERVED_LINES.with(|set| {
                set.add(obj);
            });
            sizes.observe(&line);
        }
    }
}

/// The watch kept on a thread. Dropping it ends it.
struct Watch {
    changes: MutationObserver,
    sizes: ResizeObserver,
    scroller: Element,
    _changed: Closure<dyn FnMut()>,
    _resized: Closure<dyn FnMut()>,
    scrolled: Closure<dyn FnMut()>,
}

impl Watch {
    fn on(thread: HtmlElement) -> Option<Self> {
        let scroller = thread.parent_element()?;
        let last_origin = Rc::new(Cell::new(thread_origin(&thread)));

        // O(1) scroll handler: updates only the thread's viewport origin (zero
        // DOM queries or loops) so column-reverse upward growth is distinguished
        // from scrolling without per-piece scroll work.
        let scrolled = {
            let (thread, last_origin) = (thread.clone(), last_origin.clone());
            Closure::<dyn FnMut()>::new(move || {
                if thread.offset_height() > 0 {
                    last_origin.set(thread_origin(&thread));
                }
            })
        };

        // Run synchronously in ResizeObserver (already fires once per frame
        // right before paint) so FLIP measurements never lag a frame behind.
        let resized = {
            let (thread, scroller, last_origin) =
                (thread.clone(), scroller.clone(), last_origin.clone());
            let mut room = Room::of(&scroller);
            Closure::<dyn FnMut()>::new(move || {
                let now = Room::of(&scroller);
                let squeezed = now.height != room.height && now.window == room.window;
                room = now;
                settle(&thread, &scroller, &last_origin, squeezed);
            })
        };
        let sizes = ResizeObserver::new(resized.as_ref().unchecked_ref()).ok()?;

        // Run synchronously in MutationObserver (fires as a microtask before
        // paint) so resize/carry WAAPI animations attach before frame 1 paints
        // and never measure mid-transition `.disclose` heights.
        let changed = {
            let (thread, scroller, sizes, last_origin) = (
                thread.clone(),
                scroller.clone(),
                sizes.clone(),
                last_origin.clone(),
            );
            Closure::<dyn FnMut()>::new(move || {
                settle(&thread, &scroller, &last_origin, true);
                observe_new_lines(&thread, &sizes);
            })
        };
        let changes = MutationObserver::new(changed.as_ref().unchecked_ref()).ok()?;
        let wanted = MutationObserverInit::new();
        wanted.set_child_list(true);
        wanted.set_subtree(true);
        wanted.set_character_data(true);
        wanted.set_attributes(true);
        wanted.set_attribute_filter(&js_sys::Array::of1(&JsValue::from_str("class")));

        settle(&thread, &scroller, &last_origin, false);
        changes.observe_with_options(&thread, &wanted).ok()?;
        sizes.observe(&scroller);
        sizes.observe(&thread);
        observe_new_lines(&thread, &sizes);
        scroller
            .add_event_listener_with_callback("scroll", scrolled.as_ref().unchecked_ref())
            .ok()?;
        Some(Self {
            changes,
            sizes,
            scroller,
            _changed: changed,
            _resized: resized,
            scrolled,
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.changes.disconnect();
        self.sizes.disconnect();
        let _ = self
            .scroller
            .remove_event_listener_with_callback("scroll", self.scrolled.as_ref().unchecked_ref());
    }
}

/// Keeps a thread moving smoothly for as long as the view that asks is there.
/// The element has to be positioned, as what is in it is measured from it.
pub fn glide(thread: NodeRef<html::Div>) {
    let watch = StoredValue::new_local(None::<Watch>);
    Effect::new(move |_| {
        if let Some(thread) = thread.get() {
            watch.set_value(Watch::on(thread.into()));
        }
    });
}
