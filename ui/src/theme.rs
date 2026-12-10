//! Light and dark mode, the skin, the color palette, and a background picture
//! for the main area. The app follows the system until a mode is chosen, and
//! every choice is kept for next time.
//! Colors, shape and type live in `styles/tokens.css`, selected by
//! `data-theme`, in a further token file for each skin but the classic one,
//! selected by `data-skin`, and in `tokens-palettes.css`, selected by
//! `data-palette`.

use leptos::{
    prelude::*,
    wasm_bindgen::{closure::Closure, JsCast, JsValue},
};
use wasm_bindgen_futures::JsFuture;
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
    /// A clean, modern desktop skin.
    #[default]
    Modern,
    /// Lit plates and light along the edges.
    Classic,
}

pub const SKINS: [(&str, Skin); 2] = [("Modern", Skin::Modern), ("Classic", Skin::Classic)];

/// Where the chosen skin is kept.
const SKIN: &str = "null-agent.skin";

/// The classic skin was saved as "Default" while it was the default one.
fn rename_saved_skin() {
    if let Some(storage) = window().local_storage().ok().flatten() {
        if storage.get_item(SKIN).ok().flatten().as_deref() == Some("Default") {
            let _ = storage.set_item(SKIN, "Classic");
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Palette {
    /// The skin's own colors.
    #[default]
    Standard,
    Indigo,
    Ocean,
    Forest,
    Plum,
    Sand,
}

pub const PALETTES: [(&str, Palette); 6] = [
    ("Standard", Palette::Standard),
    ("Indigo", Palette::Indigo),
    ("Ocean", Palette::Ocean),
    ("Forest", Palette::Forest),
    ("Plum", Palette::Plum),
    ("Sand", Palette::Sand),
];

/// What `data-palette` calls a palette: its name, in lower case.
fn palette_mark(palette: Palette) -> String {
    PALETTES
        .iter()
        .find(|(_, p)| *p == palette)
        .map_or_else(String::new, |(name, _)| name.to_lowercase())
}

/// How strongly the background picture shows through the veil over it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Veil {
    Faint,
    #[default]
    Balanced,
    Vivid,
}

pub const VEILS: [(&str, Veil); 3] = [
    ("Faint", Veil::Faint),
    ("Balanced", Veil::Balanced),
    ("Vivid", Veil::Vivid),
];

impl Veil {
    /// How much of the picture the surface color covers.
    pub fn cover(self) -> &'static str {
        match self {
            Veil::Faint => "92%",
            Veil::Balanced => "82%",
            Veil::Vivid => "62%",
        }
    }
}

/// Where the background picture is kept.
const BACKDROP: &str = "null-agent.backdrop";

/// The modes, each with its sign, as buttons offer them.
pub const THEME_CHOICES: [(&str, Glyph, Theme); 3] = [
    ("System", Glyph::Machine, Theme::System),
    ("Light", Glyph::Sun, Theme::Light),
    ("Dark", Glyph::Moon, Theme::Dark),
];

/// The skins, each with its sign, as buttons offer them.
pub const SKIN_CHOICES: [(&str, Glyph, Skin); 2] = [
    ("Modern", Glyph::Square, Skin::Modern),
    ("Classic", Glyph::Plate, Skin::Classic),
];

/// How the app looks, as chosen.
#[derive(Clone, Copy)]
pub struct Appearance {
    pub theme: RwSignal<Theme>,
    pub skin: RwSignal<Skin>,
    pub palette: RwSignal<Palette>,
    /// The picture behind the main area, as a `data:` address.
    pub backdrop: RwSignal<Option<String>>,
    pub veil: RwSignal<Veil>,
}

impl Appearance {
    /// Puts a picture behind the main area, or takes it away. False if there is
    /// no room to keep it, in which case nothing changes.
    pub fn set_backdrop(&self, picture: Option<String>) -> bool {
        let Some(storage) = window().local_storage().ok().flatten() else {
            return false;
        };
        let kept = match &picture {
            Some(picture) => storage.set_item(BACKDROP, picture).is_ok(),
            None => storage.remove_item(BACKDROP).is_ok(),
        };
        if kept {
            self.backdrop.set(picture);
        }
        kept
    }
}

/// Reads a picture file as a JPEG small enough to keep, no larger than a big
/// screen, as a `data:` address. None if it is not a picture.
pub async fn read_backdrop(file: web_sys::File) -> Option<String> {
    const LONGEST: f64 = 2560.0;
    let bitmap: web_sys::ImageBitmap =
        JsFuture::from(window().create_image_bitmap_with_blob(&file).ok()?)
            .await
            .ok()?
            .dyn_into()
            .ok()?;
    let (width, height) = (f64::from(bitmap.width()), f64::from(bitmap.height()));
    let scale = (LONGEST / width.max(height)).min(1.0);
    let (width, height) = ((width * scale).round(), (height * scale).round());

    let canvas: web_sys::HtmlCanvasElement =
        document().create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width(width as u32);
    canvas.set_height(height as u32);
    let pen: web_sys::CanvasRenderingContext2d =
        canvas.get_context("2d").ok()??.dyn_into().ok()?;
    pen.draw_image_with_image_bitmap_and_dw_and_dh(&bitmap, 0.0, 0.0, width, height)
        .ok()?;
    canvas
        .to_data_url_with_type_and_encoder_options("image/jpeg", &JsValue::from_f64(0.85))
        .ok()
}

/// Returns the chosen appearance and keeps the document and the desktop window in
/// step with it.
pub fn use_appearance() -> Appearance {
    let theme = remembered("null-agent.mode", &THEMES);
    rename_saved_skin();
    let skin = remembered(SKIN, &SKINS);
    let palette = remembered("null-agent.palette", &PALETTES);
    let veil = remembered("null-agent.veil", &VEILS);
    let backdrop = RwSignal::new(
        window()
            .local_storage()
            .ok()
            .flatten()
            .and_then(|storage| storage.get_item(BACKDROP).ok().flatten()),
    );
    let system_is_light = use_system_is_light();

    // Apply the initial look synchronously before first render (also pre-applied by boot.js)
    let apply_now = move |mode: Theme, chosen_skin: Skin, colors: Palette, sys_light: bool| {
        let light = match mode {
            Theme::System => sys_light,
            Theme::Light => true,
            Theme::Dark => false,
        };
        mark_document("data-theme", if light { "light" } else { "dark" });
        mark_document(
            "data-skin",
            match chosen_skin {
                Skin::Modern => "modern",
                Skin::Classic => "classic",
            },
        );
        mark_document("data-palette", &palette_mark(colors));
    };
    apply_now(
        theme.get_untracked(),
        skin.get_untracked(),
        palette.get_untracked(),
        system_is_light.get_untracked(),
    );

    Effect::new(move |prev: Option<(Theme, Skin, Palette, bool)>| {
        let mode = theme.get();
        let chosen_skin = skin.get();
        let colors = palette.get();
        let sys_light = system_is_light.get();
        let cur = (mode, chosen_skin, colors, sys_light);
        if prev.is_some() {
            apply_now(mode, chosen_skin, colors, sys_light);
            // Later changes wait one extra frame so the new ground is painted
            request_animation_frame(|| request_animation_frame(dress_window));
        } else {
            // Initial mount: boot.js already applied the look before first paint,
            // so a single frame is enough to reveal the window without flicker.
            request_animation_frame(dress_window);
        }
        cur
    });

    Appearance {
        theme,
        skin,
        palette,
        backdrop,
        veil,
    }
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
