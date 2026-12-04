//! A bot's mark: a five by five pattern of light in its own colors, after the
//! marks in Nulliance's nullbots. While the bot works, the pattern moves. Looks
//! are defined in `avatar.css`.

use std::sync::atomic::{AtomicU32, Ordering};

use leptos::prelude::*;

use super::{Button, Size, State};

static DRAWN: AtomicU32 = AtomicU32::new(0);

/// Each pattern by name. `1` takes the bot's color, `2` the signal color, and
/// `3` the bot's color, dimmed.
const PATTERNS: [(&str, [&str; 5]); 12] = [
    ("Null", [".1112", "1..21", "1.2.1", "12..1", "2111."]),
    ("Core", ["2...2", ".111.", ".121.", ".111.", "2...2"]),
    ("Glider", ["..2..", "...1.", ".111.", "3....", "....."]),
    ("Prompt", ["1....", ".1...", "..1..", ".1...", "1.222"]),
    ("Lambda", [".21..", "..1..", "..11.", ".1..1", "1...2"]),
    ("Kernel", ["..1..", ".1.1.", "1.2.1", ".1.1.", "..1.."]),
    ("Bus", ["..2..", "..1..", "21212", "..1..", "..2.."]),
    ("Registers", ["1112.", ".....", "12111", ".....", ".112."]),
    ("Fork", ["..2..", "..1..", ".111.", "1...1", "2...2"]),
    ("Ring", [".111.", "1...1", "1.2.1", "1...1", ".111."]),
    ("Parity", ["1.2.1", ".1.1.", "2.1.2", ".1.1.", "1.2.1"]),
    ("Signal", ["..2..", ".111.", "11111", ".111.", "..2.."]),
];

/// The colors offered for a bot. Any other can be chosen too.
const COLORS: [(&str, [u8; 3]); 12] = [
    ("Ice", [0x7f, 0xaf, 0xd4]),
    ("Bone", [0xef, 0xed, 0xe6]),
    ("Phosphor", [0x4f, 0xd9, 0x92]),
    ("Amber", [0xf0, 0xb4, 0x54]),
    ("Coral", [0xeb, 0x70, 0x79]),
    ("Violet", [0xb1, 0x97, 0xfc]),
    ("Sky", [0x38, 0xbd, 0xf8]),
    ("Pink", [0xf4, 0x72, 0xb6]),
    ("Lime", [0xa3, 0xe6, 0x35]),
    ("Orange", [0xfb, 0x92, 0x3c]),
    ("Slate", [0x94, 0xa3, 0xb8]),
    ("Sand", [0xe2, 0xc7, 0x99]),
];

const AMBER: [u8; 3] = [0xf0, 0xb4, 0x54];
const BONE: [u8; 3] = [0xf5, 0xf3, 0xec];
const SIGNALS: [[u8; 3]; 6] = [
    [0x7f, 0xaf, 0xd4],
    AMBER,
    [0x4f, 0xd9, 0x92],
    [0xeb, 0x70, 0x79],
    [0xb1, 0x97, 0xfc],
    BONE,
];

/// How many ways a pattern can move.
const MOTIONS: usize = 6;

/// What a bot looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub color: [u8; 3],
    pub pattern: usize,
    motion: usize,
    signal: usize,
}

fn hash(text: &str) -> u32 {
    text.encode_utf16().fold(2_166_136_261, |sum, unit| {
        (sum ^ u32::from(unit)).wrapping_mul(16_777_619)
    })
}

