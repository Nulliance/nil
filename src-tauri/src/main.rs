// No console window behind the app in release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{thread, time::Duration};

use tauri::{window::Color, Manager, WebviewWindow};

/// The longest the window is held back if the interface never reports in.
const PATIENCE: Duration = Duration::from_secs(5);

/// The window starts out of sight, so that nothing is seen before the chosen look
/// is on it. The interface calls this once it is drawn, and again when the look
/// changes. `ground` is the color behind everything, which the window takes too,
/// for the moments when it shows through, as while being resized.
#[tauri::command]
fn dressed(window: WebviewWindow, ground: String) {
    if let Ok(color) = ground.trim().parse::<Color>() {
        let _ = window.set_background_color(Some(color));
    }
    reveal(&window);
}

fn reveal(window: &WebviewWindow) {
    // Only the first time: a later call must not take the focus
    if !window.is_visible().unwrap_or(false) {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![dressed])
        .setup(|app| {
            let window = app
                .get_webview_window("main")
                .ok_or("there is no main window")?;
            // A fault in the interface must not leave the app invisible
            thread::spawn(move || {
                thread::sleep(PATIENCE);
                reveal(&window);
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to run Null Agent");
}
