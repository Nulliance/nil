//! Which model answers: a button that names it, and a list to choose from,
//! with favorites and one tab for each provider. Looks are defined in
//! `model_picker.css`.

use leptos::{ev, html, prelude::*, wasm_bindgen::JsCast};
use web_sys::{ScrollIntoViewOptions, ScrollLogicalPosition};

use super::{light::follow_pointer, Glyph, Icon, Kbd, Menu, TextField};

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
}

/// What can be chosen, what is, and what is kept to hand.
#[derive(Clone, Copy)]
pub struct ModelChoice {
    /// Models available to pick (built-in, discovered local, and custom).
    pub models: Signal<Vec<Model>>,
    pub chosen: RwSignal<String>,
    /// In the order they were kept.
    pub favorites: RwSignal<Vec<String>>,
}

impl ModelChoice {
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
            })
    }

    fn providers(&self) -> Vec<Provider> {
        self.models.with(|all| {
            let mut providers: Vec<Provider> = Vec::new();
            for model in all {
                if !providers.iter().any(|p| p.name == model.provider.name) {
                    providers.push(model.provider.clone());
                }
            }
            providers
        })
    }
}

/// How tall the list is, as `model_picker.css` has it.
const HEIGHT: i32 = 346;
/// The gap between the button and the list.
const GAP: i32 = 8;

/// A logo, or the sign for this machine where there is none.
#[component]
fn BrandMark(brand: Option<Brand>) -> impl IntoView {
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

    view! {
        <button
            type="button"
            class="button button--small model-trigger"
            class=("button--quiet", !framed)
            class=("button--secondary", framed)
            node_ref=trigger
            aria-haspopup="dialog"
            aria-expanded=move || open.with(Option::is_some).to_string()
            aria-label=move || format!("Model: {}", choice.current().name)
            title=move || {
                let model = choice.current();
                format!("{} · {}", model.name, model.provider.name)
            }
            on:pointermove=follow_pointer
            on:click=show
        >
            {move || view! { <BrandMark brand=choice.current().maker /> }}
            <span class="model-trigger__name">{move || choice.current().name}</span>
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

#[component]
fn ModelList(choice: ModelChoice, on_done: Callback<()>) -> impl IntoView {
    let providers = Memo::new(move |_| choice.providers());
    let body = NodeRef::<html::Div>::new();
    let query = RwSignal::new(String::new());
    let searching = Memo::new(move |_| !query.with(|q| q.trim().is_empty()));

    // Opens on the favorites if there are any, and else where the chosen one is
    let start = untrack(|| {
        if choice.favorites.with(Vec::is_empty) {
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
                        let text =
                            format!("{} {} {}", model.name, model.id, model.provider.name)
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

    let tab_button = move |index: usize, name: String, face: AnyView| {
        view! {
            <button
                type="button"
                class="picker__tab"
                class=("picker__tab--favorites", index == FAVORITES)
                class:is-chosen=move || tab.get() == index
                data-tab=index.to_string()
                aria-pressed=move || (tab.get() == index).to_string()
                aria-label=name.clone()
                title=name
                on:click=move |_| {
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
            <div class="picker__rail" role="toolbar" aria-label="Providers" aria-orientation="vertical">
                <span
                    class="picker__here"
                    style:--at=move || tab.get().to_string()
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
            let here = move || place.get() == Some(marked.get());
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
                    on:pointermove=move |_| {
                        if let Some(at) = place.get_untracked() {
                            marked.set(at);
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
        </div>
    }
}
