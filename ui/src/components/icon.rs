//! Every icon is drawn on the same 24 unit grid with the same line weight.

use leptos::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Attach,
    Mic,
    Send,
    Stop,
    Close,
    Search,
    Alert,
    Home,
    Bot,
    Check,
    Plus,
    Settings,
    Skill,
    Memory,
    Clock,
    Back,
    Chevron,
    File,
    Wrap,
    Chat,
    Smile,
    Reply,
    Copy,
    Edit,
    Trash,
    People,
    Star,
    Machine,
    Eye,
    EyeOff,
    Folder,
    Sidebar,
    Key,
    Plug,
    Refresh,
    Branch,
    Download,
    Upload,
    Terminal,
    Shield,
    Sun,
    Moon,
    /// A lit plate: a face with light along its lower edge.
    Plate,
    /// A plain face with a hairline edge.
    Square,
    /// The window controls: tuck away, fill the screen, and come back down.
    Minimize,
    Maximize,
    Restore,
}

#[component]
pub fn Icon(glyph: Glyph) -> impl IntoView {
    let line = |d: &'static str| view! { <path d=d /> }.into_any();
    let shape = match glyph {
        Glyph::Attach => line(
            "M20 11.5 12.3 19a5 5 0 0 1-7-7l8-7.9a3.4 3.4 0 0 1 4.8 4.8l-8 7.9a1.8 1.8 0 0 1-2.5-2.5l7.3-7.2",
        ),
        Glyph::Mic => line("M12 3.5a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0v-5a3 3 0 0 1 3-3zM18 11a6 6 0 0 1-12 0M12 17v3.5"),
        Glyph::Send => line("M12 19V5.5M6 11l6-6 6 6"),
        Glyph::Stop => view! {
            <rect class="icon__solid" x="7" y="7" width="10" height="10" rx="1" />
        }
        .into_any(),
        Glyph::Close => line("M6 6l12 12M18 6 6 18"),
        Glyph::Search => line("M17 11a6 6 0 1 1-12 0 6 6 0 0 1 12 0zM15.5 15.5 20 20"),
        Glyph::Alert => line("M12 3.5a8.5 8.5 0 1 1 0 17 8.5 8.5 0 0 1 0-17zM12 8v4.5M12 15.9v.1"),
        Glyph::Bot => line(
            "M7.5 8.5h9a3.5 3.5 0 0 1 3.5 3.5v4a3.5 3.5 0 0 1-3.5 3.5h-9A3.5 3.5 0 0 1 4 16v-4a3.5 3.5 0 0 1 3.5-3.5zM12 8.5v-4M9 13v2M15 13v2",
        ),
        Glyph::Check => line("M5 12.5 10 17.5 19 7"),
        Glyph::Plus => line("M12 5v14M5 12h14"),
        Glyph::Home => line("M4 11 12 4.5 20 11M6 9.5V19.5h12V9.5"),
        Glyph::Settings => line("M4 8h9M18 8h2M4 16h2M11 16h9M15.5 5.5v5M8.5 13.5v5"),
        Glyph::Skill => line("M12 3.5 14.2 9.8 20.5 12 14.2 14.2 12 20.5 9.8 14.2 3.5 12 9.8 9.8z"),
        Glyph::Memory => line("M12 4 20 8.5 12 13 4 8.5zM4 12.5 12 17l8-4.5M4 16.5 12 21l8-4.5"),
        Glyph::Clock => line("M12 3.5a8.5 8.5 0 1 1 0 17 8.5 8.5 0 0 1 0-17zM12 7.5V12l3 2"),
        Glyph::Back => line("M19 12H5.5M11 6l-6 6 6 6"),
        Glyph::Chevron => line("M9 6l6 6-6 6"),
        Glyph::Wrap => line("M4 6h16M4 11h13a3.5 3.5 0 0 1 0 7h-5m2.5-2.5L12 18l2.5 2.5M4 18h3"),
        Glyph::File => line("M6.5 3.5h7L18 8v12.5H6.5zM13.5 3.5V8H18"),
        Glyph::Sidebar => line("M4 6h16v12H4zM9 6v12"),
        Glyph::Chat => line("M5 5.5h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-8l-4.5 3.5v-3.5H5a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1z"),
        Glyph::Smile => line("M12 3.5a8.5 8.5 0 1 1 0 17 8.5 8.5 0 0 1 0-17zM8.5 14c.9 1.4 2.1 2 3.5 2s2.6-.6 3.5-2M9 9.5v.2M15 9.5v.2"),
        Glyph::Reply => line("M9.5 6 4 11.5 9.5 17M4 11.5h9a7 7 0 0 1 7 7"),
        Glyph::Copy => line("M10.5 8.500h7a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-7a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2zM15.5 8.500v-2a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2"),
        Glyph::Edit => line("M4.5 19.500l1-4.200L15.800 5a2.1 2.1 0 0 1 3 3L8.500 18.400zM13.800 7l3 3"),
        Glyph::Trash => line("M4.500 7h15M9.500 7V4.500h5V7M6.500 7l1 12.500h9l1-12.500M10 10.500v5.5M14 10.500v5.5"),
        Glyph::People => line("M9 5.500a3 3 0 1 1 0 6 3 3 0 0 1 0-6zM3.500 19a5.500 5.500 0 0 1 11 0M16 6.200a3 3 0 0 1 0 5.600M17 14a5.500 5.500 0 0 1 3.500 5"),
        Glyph::Star => line("M12 4l2.4 5 5.4.7-4 3.8 1 5.4L12 16.3 7.2 18.9l1-5.4-4-3.8 5.4-.7z"),
        Glyph::Machine => line("M5 5h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM8.5 19.5h7M12 16v3.5"),
        Glyph::Eye => line("M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6zM12 9.5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5z"),
        Glyph::EyeOff => line("M3 3l18 18M10.6 10.6a2.5 2.5 0 0 0 3.5 3.5M6.5 6.8C4.3 8.4 2.5 12 2.5 12s3.5 6 9.5 6c1.7 0 3.2-.4 4.5-1.1M9.8 6.2c.7-.1 1.4-.2 2.2-.2 6 0 9.5 6 9.5 6s-1 1.8-2.8 3.4"),
        Glyph::Folder => line("M3.5 7.5a1.5 1.5 0 0 1 1.5-1.5h4.5l2 2H19a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5H5a1.5 1.5 0 0 1-1.5-1.5v-10z"),
        Glyph::Key => line("M14.5 9.5a4 4 0 1 1-8 0 4 4 0 0 1 8 0zM13.5 12.5l6.5 6.5M17 16l2-2M19 18l1.5-1.5"),
        Glyph::Plug => line("M9 3.5v5M15 3.5v5M6.5 8.5h11v3a5.5 5.5 0 0 1-11 0v-3zM12 17v3.5"),
        Glyph::Refresh => line("M19.5 12a7.5 7.5 0 1 1-2.2-5.3L19.5 9M19.5 4.5V9H15"),
        Glyph::Branch => line(
            "M7 8.5a2.5 2.5 0 1 1 0-5 2.5 2.5 0 0 1 0 5zM7 20.5a2.5 2.5 0 1 1 0-5 2.5 2.5 0 0 1 0 5zM17 8.5a2.5 2.5 0 1 1 0-5 2.5 2.5 0 0 1 0 5zM7 8.5v7M17 8.5a6 6 0 0 1-6 6H9",
        ),
        Glyph::Download => line("M12 4.5v10.5M7.5 11l4.5 4.5L16.5 11M5 19.5h14"),
        Glyph::Upload => line("M12 15.5V5M7.5 9.5 12 5l4.5 4.5M5 19.5h14"),
        Glyph::Terminal => line("M4.5 6.5h15a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1zM7.5 10.5l2.5 2-2.5 2M12.5 14.5h4"),
        Glyph::Shield => line("M12 3.5 5 6.5v5c0 4.5 3 7.5 7 9 4-1.5 7-4.5 7-9v-5l-7-3z"),
        Glyph::Sun => line("M12 8.5a3.5 3.5 0 1 1 0 7 3.5 3.5 0 0 1 0-7zM12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6l1.4 1.4M17 17l1.4 1.4M5.6 18.4 7 17M17 7l1.4-1.4"),
        Glyph::Moon => line("M19.5 14.5A8 8 0 0 1 9.5 4.5a8 8 0 1 0 10 10z"),
        Glyph::Plate => line("M6 4.5h12a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5H6A1.5 1.5 0 0 1 4.5 18V6A1.5 1.5 0 0 1 6 4.5zM8 16h8"),
        Glyph::Square => line("M6 4.5h12a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5H6A1.5 1.5 0 0 1 4.5 18V6A1.5 1.5 0 0 1 6 4.5z"),
        Glyph::Minimize => line("M6.5 12h11"),
        Glyph::Maximize => line("M7.5 6.5h9a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1z"),
        Glyph::Restore => line("M6.5 10.5a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-6a1 1 0 0 1-1-1zM9.5 9.5v-2a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-2"),
    };

    view! {
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true">
            {shape}
        </svg>
    }
}
