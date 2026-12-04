//! How a thread of messages moves. Its layout always lands where it belongs at
//! once; what is seen is then carried there from where it just was. So nothing
//! is squeezed, clipped or scaled on the way, whatever caused the change, and a
//! change that interrupts another simply adds to it.
//!
//! Only bubbles and cards truly change size, when a reply grows out of the sign
//! that it was being written or what they hold changes, and they keep their
//! border all the way.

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

/// Where a piece was last seen on the screen, and what a bubble last said.
const SEEN: &str = "data-at";
const SAID: &str = "data-said";

#[derive(Clone, Copy)]
struct Place {
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
}

impl Place {
    /// Where the layout puts a piece, leaving aside any movement under way.
    /// None while it is not shown.
    fn of(piece: &HtmlElement, thread: &HtmlElement) -> Option<Self> {
        let (mut x, mut y) = (piece.offset_left(), piece.offset_top());
        let mut parent = piece.offset_parent()?;
        while !parent.is_same_node(Some(thread)) {
            let held = parent.dyn_into::<HtmlElement>().ok()?;
            x += held.offset_left() + held.client_left();
            y += held.offset_top() + held.client_top();
            parent = held.offset_parent()?;
        }
        let origin = thread.get_bounding_client_rect();
        let (left, top) = (origin.left() + f64::from(x), origin.top() + f64::from(y));
        Some(Self {
            top,
            bottom: top + f64::from(piece.offset_height()),
            left,
            right: left + f64::from(piece.offset_width()),
        })
    }

    fn read(written: &str) -> Option<Self> {
        let mut sides = written.split(' ').map(|side| side.parse::<f64>().ok());
        Some(Self {
            top: sides.next()??,
            bottom: sides.next()??,
            left: sides.next()??,
            right: sides.next()??,
        })
    }

