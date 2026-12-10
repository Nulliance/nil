//! Things come from somewhere and go somewhere. This keeps the members of a
//! changing list on screen long enough to do both, and says which each is doing.
//! The movement itself is in the stylesheets.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use leptos::{
    html,
    leptos_dom::helpers::set_timeout,
    prelude::*,
    wasm_bindgen::{closure::Closure, JsCast, JsValue},
};
use send_wrapper::SendWrapper;
use web_sys::js_sys::{Function, Promise, Reflect};

/// Where a member of a list stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Resting,
    Arriving,
    /// Arriving where another was, and growing out of it.
    Replacing,
    Leaving,
}

/// A little longer than `--glide` and `--leave`, so that nothing is cut short.
const ARRIVAL: Duration = Duration::from_millis(420);
const DEPARTURE: Duration = Duration::from_millis(230);

/// What a list shows once its members are `now`, given what it was showing.
/// Whatever has gone stays where it stood until it has left, unless a newcomer
/// takes its place.
fn merge<K: Clone + PartialEq>(
    shown: &[(K, Phase)],
    now: &[K],
    replaces: fn(&K, &K) -> bool,
) -> Vec<(K, Phase)> {
    let mut gone: Vec<(K, Phase)> = shown
        .iter()
        .filter(|(key, _)| !now.contains(key))
        .cloned()
        .collect();
    let mut next: Vec<(K, Phase)> = now
        .iter()
        .map(|key| {
            let phase = match shown.iter().find(|(had, _)| had == key) {
                Some((_, Phase::Leaving)) => Phase::Resting,
                Some((_, phase)) => *phase,
                None => match gone
                    .iter()
                    .position(|(old, phase)| *phase != Phase::Leaving && replaces(old, key))
                {
                    Some(place) => {
                        gone.remove(place);
                        Phase::Replacing
                    }
                    None => Phase::Arriving,
                },
            };
            (key.clone(), phase)
        })
        .collect();
    for (key, _) in gone {
        let place = shown
            .iter()
            .take_while(|(had, _)| *had != key)
            .filter_map(|(had, _)| next.iter().position(|(kept, _)| kept == had))
            .last()
            .map_or(0, |before| before + 1);
        next.insert(place, (key, Phase::Leaving));
    }
    next
}

/// Follows the members of a list. What is there to begin with is simply there:
/// only later changes move.
pub fn presence<K>(keys: Memo<Vec<K>>, replaces: fn(&K, &K) -> bool) -> RwSignal<Vec<(K, Phase)>>
where
    K: Clone + PartialEq + Send + Sync + 'static,
{
    let shown = RwSignal::new(
        keys.get_untracked()
            .into_iter()
            .map(|key| (key, Phase::Resting))
            .collect::<Vec<_>>(),
    );
    Effect::new(move |_| {
        let now = keys.get();
        let before = shown.get_untracked();
        let after = merge(&before, &now, replaces);
        if after == before {
            return;
        }
        let newly = |wanted: fn(Phase) -> bool| -> Vec<K> {
            after
                .iter()
                .filter(|item| wanted(item.1) && !before.contains(item))
                .map(|item| item.0.clone())
                .collect()
        };
        let arrived = newly(|phase| matches!(phase, Phase::Arriving | Phase::Replacing));
        let left = newly(|phase| phase == Phase::Leaving);
        shown.set(after);
        if !arrived.is_empty() {
            set_timeout(
                move || {
                    shown.try_update(|all| {
                        for (key, phase) in all {
                            if *phase != Phase::Leaving && arrived.contains(key) {
                                *phase = Phase::Resting;
                            }
                        }
                    });
                },
                ARRIVAL,
            );
        }
        if !left.is_empty() {
            set_timeout(
                move || {
                    shown.try_update(|all| {
                        all.retain(|(key, phase)| *phase != Phase::Leaving || !left.contains(key));
                    });
                },
                DEPARTURE,
            );
        }
    });
    shown
}

/// Where one member stands, as it changes.
pub fn phase_of<K>(shown: RwSignal<Vec<(K, Phase)>>, key: K) -> Memo<Phase>
where
    K: Clone + PartialEq + Send + Sync + 'static,
{
    Memo::new(move |_| {
        shown.with(|all| {
            all.iter()
                .find(|(had, _)| *had == key)
                .map_or(Phase::Leaving, |(_, phase)| *phase)
        })
    })
}

/// Whether the person has asked for less movement. Cached via a single
/// `MediaQueryList` listener so transitions, menus, and `glide` never re-parse
/// the media query on every interaction.
pub(crate) fn prefers_reduced_motion() -> bool {
    thread_local! {
        static REDUCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }
    REDUCED.with(|cell| {
        if let Some(val) = cell.get() {
            return val;
        }
        let query = window()
            .match_media("(prefers-reduced-motion: reduce)")
            .ok()
            .flatten();
        let initial = query.as_ref().is_some_and(|q| q.matches());
        cell.set(Some(initial));
        if let Some(query) = query {
            let on_change = Closure::<dyn FnMut(web_sys::MediaQueryListEvent)>::new(
                move |event: web_sys::MediaQueryListEvent| {
                    REDUCED.with(|c| c.set(Some(event.matches())));
                },
            );
            query.set_onchange(Some(on_change.as_ref().unchecked_ref()));
            on_change.forget();
        }
        initial
    })
}

fn still() -> bool {
    prefers_reduced_motion()
}

