// No console window behind the app in release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod attachments;
mod cli_agents;
mod commands;
mod mcp;
mod network;
mod os;
mod protocol;
mod providers;
mod scheduler;
mod state;
mod tools;
mod updates;
mod voice;

use std::{thread, time::Duration};

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    window::Color,
    Manager, RunEvent, WebviewWindow, WindowEvent,
};

use crate::state::AppState;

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

fn show_and_focus(window: &WebviewWindow) {
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

fn main() {
    let app_state = AppState::load();
    let tray_state = app_state.clone();
    let exit_state = app_state.clone();
    let quit_state = app_state.clone();

    let app = tauri::Builder::default()
        .manage(app_state.clone())
        .on_window_event(move |window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if tray_state.settings().run_in_tray {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    tray_state.flush_sync();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            dressed,
            commands::bootstrap,
            commands::load_settings,
            commands::save_settings,
            commands::test_provider,
            commands::discover_local_models,
            commands::test_mcp_server,
            commands::test_messaging,
            commands::pick_folder,
            commands::pick_files,
            commands::transcribe,
            commands::set_zoom,
            commands::check_update,
            commands::open_release,
            commands::open_link,
            commands::save_attachment,
            commands::read_image,
            commands::open_data_dir,
            commands::open_file,
            commands::create_chat,
            commands::branch_chat,
            commands::rename_chat,
            commands::set_chat_workspace,
            commands::pin_chat,
            commands::set_chat_category,
            commands::delete_chat,
            commands::clear_chats,
            commands::send_message,
            commands::queue_message,
            commands::steer_message,
            commands::cancel_queued_message,
            commands::dismiss_background_task,
            commands::stop_run,
            commands::retry_run,
            commands::regenerate_reply,
            commands::edit_message,
            commands::delete_message,
            commands::react_message,
            commands::answer_permission,
            commands::compact_session,
            commands::revert_change,
            commands::message_subagent,
            commands::stop_subagent,
            commands::create_bot,
            commands::update_bot,
            commands::delete_bot,
            commands::set_primary_bot,
            commands::create_group,
            commands::update_group,
            commands::delete_group,
            commands::create_schedule,
            commands::update_schedule,
            commands::toggle_schedule,
            commands::delete_schedule,
            commands::run_schedule,
            commands::toggle_skill,
            commands::remember_fact,
            commands::correct_fact,
            commands::set_fact_scope,
            commands::forget_fact,
            commands::clear_facts,
        ])
        .setup(move |app| {
            app_state.attach_handle(app.handle().clone());
            app_state.log(
                protocol::LogLevel::Info,
                "app",
                "Nil Agent desktop runtime started",
            );
            scheduler::spawn_scheduler(app_state.clone());
            // Only touch OS autostart on boot when enabled; toggling off happens in save_settings
            if app_state.settings().launch_at_login {
                os::sync_autostart(true);
            }
            // Pre-warm TLS/HTTP client off the main thread so window creation isn't delayed
            let warm_state = app_state.clone();
            thread::spawn(move || {
                let _ = warm_state.http();
            });

            // System tray icon & menu for running schedules/bots in the background
            let open_item = MenuItem::with_id(app, "open", "Open Nil Agent", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&open_item, &quit_item])?;
            let mut tray = TrayIconBuilder::with_id("main-tray")
                .tooltip("Nil Agent")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "open" => {
                        if let Some(w) = app.get_webview_window("main") {
                            show_and_focus(&w);
                        }
                    }
                    "quit" => {
                        quit_state.flush_sync();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(w) = tray.app_handle().get_webview_window("main") {
                            show_and_focus(&w);
                        }
                    }
                });
            if let Some(icon) = app.default_window_icon().cloned() {
                tray = tray.icon(icon);
            }
            let _ = tray.build(app);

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
        .build(tauri::generate_context!())
        .expect("failed to build Nil Agent");

    app.run(move |_app, event| {
        if matches!(event, RunEvent::Exit) {
            exit_state.flush_sync();
        }
    });
}
