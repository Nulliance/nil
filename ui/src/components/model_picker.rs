//! Which model answers: a button that names it, and a list to choose from,
//! with favorites and one tab for each provider. Looks are defined in
//! `model_picker.css`.

use leptos::leptos_dom::helpers::WindowListenerHandle;
use leptos::{ev, html, prelude::*, wasm_bindgen::JsCast};
use web_sys::{ScrollIntoViewOptions, ScrollLogicalPosition};

use super::{light::follow_pointer, Glyph, Icon, Kbd, Menu, TextField};
use crate::backend::{ReasoningEffort, REASONING_EFFORTS};

/// A maker's logo, kept in `logos`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Brand {
    pub file: &'static str,
    /// Drawn in one color, so it takes the color of the words around it.
    pub plain: bool,
}

/// Who runs a model.
#[derive(Clone, PartialEq, Eq)]
pub struct Provider {
    pub name: String,
    /// None is this machine, which is no one's brand.
    pub brand: Option<Brand>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
    /// Who made it, whoever runs it. None falls back to the local machine icon.
    pub maker: Option<Brand>,
    pub provider: Provider,
    /// How hard it can be asked to think, least first; empty where that
    /// cannot be chosen.
    pub efforts: &'static [ReasoningEffort],
}

/// What can be chosen, what is, and what is kept to hand.
#[derive(Clone, Copy)]
pub struct ModelChoice {
    /// Models available to pick (built-in, discovered local, and custom).
    pub models: Signal<Vec<Model>>,
    pub chosen: RwSignal<String>,
    /// In the order they were kept.
    pub favorites: RwSignal<Vec<String>>,
    /// Provider names in the order the rail shows them, as the person arranged
    /// them. Providers not listed follow in their natural order.
    pub provider_order: RwSignal<Vec<String>>,
    /// How hard models think, one setting for every model that can be asked.
    pub effort: Signal<ReasoningEffort>,
    pub set_effort: Callback<ReasoningEffort>,
}

/// What an effort is called.
fn effort_name(effort: ReasoningEffort) -> &'static str {
    REASONING_EFFORTS
        .iter()
        .find(|(_, e)| *e == effort)
        .map_or("", |(name, _)| *name)
}

impl ModelChoice {
    /// The effort the chosen model runs at, if it can be asked for one. A
    /// model that cannot go as low as the setting runs at its least.
    fn effort_now(&self) -> Option<ReasoningEffort> {
        let levels = self.current().efforts;
        let set = self.effort.get();
        if levels.contains(&set) {
            Some(set)
        } else {
            levels.first().copied()
        }
    }

    fn find(&self, id: &str) -> Option<Model> {
        self.models
            .with(|all| all.iter().find(|model| model.id == id).cloned())
    }

    fn current(&self) -> Model {
        let id = self.chosen.get();
        self.find(&id)
            .or_else(|| self.models.with(|all| all.first().cloned()))
            .unwrap_or_else(|| Model {
                id: id.clone(),
                name: if id.is_empty() {
                    "Choose model".into()
                } else {
                    id
                },
                maker: None,
                provider: Provider {
                    name: "This machine".into(),
                    brand: None,
                },
                efforts: &[],
            })
    }

    fn providers(&self) -> Vec<Provider> {
        let mut providers: Vec<Provider> = self.models.with(|all| {
            let mut providers: Vec<Provider> = Vec::new();
            for model in all {
                if !providers.iter().any(|p| p.name == model.provider.name) {
                    providers.push(model.provider.clone());
                }
            }
            providers
        });
        self.provider_order.with(|order| {
            // A stable sort keeps unlisted providers in their natural order, after
            // the arranged ones.
            providers.sort_by_key(|p| {
                order
                    .iter()
                    .position(|name| *name == p.name)
                    .unwrap_or(usize::MAX)
            });
        });
        providers
    }

    /// Moves the provider at `from` to `to` (both counted from zero among the
    /// providers) and remembers the whole order.
    fn move_provider(&self, from: usize, to: usize) {
        let mut names: Vec<String> = self.providers().into_iter().map(|p| p.name).collect();
        if from >= names.len() || to >= names.len() || from == to {
            return;
        }
        let name = names.remove(from);
        names.insert(to, name);
        self.provider_order.set(names);
    }
}

/// How tall the list is, as `model_picker.css` has it.
const HEIGHT: i32 = 346;
/// The gap between the button and the list.
const GAP: i32 = 8;