    fn write(&self) -> String {
        format!("{} {} {} {}", self.top, self.bottom, self.left, self.right)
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

/// How movement is timed, as the stylesheets have it.
struct Timing {
    glide: f64,
    ease: String,
    typing: (String, String),
}

impl Timing {
    /// None where movement is not wanted.
    fn of(thread: &HtmlElement) -> Option<Self> {
        let still = window()
            .match_media("(prefers-reduced-motion: reduce)")
            .ok()
            .flatten()
            .is_some_and(|query| query.matches());
        if still {
            return None;
        }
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
            // Only fails for something that is not an object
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
        // Asked for by name, as `web-sys` still counts it unsettled
        let animate = js_sys::Reflect::get(element, &JsValue::from_str("animate"))
            .and_then(|animate| animate.dyn_into::<js_sys::Function>());
        if let Ok(animate) = animate {
            let _ = animate.call2(element, &frames, &options);
        }
    }

    fn carry(&self, element: &Element, (x, y): (f64, f64)) {
        if x.abs() >= 1.0 || y.abs() >= 1.0 {
            let from = format!("{x}px {y}px");
            self.run(element, &[("translate", &from, "0px 0px")], true);
        }
    }

    /// Opens or closes something with a border from the size it was to the size
    /// it is, border and all. Words in a bubble are held at their full width, so
    /// that they do not reflow on the way.
    fn resize(&self, element: &HtmlElement, (width, height): (&str, &str)) {
        let (wide, tall) = (
            format!("{}px", element.offset_width()),
            format!("{}px", element.offset_height()),
        );
        if let Some(words) = element
            .query_selector(".bubble__words")
            .ok()
            .flatten()
            .and_then(|w| w.dyn_into::<HtmlElement>().ok())
        {
            let full = format!("{}px", words.offset_width());
            self.run(&words, &[("width", &full, &full)], false);
        }
        self.run(
            element,
            &[
                ("width", width, &wide),
                ("height", height, &tall),
                // Free to be smaller than what it holds, only while it moves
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
    (0..found.length())
        .filter_map(|i| found.get(i))
        .filter_map(|node| node.dyn_into().ok())
        .collect()
}

fn seen(piece: &Element) -> Option<Place> {
    piece.get_attribute(SEEN).and_then(|at| Place::read(&at))
}

/// Takes the lines that are going out of the layout and leaves them where they
/// stood, so that the rest can close up at once instead of waiting for them and
/// then shifting again.
fn lift(thread: &HtmlElement) {
    // One that has come back takes its place again
    for line in all(thread, ".line[data-lifted]:not(.is-leaving)") {
        let _ = line.remove_attribute("data-lifted");
        let _ = line.remove_attribute("style");
    }
    let going: Vec<(HtmlElement, Place)> = all(thread, ".line.is-leaving:not([data-lifted])")
        .into_iter()
        .filter_map(|line| seen(&line).map(|at| (line, at)))
        .collect();
    let put = |line: &HtmlElement, property: &str, value: &str| {
        // Only fails for a property that cannot be written
        let _ = line.style().set_property(property, value);
    };
    for (line, at) in &going {
        let _ = line.set_attribute("data-lifted", "");
        put(line, "position", "absolute");
        put(line, "margin", "0");
        put(line, "width", &format!("{}px", at.right - at.left));
    }
    // Only now that they are all out is it known where the thread starts
    let origin = thread.get_bounding_client_rect();
    for (line, at) in &going {
        put(line, "left", &format!("{}px", at.left - origin.left()));
        put(line, "top", &format!("{}px", at.top - origin.top()));
    }
}

/// Sizes what has changed under its border: bubbles with new words, replies that
/// have just taken the place of the sign of writing, and cards that have more or
/// less to show.
fn size(thread: &HtmlElement, timing: Option<&Timing>) {
    for held in all(thread, ".msg__body .bubble, .message-card") {
        let says = held.text_content().unwrap_or_default();
        let said = held.get_attribute(SAID);
        if said.as_ref() != Some(&says) {
            let _ = held.set_attribute(SAID, &says);
        }
        let Some(timing) = timing else { continue };
        let changed = said.as_ref().is_some_and(|said| *said != says);
        let was = seen(&held).filter(|_| changed).map(|was| {
            (
                format!("{}px", was.right - was.left),
                format!("{}px", was.bottom - was.top),
            )
        });
        // A card's border belongs to what is in it
        let bordered = if held.class_list().contains("message-card") {
            held.first_element_child()
                .and_then(|inner| inner.dyn_into::<HtmlElement>().ok())
        } else {
            Some(held.clone())
        };
        let Some(bordered) = bordered else { continue };
        let replying =
            said.is_none() && held.closest(".line.is-replacing").ok().flatten().is_some();
        if replying {
            timing.resize(&bordered, (&timing.typing.0, &timing.typing.1));
        } else if let Some((wide, tall)) = was {
            timing.resize(&bordered, (&wide, &tall));
        }
    }
}

/// Notes where everything is and, if asked to, carries whatever has moved from
/// where it was before.
fn settle(thread: &HtmlElement, moving: bool) {
    let timing = moving.then(|| Timing::of(thread)).flatten();
    // Both before anything is measured, as they change what there is to measure
    if timing.is_some() {
        lift(thread);
    }
    size(thread, timing.as_ref());
    // Whether the line being gone through was already there, how far the last
    // thing above has moved, and the row of reactions
    let mut standing = false;
    let mut above = None;
    let mut row = (0.0, 0.0);
    for piece in all(thread, PIECES) {
        let before = seen(&piece);
        let now = Place::of(&piece, thread);
        match &now {
            Some(place) => {
                let _ = piece.set_attribute(SEEN, &place.write());
            }
            None => {
                let _ = piece.remove_attribute(SEEN);
            }
        }
        let classes = piece.class_list();
        let moved = before.zip(now).map(|(before, now)| now.since(&before));
        if classes.contains("reactions") {
            row = moved.unwrap_or_default();
        }
        let Some(timing) = &timing else { continue };
        if classes.contains("line") {
            standing = before.is_some();
            // A new line comes in step with what makes room for it
            let new = before.is_none()
                && (classes.contains("is-arriving") || classes.contains("is-replacing"));
            if let (true, Some(now)) = (new, now) {
                timing.carry(&piece, (0.0, above.unwrap_or(now.bottom - now.top)));
            }
        } else if let Some((x, y)) = moved {
            if classes.contains("reaction") {
                // Its row carries it part of the way
                timing.carry(&piece, (x - row.0, y - row.1));
            } else {
                if piece.closest(".line.is-leaving").ok().flatten().is_none() {
                    above = Some(y);
                }
                timing.carry(&piece, (x, y));
            }
        } else if standing && now.is_some() && !has_own_entrance(&piece) {
            // Something put into a line that was already there, as a card is
            // where a note opens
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
        // Scrolling moves everything without any of it having changed
        let scrolled = {
            let thread = thread.clone();
            Closure::<dyn FnMut()>::new(move || settle(&thread, false))
        };
        // When what is around the thread takes some of its room, as the line
        // above the composer does, the messages move out of the way. A window
        // being resized is followed exactly, with nothing trailing behind
        let resized = {
            let (thread, scroller) = (thread.clone(), scroller.clone());
            let mut room = Room::of(&scroller);
            Closure::<dyn FnMut()>::new(move || {
                let now = Room::of(&scroller);
                let squeezed = now.height != room.height && now.window == room.window;
                room = now;
                settle(&thread, squeezed);
            })
        };
        let sizes = ResizeObserver::new(resized.as_ref().unchecked_ref()).ok()?;
        let changed = {
            let (thread, sizes) = (thread.clone(), sizes.clone());
            Closure::<dyn FnMut()>::new(move || {
                settle(&thread, true);
                all(&thread, ".line")
                    .iter()
                    .for_each(|line| sizes.observe(line));
            })
        };
        let changes = MutationObserver::new(changed.as_ref().unchecked_ref()).ok()?;
        let wanted = MutationObserverInit::new();
        wanted.set_child_list(true);
        wanted.set_subtree(true);
        wanted.set_character_data(true);
        wanted.set_attributes(true);
        wanted.set_attribute_filter(&js_sys::Array::of1(&JsValue::from_str("class")));

        settle(&thread, false);
        changes.observe_with_options(&thread, &wanted).ok()?;
        sizes.observe(&scroller);
        sizes.observe(&thread);
        all(&thread, ".line")
            .iter()
            .for_each(|line| sizes.observe(line));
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