fn distance(a: [u8; 3], b: [u8; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(&a, b)| (f64::from(a) - f64::from(b)).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn mix(a: [u8; 3], b: u8, amount: f64) -> String {
    hex(a.map(|v| (f64::from(v) + (f64::from(b) - f64::from(v)) * amount).round() as u8))
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn luminance(color: [u8; 3]) -> f64 {
    let [r, g, b] = color.map(|v| {
        let v = f64::from(v) / 255.0;
        if v <= 0.039_28 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

impl Look {
    /// The look a name suggests, so that a new bot arrives with one of its own.
    pub fn suggested(name: &str) -> Self {
        let name = name.trim().to_lowercase();
        Self::from_seeds(
            hash(&name),
            hash(&format!("{name}|cycle")),
            hash(&format!("{name}|color")),
        )
    }

    fn from_seeds(first: u32, second: u32, third: u32) -> Self {
        let color = COLORS[third as usize % COLORS.len()].1;
        let apart: Vec<usize> = (0..SIGNALS.len())
            .filter(|&i| distance(color, SIGNALS[i]) > 65.0)
            .collect();
        let signal = apart
            .get((first ^ second) as usize % apart.len().max(1))
            .copied()
            .unwrap_or(1);
        Self {
            color,
            pattern: first as usize % PATTERNS.len(),
            motion: second as usize % MOTIONS,
            signal,
        }
    }

    /// Another look, picked as if by chance.
    pub fn shuffled(self) -> Self {
        let turn = DRAWN.fetch_add(1, Ordering::Relaxed);
        let seed = format!("{self:?}{turn}");
        let mut next = Self::from_seeds(
            hash(&seed),
            hash(&format!("{seed}|cycle")),
            hash(&format!("{seed}|color")),
        );
        if next.pattern == self.pattern {
            next.pattern = (next.pattern + 1) % PATTERNS.len();
        }
        next
    }

    pub fn hex(self) -> String {
        hex(self.color)
    }

    /// This look in another color, given as `#rrggbb`.
    pub fn colored(self, text: &str) -> Option<Self> {
        let digits = text
            .strip_prefix('#')
            .filter(|d| d.len() == 6 && d.is_ascii())?;
        let part = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
        Some(Self {
            color: [part(0)?, part(2)?, part(4)?],
            ..self
        })
    }

    /// Whether words set on this color read better dark than light.
    pub fn is_pale(self) -> bool {
        // Where white and near black contrast equally well
        luminance(self.color) > 0.19
    }
}

/// The pattern itself. `moving` sets it going, and `waiting` turns the signal
/// amber.
fn pixels(look: Look, moving: bool, waiting: bool) -> impl IntoView {
    let primary = look.color;
    let signal = SIGNALS[look.signal % SIGNALS.len()];
    let signal = if waiting {
        AMBER
    } else if distance(primary, signal) >= 58.0 {
        signal
    } else if distance(primary, BONE) > 75.0 {
        BONE
    } else {
        AMBER
    };
    let drawn = DRAWN.fetch_add(1, Ordering::Relaxed);
    let own = format!("mark-{drawn}-own");
    let lit = format!("mark-{drawn}-lit");
    // Bots seen side by side keep different time
    let phase = f64::from(hash(&format!("{look:?}")) % 3000) / 1000.0;

    let (_, grid) = PATTERNS[look.pattern % PATTERNS.len()];
    let mut cells = Vec::new();
    let mut count = 0.0_f64;
    for (r, row) in grid.iter().enumerate() {
        for (c, cell) in row.chars().enumerate() {
            if cell == '.' {
                continue;
            }
            let signalling = cell == '2';
            let (r, c) = (r as f64, c as f64);
            let (class, delay) = match (look.motion, signalling) {
                // Clock
                (0, true) => ("px-sig", (count % 2.0) * 0.42),
                (0, false) => ("px-hold", (r + c) * 0.1),
                // Scan
                (1, true) => ("px-sig", r * 0.22 + c * 0.03),
                (1, false) => ("px-scan", r * 0.22 + c * 0.03),
                // Cascade
                (2, true) => ("px-sig", count * 0.13),
                (2, false) => ("px-pipe", count * 0.13),
                // Parity
                (3, true) => ("px-sig", ((r + c) % 2.0) * 0.65),
                (3, false) => ("px-bit", ((r + c) % 2.0) * 0.65),
                // Converge
                (4, true) => ("px-sig", (2.85 - (r - 2.0).hypot(c - 2.0)) * 0.24),
                (4, false) => ("px-pipe", (2.85 - (r - 2.0).hypot(c - 2.0)) * 0.24),
                // Steady
                (_, true) => ("px-sig", count * 0.3),
                (_, false) => ("", 0.0),
            };
            let class = if moving { class } else { "" };
            let delay = (!class.is_empty()).then(|| format!("--px-d:{:.2}s", -(phase + delay)));
            let x = 2.0 + c * 12.35;
            let y = 2.0 + r * 12.35;
            let square = |x: f64, y: f64, side: &'static str, round: &'static str, fill: String| {
                view! {
                    <rect
                        x=format!("{x:.2}")
                        y=format!("{y:.2}")
                        width=side
                        height=side
                        attr:rx=round
                        fill=fill
                    />
                }
            };
            cells.push(if signalling {
                view! {
                    <g class=class style=delay>
                        <g opacity="0.22">{square(x - 1.2, y - 1.2, "13", "3.6", hex(signal))}</g>
                        {square(x, y, "10.6", "2.6", format!("url(#{lit})"))}
                    </g>
                }
                .into_any()
            } else {
                view! {
                    <g class=class style=delay opacity=(cell == '3').then_some("0.45")>
                        {square(x, y, "10.6", "2.6", format!("url(#{own})"))}
                    </g>
                }
                .into_any()
            });
            count += 1.0;
        }
    }

    view! {
        <svg viewBox="0 0 64 64" aria-hidden="true">
            <defs>
                <linearGradient id=own.clone() x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0" stop-color=mix(primary, 255, 0.24) />
                    <stop offset="1" stop-color=mix(primary, 0, 0.14) />
                </linearGradient>
                <linearGradient id=lit.clone() x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0" stop-color=mix(signal, 255, 0.34) />
                    <stop offset="1" stop-color=mix(signal, 0, 0.08) />
                </linearGradient>
            </defs>
            {cells}
        </svg>
    }
}

/// A bot's mark on a small dark glass.
#[component]
pub fn Avatar(
    #[prop(into)] look: Signal<Look>,
    #[prop(optional)] large: bool,
    /// Sets the pattern moving while this is working or waiting.
    #[prop(into, optional)]
    state: Signal<State>,
) -> impl IntoView {
    let doing = Memo::new(move |_| state.get());
    view! {
        <span
            class="avatar rimmed"
            class=("avatar--large", large)
            class=("is-working", move || doing.get() == State::Working)
            class=("is-waiting", move || doing.get() == State::Waiting)
            aria-hidden="true"
        >
            {move || {
                let doing = doing.get();
                pixels(
                    look.get(),
                    matches!(doing, State::Working | State::Waiting),
                    doing == State::Waiting,
                )
            }}
        </span>
    }
}

/// A group's mark: two of its bots, one behind the other.
#[component]
pub fn Faces(
    #[prop(into)] looks: Signal<Vec<Look>>,
    #[prop(optional)] large: bool,
) -> impl IntoView {
    view! {
        <span class="faces" class=("faces--large", large) aria-hidden="true">
            {move || {
                looks
                    .get()
                    .into_iter()
                    .take(2)
                    .map(|look| view! { <Avatar look=Signal::stored(look) /> })
                    .collect_view()
            }}
        </span>
    }
}

/// What leads a name: a bot's mark, or a group's.
#[derive(Clone, Copy)]
pub enum Mark {
    Bot(Signal<Look>),
    Group(Signal<Vec<Look>>),
}

impl Mark {
    pub fn draw(self, large: bool, state: Signal<State>) -> AnyView {
        match self {
            Mark::Bot(look) => view! { <Avatar look=look large=large state=state /> }.into_any(),
            Mark::Group(looks) => view! { <Faces looks=looks large=large /> }.into_any(),
        }
    }
}

/// Chooses a bot's pattern and color.
#[component]
pub fn LookEditor(
    look: RwSignal<Look>,
    /// Called whenever the person picks something.
    #[prop(optional)]
    on_edit: Option<Callback<()>>,
) -> impl IntoView {
    let pick = move |next: Look| {
        look.set(next);
        if let Some(on_edit) = on_edit {
            on_edit.run(());
        }
    };
    let color = Memo::new(move |_| look.get().color);

    let patterns = (0..PATTERNS.len())
        .map(|pattern| {
            let name = PATTERNS[pattern].0;
            let shown = Signal::derive(move || Look {
                pattern,
                ..look.get()
            });
            view! {
                <button
                    type="button"
                    class="look__pattern"
                    class:is-chosen=move || look.get().pattern == pattern
                    aria-pressed=move || (look.get().pattern == pattern).to_string()
                    aria-label=name
                    title=name
                    on:click=move |_| pick(Look { pattern, ..look.get_untracked() })
                >
                    <Avatar look=shown large=true />
                </button>
            }
        })
        .collect_view();

    let colors = COLORS
        .into_iter()
        .map(|(name, value)| {
            view! {
                <button
                    type="button"
                    class="look__color"
                    style:--swatch=hex(value)
                    class:is-chosen=move || color.get() == value
                    aria-pressed=move || (color.get() == value).to_string()
                    aria-label=name
                    title=name
                    on:click=move |_| pick(Look { color: value, ..look.get_untracked() })
                ></button>
            }
        })
        .collect_view();
    let own = Memo::new(move |_| !COLORS.iter().any(|(_, value)| *value == color.get()));

    let shuffle = Callback::new(move |()| pick(look.get_untracked().shuffled()));

    view! {
        <div class="look">
            <div class="look__head">
                <Avatar look=look large=true state=State::Working />
                <p class="look__note">"What you say to it takes its color."</p>
                <Button label="Shuffle" size=Size::Small on_press=shuffle />
            </div>
            <div class="look__row" role="group" aria-label="Pattern">{patterns}</div>
            <div class="look__row" role="group" aria-label="Color">
                {colors}
                <label
                    class="look__color look__color--own"
                    class:is-chosen=move || own.get()
                    title="Any color"
                >
                    <span class="visually-hidden">"Any color"</span>
                    <input
                        type="color"
                        prop:value=move || look.get().hex()
                        on:input=move |event| {
                            if let Some(next) = look.get_untracked().colored(&event_target_value(&event)) {
                                pick(next);
                            }
                        }
                    />
                </label>
            </div>
        </div>
    }
}