/// A logo, or the sign for this machine where there is none.
#[component]
pub fn BrandMark(brand: Option<Brand>) -> impl IntoView {
    view! {
        <span class="brand-mark" aria-hidden="true">
            {match brand {
                Some(brand) if brand.plain => view! {
                    <span
                        class="brand-mark__plain"
                        style:--logo=format!("url(\"logos/{}.svg\")", brand.file)
                    ></span>
                }
                .into_any(),
                Some(brand) => view! { <img src=format!("logos/{}.svg", brand.file) alt="" /> }
                    .into_any(),
                None => view! { <Icon glyph=Glyph::Machine /> }.into_any(),
            }}
        </span>
    }
}

#[component]
pub fn ModelPicker(
    choice: ModelChoice,
    /// Stands on its own surface, where there is no bar around it.
    #[prop(optional)]
    framed: bool,
    /// Where the keyboard goes once the list closes, if not back to the button.
    #[prop(optional)]
    on_close: Option<Callback<()>>,
) -> impl IntoView {
    let trigger = NodeRef::<html::Button>::new();
    // Where the list is open, and whether it stands above the button
    let open = RwSignal::new(None::<((i32, i32), bool)>);

    let show = move |_| {
        let Some(el) = trigger.get_untracked() else {
            return;
        };
        let place = el.get_bounding_client_rect();
        let rising = place.top() as i32 >= HEIGHT + 2 * GAP;
        let edge = if rising {
            place.top() as i32 - GAP
        } else {
            place.bottom() as i32 + GAP
        };
        open.set(Some(((place.left() as i32, edge), rising)));
    };
    let close = Callback::new(move |()| {
        open.set(None);
        match on_close {
            Some(on_close) => on_close.run(()),
            None => {
                if let Some(el) = trigger.get_untracked() {
                    let _ = el.focus();
                }
            }
        }
    });

    let current = Memo::new(move |_| choice.current());
    let effort_now = Memo::new(move |_| choice.effort_now());

    view! {
        <button
            type="button"
            class="button button--small model-trigger"
            class=("button--quiet", !framed)
            class=("button--secondary", framed)
            node_ref=trigger
            aria-haspopup="dialog"
            aria-expanded=move || open.with(Option::is_some).to_string()
            aria-label=move || match effort_now.get() {
                Some(effort) => format!(
                    "Model: {}, {} effort",
                    current.with(|m| m.name.clone()),
                    effort_name(effort).to_lowercase()
                ),
                None => format!("Model: {}", current.with(|m| m.name.clone())),
            }
            title=move || {
                current.with(|model| format!("{} · {}", model.name, model.provider.name))
            }
            on:pointermove=follow_pointer
            on:click=show
        >
            {move || view! { <BrandMark brand=current.with(|m| m.maker) /> }}
            <span class="model-trigger__name">{move || current.with(|m| m.name.clone())}</span>
            {move || effort_now.get().map(|effort| view! {
                <span class="model-trigger__effort">{effort_name(effort)}</span>
            })}
        </button>
        {move || {
            open.get()
                .map(|(at, rising)| view! {
                    <Menu at=at label="Choose a model" rising=rising flush=true on_close=close>
                        <ModelList choice=choice on_done=close />
                    </Menu>
                })
        }}
    }
}

/// The tab of favorites. Providers follow it, counted from one.
const FAVORITES: usize = 0;

/// A provider tab being dragged along the rail. Places are counted from zero
/// among the providers.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    from: usize,
    /// Where it would land if let go now.
    to: usize,
    /// Where the pointer went down.
    start: f64,
    /// How far the pointer has gone since.
    dy: f64,
    /// The distance from one tab to the next.
    step: f64,
    count: usize,
    /// Whether it has gone far enough to count as a drag rather than a click.
    moved: bool,
}

impl Drag {
    /// How far the pointer must go before a press becomes a drag.
    const SLOP: f64 = 4.0;

    fn follow(&mut self, y: f64) {
        let min = -(self.from as f64) * self.step;
        let max = (self.count.saturating_sub(1) - self.from) as f64 * self.step;
        self.dy = (y - self.start).clamp(min, max);
        self.moved |= (y - self.start).abs() > Self::SLOP;
        let places = (self.dy / self.step).round() as isize;
        self.to = (self.from as isize + places).clamp(0, self.count as isize - 1) as usize;
    }
}