/// Makes a change that swaps what a page shows, with the old page fading out as
/// the new one fades in (`::view-transition-*` in `app.css`). Where the webview
/// cannot, or less movement is asked for, the change is simply made.
pub fn transition(change: impl FnOnce() + 'static) {
    let doc = document();
    let start = Reflect::get(&doc, &"startViewTransition".into())
        .ok()
        .and_then(|f| f.dyn_into::<Function>().ok());
    let Some(start) = start.filter(|_| !still()) else {
        change();
        return;
    };
    // Leptos redraws in microtasks, and those all run before the browser takes
    // its picture of the new page, so the change is done as soon as it is made
    let update = Closure::once_into_js(move || {
        change();
        Promise::resolve(&JsValue::NULL)
    });
    // Should the call fail, the change has still been made inside `update`
    let _ = start.call1(&doc, &update);
}

/// Lets something that floats over the page (a menu, a finder) leave rather
/// than vanish: when it is taken away, a still copy of it stays where it was
/// and fades (`.is-leaving` in the stylesheets), then goes.
pub fn leave_behind(node: NodeRef<html::Div>) {
    let kept: Arc<Mutex<Option<SendWrapper<web_sys::Element>>>> = Arc::default();
    let keep = Arc::clone(&kept);
    Effect::new(move |_| {
        if let Some(el) = node.get() {
            if let Ok(mut slot) = keep.lock() {
                *slot = Some(SendWrapper::new(el.unchecked_into()));
            }
        }
    });
    on_cleanup(move || {
        let Some(el) = kept.lock().ok().and_then(|mut slot| slot.take()) else {
            return;
        };
        if still() {
            return;
        }
        let el = el.take();
        let Ok(copy) = el.clone_node_with_deep(true) else {
            return;
        };
        let copy: web_sys::Element = copy.unchecked_into();
        // Fields hold what was typed as a property, which a copy does not take
        if let (Ok(from), Ok(to)) = (
            el.query_selector_all("input, textarea"),
            copy.query_selector_all("input, textarea"),
        ) {
            for i in 0..from.length().min(to.length()) {
                if let (Some(a), Some(b)) = (from.item(i), to.item(i)) {
                    if let Some(value) = Reflect::get(&a, &"value".into()).ok() {
                        let _ = Reflect::set(&b, &"value".into(), &value);
                    }
                }
            }
        }
        let _ = copy.class_list().add_1("is-leaving");
        let _ = copy.set_attribute("aria-hidden", "true");
        let _ = copy.set_attribute("inert", "");
        copy.remove_attribute("id").ok();
        let Some(body) = document().body() else {
            return;
        };
        if body.append_child(&copy).is_ok() {
            set_timeout(move || copy.remove(), DEPARTURE);
        }
    });
}

/// Shows its children when `when` holds, growing open and folding shut rather
/// than appearing and vanishing (`.disclose` in `base.css`).
#[component]
pub fn Disclose(#[prop(into)] when: Signal<bool>, children: ChildrenFn) -> impl IntoView {
    let mounted = RwSignal::new(when.get_untracked());
    let leaving = RwSignal::new(false);
    // Each change has a number, so a close that is overtaken does not finish
    let turn = StoredValue::new(0u32);
    Effect::new(move |before: Option<bool>| {
        let open = when.get();
        if before.is_none() || before == Some(open) {
            return open;
        }
        turn.update_value(|t| *t = t.wrapping_add(1));
        if open {
            leaving.set(false);
            mounted.set(true);
        } else if mounted.get_untracked() {
            leaving.set(true);
            let mine = turn.get_value();
            set_timeout(
                move || {
                    if turn.try_get_value() == Some(mine) {
                        mounted.try_set(false);
                        leaving.try_set(false);
                    }
                },
                DEPARTURE,
            );
        }
        open
    });
    view! {
        <Show when=move || mounted.get()>
            <div class="disclose" class:is-leaving=move || leaving.get()>
                {children()}
            </div>
        </Show>
    }
}

/// Words that change where they stand, each new reading settling into place.
#[component]
pub fn Changing(#[prop(into)] value: Signal<String>) -> impl IntoView {
    let untouched = StoredValue::new(true);
    view! {
        <For each=move || [value.get()] key=|reading| reading.clone() let:reading>
            {
                let new = !untouched.get_value();
                untouched.set_value(false);
                view! { <span class="changing" class=("is-new", new)>{reading}</span> }
            }
        </For>
    }
}

#[cfg(test)]
mod tests {
    use super::{merge, Phase::*};

    fn never(_: &u8, _: &u8) -> bool {
        false
    }

    #[test]
    fn newcomers_arrive_and_the_rest_stay_put() {
        let shown = [(1, Resting)];
        assert_eq!(merge(&shown, &[1, 2], never), [(1, Resting), (2, Arriving)]);
    }

    #[test]
    fn what_has_gone_leaves_from_where_it_stood() {
        let shown = [(1, Resting), (2, Resting), (3, Resting)];
        assert_eq!(
            merge(&shown, &[1, 3], never),
            [(1, Resting), (2, Leaving), (3, Resting)]
        );
        assert_eq!(
            merge(&shown, &[3], never),
            [(1, Leaving), (2, Leaving), (3, Resting)]
        );
    }

    #[test]
    fn coming_back_stops_the_leaving() {
        let shown = [(1, Leaving), (2, Resting)];
        assert_eq!(merge(&shown, &[1, 2], never), [(1, Resting), (2, Resting)]);
    }

    #[test]
    fn a_successor_takes_the_place_of_what_it_replaces() {
        let shown = [(1, Resting), (9, Arriving)];
        let replaces = |old: &u8, new: &u8| *old == 9 && *new == 2;
        assert_eq!(
            merge(&shown, &[1, 2, 8], replaces),
            [(1, Resting), (2, Replacing), (8, Arriving)]
        );
    }
}
