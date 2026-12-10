//! Light and dark mode, and the skin. The app follows the system until a mode is
//! chosen, and both choices are kept for next time. Colors, shape and type live in `styles/tokens.css`, selected by
//! `data-theme`, and in a further token file for each skin but the default,
//! selected by `data-skin`.

use leptos::{
    prelude::*,
    wasm_bindgen::{closure::Closure, JsCast, JsValue},
};
use web_sys::js_sys::{Function, Object, Reflect};

use crate::components::Glyph;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// The choices, as they are offered.
pub const THEMES: [(&str, Theme); 3] = [
    ("System", Theme::System),
    ("Light", Theme::Light),
    ("Dark", Theme::Dark),
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Skin {
    #[default]
    Default,
    /// A clean, modern desktop skin.
    Modern,
}

pub const SKINS: [(&str, Skin); 2] = [("Default", Skin::Default), ("Modern", Skin::Modern)];

/// The modes, each with its sign, as buttons offer them.
pub const THEME_CHOICES: [(&str, Glyph, Theme); 3] = [
    ("System", Glyph::Machine, Theme::System),
    ("Light", Glyph::Sun, Theme::Light),
    ("Dark", Glyph::Moon, Theme::Dark),
];

/// The skins, each with its sign, as buttons offer them.
pub const SKIN_CHOICES: [(&str, Glyph, Skin); 2] = [
    ("Default", Glyph::Plate, Skin::Default),
    ("Modern", Glyph::Square, Skin::Modern),
];

/// How the app looks, as chosen.
#[derive(Clone, Copy)]
pub struct Appearance {
    pub theme: RwSignal<Theme>,
    pub skin: RwSignal<Skin>,
}

/// Returns the chosen appearance and keeps the document and the desktop window in
/// step with it.
pub fn use_appearance() -> Appearance {
    let theme = remembered("null-agent.mode", &THEMES);
    let skin = remembered("null-agent.skin", &SKINS);
    let system_is_light = use_system_is_light();

    // Apply initial theme/skin synchronously before first render (also pre-applied by boot.js)
    let apply_now = move |mode: Theme, chosen_skin: Skin, sys_light: bool| {
        let light = match mode {
            Theme::System => sys_light,
            Theme::Light => true,
            Theme::Dark => false,
        };
        mark_document("data-theme", if light { "light" } else { "dark" });
        mark_document(
            "data-skin",
            match chosen_skin {
                Skin::Default => "default",
                Skin::Modern => "modern",
            },
        );
    };
    apply_now(
        theme.get_untracked(),
        skin.get_untracked(),
        system_is_light.get_untracked(),
    );

    Effect::new(move |prev: Option<(Theme, Skin, bool)>| {
        let mode = theme.get();
        let chosen_skin = skin.get();
        let sys_light = system_is_light.get();
        let cur = (mode, chosen_skin, sys_light);
        if prev.is_some() {
            apply_now(mode, chosen_skin, sys_light);
            // Subsequent theme/skin changes wait one extra frame so the new ground is painted
            request_animation_frame(|| request_animation_frame(dress_window));
        } else {
            // Initial mount: boot.js already applied data-theme/data-skin before first paint,
            // so a single frame is enough to reveal the window without flicker.
            request_animation_frame(dress_window);
        }
        cur
    });

    Appearance { theme, skin }
}

fn mark_document(attribute: &str, value: &str) {
    if let Some(root) = document().document_element() {
        let _ = root.set_attribute(attribute, value);
    }
}

/// A choice that is still there after a restart. It is kept in the web view's own
/// storage, under the name it is offered by. Where nothing can be read or written,
/// the default stands.
fn remembered<T>(key: &'static str, offered: &'static [(&'static str, T)]) -> RwSignal<T>
where
    T: Copy + Default + PartialEq + Send + Sync + 'static,
{
    let storage = || window().local_storage().ok().flatten();
    let kept = storage().and_then(|storage| storage.get_item(key).ok().flatten());
    let choice = RwSignal::new(
        offered
            .iter()
            .find(|(name, _)| kept.as_deref() == Some(*name))
            .map(|(_, value)| *value)
            .unwrap_or_default(),
    );
    Effect::new(move |prev: Option<T>| {
        let now = choice.get();
        if prev.is_some() && prev != Some(now) {
            let name = offered.iter().find(|(_, value)| *value == now);
            if let (Some(storage), Some((name, _))) = (storage(), name) {
                let _ = storage.set_item(key, name);
            }
        }
        now
    });
    choice
}

/// Tells the desktop app the look is on, with the color it stands on. The window
/// stays out of sight until first told. In a plain browser there is nobody to tell.
fn dress_window() {
    let Some(root) = document().document_element() else {
        return;
    };
    let ground = window()
        .get_computed_style(&root)
        .ok()
        .flatten()
        .and_then(|style| style.get_property_value("--void").ok())
        .unwrap_or_default();

    let read = |from: &JsValue, name: &str| Reflect::get(from, &name.into()).ok();
    let Some(core) = read(&window(), "__TAURI__").and_then(|tauri| read(&tauri, "core")) else {
        return;
    };
    let Some(invoke) = read(&core, "invoke").and_then(|f| f.dyn_into::<Function>().ok()) else {
        return;
    };
    let message = Object::new();
    let _ = Reflect::set(&message, &"ground".into(), &ground.into());
    let _ = invoke.call2(&core, &"dressed".into(), &message);
}

fn use_system_is_light() -> RwSignal<bool> {
    let query = window()
        .match_media("(prefers-color-scheme: light)")
        .ok()
        .flatten();
    let system_is_light = RwSignal::new(query.as_ref().is_some_and(|q| q.matches()));

    if let Some(query) = query {
        let on_change = Closure::<dyn FnMut(web_sys::MediaQueryListEvent)>::new(
            move |event: web_sys::MediaQueryListEvent| system_is_light.set(event.matches()),
        );
        query.set_onchange(Some(on_change.as_ref().unchecked_ref()));
        // Lives as long as the app does
        on_change.forget();
    }

    system_is_light
}