#[component]
fn ModelList(choice: ModelChoice, on_done: Callback<()>) -> impl IntoView {
    let providers = Memo::new(move |_| choice.providers());
    let body = NodeRef::<html::Div>::new();
    let query = RwSignal::new(String::new());
    let searching = Memo::new(move |_| !query.with(|q| q.trim().is_empty()));

    // A filtered catalog (e.g. during setup) can exclude every favorite.
    // Land on the current provider rather than opening a blank list.
    let start = untrack(|| {
        let favorites_available = choice.favorites.with(|favorites| {
            choice.models.with(|models| models.iter().any(|m| favorites.contains(&m.id)))
        });
        if !favorites_available {
            let own = choice.current().provider.name;
            providers.with(|all| {
                all.iter()
                    .position(|p| p.name == own)
                    .map_or(1, |at| at + 1)
            })
        } else {
            FAVORITES
        }
    });
    let tab = RwSignal::new(start);

    let shown = Memo::new(move |_| -> Vec<String> {
        let typed = query.with(|q| q.trim().to_lowercase());
        if !typed.is_empty() {
            return choice.models.with(|all| {
                all.iter()
                    .filter(|model| {
                        let text = format!("{} {} {}", model.name, model.id, model.provider.name)
                            .to_lowercase();
                        typed.split_whitespace().all(|word| text.contains(word))
                    })
                    .map(|model| model.id.clone())
                    .collect()
            });
        }
        let favorites = choice.favorites.get();
        match tab.get() {
            FAVORITES => favorites
                .into_iter()
                .filter(|id| choice.models.with(|all| all.iter().any(|m| m.id == *id)))
                .collect(),
            at => {
                let provider_name = providers.with(|all| {
                    all.get(at.saturating_sub(1))
                        .map(|p| p.name.clone())
                        .unwrap_or_default()
                });
                choice.models.with(|all| {
                    let (mut kept, others): (Vec<_>, Vec<_>) = all
                        .iter()
                        .filter(|model| model.provider.name == provider_name)
                        .map(|model| model.id.clone())
                        .partition(|id| favorites.contains(id));
                    kept.extend(others);
                    kept
                })
            }
        }
    });

    // The row the keyboard is on: the chosen one, to begin with
    let home = move || {
        let chosen = choice.chosen.get_untracked();
        shown.with_untracked(|all| all.iter().position(|id| *id == chosen).unwrap_or(0))
    };
    let marked = RwSignal::new(untrack(home));
    // Whether the keys that jump to a row are held down
    let jumping = RwSignal::new(false);

    Effect::new(move |before: Option<()>| {
        query.track();
        tab.track();
        if before.is_some() {
            marked.set(home());
        }
    });

    let find = move |selector: &str| {
        body.try_get_untracked()
            .flatten()
            .and_then(|el| el.query_selector(selector).ok().flatten())
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    };
    let focus_search = move || {
        if let Some(el) = find("input") {
            let _ = el.focus();
        }
    };
    let focus_tab = move || {
        let at = tab.get_untracked();
        if let Some(el) = find(&format!("[data-tab=\"{at}\"]")) {
            let _ = el.focus();
        }
    };
    let reveal = move || {
        request_animation_frame(move || {
            if let Some(el) = find(".picker__row.is-marked") {
                let nearest = ScrollIntoViewOptions::new();
                nearest.set_block(ScrollLogicalPosition::Nearest);
                el.scroll_into_view_with_scroll_into_view_options(&nearest);
            }
        });
    };

    let pick = move |id: String| {
        choice.chosen.set(id);
        on_done.run(());
    };
    let keep = move |id: String| {
        choice.favorites.update(|all| {
            if all.iter().any(|kept| kept == &id) {
                all.retain(|kept| kept != &id);
            } else {
                all.push(id);
            }
        });
        let last = shown.with_untracked(|all| all.len().saturating_sub(1));
        marked.update(|at| *at = (*at).min(last));
        focus_search();
    };

    let on_keydown = move |event: ev::KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        let key = event.key();
        let held = event.ctrl_key() || event.meta_key();
        jumping.set(held);
        let target = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        let in_search = target.as_ref().is_some_and(|el| el.tag_name() == "INPUT");
        let on_rail = target.is_some_and(|el| el.has_attribute("data-tab"));
        let count = shown.with_untracked(Vec::len);
        let tabs = providers.with_untracked(Vec::len) + 1;
        let nth = |at: usize| shown.with_untracked(|all| all.get(at).cloned());
        let mut handled = true;
        match key.as_str() {
            "ArrowDown" | "ArrowUp" if on_rail && event.alt_key() => {
                // Moves the open provider one place up or down the rail
                let at = tab.get_untracked();
                let count = providers.with_untracked(Vec::len);
                if at >= 1 {
                    let from = at - 1;
                    let to = if key == "ArrowDown" {
                        (from + 1).min(count.saturating_sub(1))
                    } else {
                        from.saturating_sub(1)
                    };
                    if to != from {
                        choice.move_provider(from, to);
                        tab.set(to + 1);
                        focus_tab();
                    }
                }
            }
            "ArrowDown" | "ArrowUp" => {
                let down = key == "ArrowDown";
                if on_rail && tabs > 0 {
                    tab.update(|at| *at = (*at + if down { 1 } else { tabs - 1 }) % tabs);
                    focus_tab();
                } else if count > 0 {
                    marked.update(|at| *at = (*at + if down { 1 } else { count - 1 }) % count);
                    focus_search();
                    reveal();
                }
            }
            "ArrowLeft" if in_search && !searching.get_untracked() => focus_tab(),
            "ArrowRight" if on_rail => focus_search(),
            "Enter" if in_search && !event.is_composing() => {
                if let Some(id) = nth(marked.get_untracked()) {
                    pick(id);
                }
            }
            _ => match key.parse::<usize>() {
                Ok(number @ 1..=9) if held => {
                    if let Some(id) = nth(number - 1) {
                        pick(id);
                    }
                }
                _ => handled = false,
            },
        }
        // The menu around the list has its own use for the arrows
        if handled {
            event.prevent_default();
            event.stop_propagation();
        }
    };

    // Dragging a provider tab up or down the rail rearranges the providers. The
    // tabs stay where they are in the page while dragging: the one held follows
    // the pointer, and the ones it passes step aside, so nothing is rebuilt
    // under the pointer. The new order is kept when it is let go.
    let drag = RwSignal::new(None::<Drag>);
    let listeners = StoredValue::new_local(Vec::<WindowListenerHandle>::new());
    // A drag ends with a click on the tab it started on, which must not open it
    let dragged_just_now = StoredValue::new(false);

    let end_drag = move |keep: bool| {
        listeners.update_value(|all| all.drain(..).for_each(WindowListenerHandle::remove));
        let Some(done) = drag.get_untracked() else {
            return;
        };
        drag.set(None);
        if !done.moved {
            return;
        }
        // Only the click that comes with this very release is swallowed. If the
        // pointer was let go over something else, no click follows, so the mark
        // is cleared once this event is done rather than eating the next click.
        dragged_just_now.set_value(true);
        set_timeout(
            move || dragged_just_now.set_value(false),
            std::time::Duration::ZERO,
        );
        if keep && done.to != done.from {
            // The open tab stays on the same provider wherever it went
            let open = tab.get_untracked();
            let open_name = providers
                .with_untracked(|all| all.get(open.wrapping_sub(1)).map(|p| p.name.clone()));
            choice.move_provider(done.from, done.to);
            if let Some(name) = open_name {
                if let Some(at) =
                    providers.with_untracked(|all| all.iter().position(|p| p.name == name))
                {
                    tab.set(at + 1);
                }
            }
        }
    };

    let start_drag = move |from: usize, event: ev::PointerEvent| {
        if event.button() != 0 || !event.is_primary() {
            return;
        }
        // The distance from one tab to the next, as laid out
        let tabs: Vec<f64> = body
            .get_untracked()
            .map(|el| {
                let found = el.query_selector_all("[data-provider]").ok();
                (0..found.as_ref().map_or(0, |f| f.length()))
                    .filter_map(|i| found.as_ref()?.item(i))
                    .filter_map(|node| node.dyn_into::<web_sys::Element>().ok())
                    .map(|el| el.get_bounding_client_rect().top())
                    .collect()
            })
            .unwrap_or_default();
        let step = match tabs.as_slice() {
            [first, second, ..] => second - first,
            _ => return,
        };
        drag.set(Some(Drag {
            from,
            to: from,
            start: f64::from(event.client_y()),
            dy: 0.0,
            step,
            count: tabs.len(),
            moved: false,
        }));
        let on_move = window_event_listener(ev::pointermove, move |event| {
            drag.update(|state| {
                if let Some(state) = state {
                    state.follow(f64::from(event.client_y()));
                }
            });
        });
        let on_up = window_event_listener(ev::pointerup, move |_| end_drag(true));
        let on_cancel = window_event_listener(ev::pointercancel, move |_| end_drag(false));
        listeners.set_value(vec![on_move, on_up, on_cancel]);
    };
    on_cleanup(move || {
        listeners.update_value(|all| all.drain(..).for_each(WindowListenerHandle::remove));
    });

    // Where a provider tab is drawn while another is dragged past it
    let shift = move |at: usize| {
        drag.with(|state| match state {
            Some(state) if state.moved => {
                let offset = if at == state.from {
                    state.dy
                } else if state.from < state.to && (state.from + 1..=state.to).contains(&at) {
                    -state.step
                } else if state.to < state.from && (state.to..state.from).contains(&at) {
                    state.step
                } else {
                    0.0
                };
                (offset != 0.0).then(|| format!("translateY({offset}px)"))
            }
            _ => None,
        })
    };

    // The marker beside the open tab moves to where that tab will land
    let marker_at = move || {
        let open = tab.get();
        drag.with(|state| match state {
            Some(state) if state.moved && open >= 1 => {
                let at = open - 1;
                let landed = if at == state.from {
                    state.to
                } else if state.from < state.to && (state.from + 1..=state.to).contains(&at) {
                    at - 1
                } else if state.to < state.from && (state.to..state.from).contains(&at) {
                    at + 1
                } else {
                    at
                };
                landed + 1
            }
            _ => open,
        })
    };

    let tab_button = move |index: usize, name: String, face: AnyView| {
        view! {
            <button
                type="button"
                class="picker__tab"
                class=("picker__tab--favorites", index == FAVORITES)
                class:is-chosen=move || tab.get() == index
                class:is-held=move || {
                    index != FAVORITES
                        && drag.with(|d| d.is_some_and(|d| d.moved && d.from + 1 == index))
                }
                data-tab=index.to_string()
                data-provider=(index != FAVORITES).then_some("")
                style:transform=move || index.checked_sub(1).and_then(shift)
                aria-pressed=move || (tab.get() == index).to_string()
                aria-label=name.clone()
                aria-keyshortcuts=(index != FAVORITES).then_some("Alt+ArrowUp Alt+ArrowDown")
                title=if index == FAVORITES { name } else { format!("{name} · drag to reorder") }
                on:pointerdown=move |event: ev::PointerEvent| {
                    if let Some(from) = index.checked_sub(1) {
                        start_drag(from, event);
                    }
                }
                on:click=move |_| {
                    if dragged_just_now.get_value() {
                        dragged_just_now.set_value(false);
                        return;
                    }
                    tab.set(index);
                    focus_search();
                }
            >
                {face}
            </button>
        }
    };
    let rail = move || {
        view! {
            <div
                class="picker__rail"
                class:is-sorting=move || drag.with(|d| d.is_some_and(|d| d.moved))
                role="toolbar"
                aria-label="Providers"
                aria-orientation="vertical"
            >
                <span
                    class="picker__here"
                    style:--at=move || marker_at().to_string()
                    aria-hidden="true"
                ></span>
                {tab_button(
                    FAVORITES,
                    "Favorites".to_string(),
                    view! { <Icon glyph=Glyph::Star /> }.into_any(),
                )}
                {move || {
                    providers
                        .get()
                        .into_iter()
                        .enumerate()
                        .map(|(index, provider)| {
                            let face = view! { <BrandMark brand=provider.brand /> }.into_any();
                            tab_button(index + 1, provider.name, face)
                        })
                        .collect_view()
                }}
            </div>
        }
    };

    let is_marked = StoredValue::new(Selector::new(move || marked.get()));

    let row = move |id: String| {
        choice.find(&id).map(|model| {
            let id_place = id.clone();
            let id_chosen = id.clone();
            let id_kept = id.clone();
            let id_pick = id.clone();
            let id_keep = id.clone();
            let place = Memo::new(move |_| {
                shown.with(|all| all.iter().position(|other| *other == id_place))
            });
            let here = move || {
                place
                    .get()
                    .is_some_and(|at| is_marked.with_value(|sel| sel.selected(&at)))
            };
            let chosen = Memo::new(move |_| choice.chosen.with(|c| *c == id_chosen));
            let kept =
                Memo::new(move |_| choice.favorites.with(|all| all.iter().any(|k| k == &id_kept)));
            // A provider's own tab need not name it on every row
            let elsewhere = move || searching.get() || tab.get() == FAVORITES;
            let fav_label = format!("Favorite {}", model.name);
            let provider_name = model.provider.name.clone();
            view! {
                <li
                    class="picker__row"
                    class:is-marked=here
                    on:pointerenter=move |_| {
                        if let Some(at) = place.get_untracked() {
                            if marked.get_untracked() != at {
                                marked.set(at);
                            }
                        }
                    }
                    // The keyboard stays in the search
                    on:mousedown=move |event: ev::MouseEvent| event.prevent_default()
                >
                    <button
                        type="button"
                        class="picker__pick"
                        aria-current=move || chosen.get().then_some("true")
                        on:click=move |_| pick(id_pick.clone())
                    >
                        <BrandMark brand=model.maker />
                        <span class="picker__name">{model.name}</span>
                        <Show when=move || chosen.get()>
                            <span class="picker__check"><Icon glyph=Glyph::Check /></span>
                        </Show>
                        <Show when=elsewhere>
                            <span class="picker__from">{provider_name.clone()}</span>
                        </Show>
                    </button>
                    {move || {
                        place
                            .get()
                            .filter(|&at| jumping.get() && at < 9)
                            .map(|at| view! { <Kbd>{format!("Ctrl {}", at + 1)}</Kbd> })
                    }}
                    <button
                        type="button"
                        class="picker__star"
                        class:is-kept=move || kept.get()
                        aria-pressed=move || kept.get().to_string()
                        aria-label=fav_label
                        title=move || if kept.get() { "Remove from favorites" } else { "Add to favorites" }
                        on:click=move |_| keep(id_keep.clone())
                    >
                        <Icon glyph=Glyph::Star />
                    </button>
                </li>
            }
        })
    };

    view! {
        <div
            class="picker"
            node_ref=body
            on:keydown=on_keydown
            on:keyup=move |event: ev::KeyboardEvent| {
                jumping.set(event.ctrl_key() || event.meta_key())
            }
        >
            <Show when=move || !searching.get()>{rail()}</Show>
            <div class="picker__main">
                <div class="picker__search">
                    <TextField
                        label="Search models"
                        hide_label=true
                        value=query
                        placeholder="Search models"
                        icon=Glyph::Search
                        autofocus=true
                    />
                </div>
                <ul class="picker__list" aria-label="Models">
                    <For each=move || shown.get() key=|id| id.clone() children=row />
                </ul>
                <Show when=move || shown.with(Vec::is_empty)>
                    <p class="picker__none">
                        {move || if searching.get() { "No models found" } else { "No favorites yet" }}
                    </p>
                </Show>
            </div>
            {move || {
                let levels = choice.current().efforts;
                (!levels.is_empty()).then(|| view! {
                    <div class="picker__effort" role="group" aria-label="Effort">
                        <p class="picker__heading">"Effort"</p>
                        <ul class="picker__list picker__list--effort">
                            {levels
                                .iter()
                                .map(|&level| {
                                    let chosen = move || choice.effort_now() == Some(level);
                                    view! {
                                        <li class="picker__row">
                                            <button
                                                type="button"
                                                class="picker__pick"
                                                aria-pressed=move || chosen().to_string()
                                                on:mousedown=move |event: ev::MouseEvent| {
                                                    event.prevent_default()
                                                }
                                                on:click=move |_| choice.set_effort.run(level)
                                            >
                                                <span class="picker__name">{effort_name(level)}</span>
                                                <Show when=move || level == ReasoningEffort::default()>
                                                    <span class="picker__from">"Default"</span>
                                                </Show>
                                                <Show when=chosen>
                                                    <span class="picker__check"><Icon glyph=Glyph::Check /></span>
                                                </Show>
                                            </button>
                                        </li>
                                    }
                                })
                                .collect_view()}
                        </ul>
                    </div>
                })
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::Drag;

    fn drag(from: usize) -> Drag {
        Drag {
            from,
            to: from,
            start: 100.0,
            dy: 0.0,
            step: 36.0,
            count: 5,
            moved: false,
        }
    }

    #[test]
    fn a_small_wobble_is_still_a_click() {
        let mut d = drag(1);
        d.follow(103.0);
        assert!(!d.moved);
        assert_eq!(d.to, 1);
    }

    #[test]
    fn dragging_lands_on_the_nearest_place_and_stays_on_the_rail() {
        let mut d = drag(1);
        d.follow(100.0 + 36.0 * 2.0 + 10.0);
        assert!(d.moved);
        assert_eq!(d.to, 3);
        d.follow(100.0 + 36.0 * 10.0);
        assert_eq!(d.to, 4);
        assert_eq!(d.dy, 36.0 * 3.0);
        d.follow(-500.0);
        assert_eq!(d.to, 0);
        assert_eq!(d.dy, -36.0);
    }
}
