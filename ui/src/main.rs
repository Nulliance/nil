mod app;
mod backend;
mod clipboard;
mod bench;
mod components;
mod theme;
mod voice;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
