//! The Nil Agent UI kit. Each part has one Rust file here and one stylesheet.

mod avatar;
mod bubble;
mod button;
mod chip;
mod choices;
mod composer;
mod emoji;
mod glide;
mod highlight;
mod icon;
mod kbd;
mod light;
mod logo;
mod markdown;
mod menu;
mod model_picker;
mod motion;
mod option_cards;
mod panel;
mod picture;
mod plan;
mod row;
mod status;
mod switch;
mod tex;
mod text_field;
mod thread;

pub use avatar::{Avatar, Faces, Look, LookEditor, Mark};
pub use bubble::{Bubble, Note, Quote, Reaction, Speaker, StreamingBubble, Typing};
pub use button::{Button, Size, Tone};
pub use chip::Chip;
pub use choices::{brand_choices, choices, icon_choices, swatch_choices};
pub use composer::{Attachments, Composer, SlashCommand, Submission};
pub use emoji::EmojiPicker;
pub use glide::glide;
pub use icon::{Glyph, Icon};
pub use kbd::Kbd;
pub use logo::Logo;
pub use markdown::{Markdown, MarkdownLine};
pub use menu::{Menu, MenuItem, MenuSeparator};
pub(crate) use menu::{cycle_tab, return_focus};
pub use model_picker::{Brand, BrandMark, Model, ModelChoice, ModelPicker, Provider};
pub use motion::{leave_behind, phase_of, presence, transition, Changing, Disclose, Phase};
pub use option_cards::option_cards;
pub use panel::Panel;
pub use picture::{is_image, Picture};
pub use plan::{LivePlan, Plan, PlanStep, Progress};
pub use row::Row;
pub use status::{Lamp, State, Status};
pub use switch::Switch;
pub use text_field::TextField;
pub use thread::{
    Act, Activity, Change, Reply, Said, Step, Steps, StreamingReply, StreamingText, TextStream,
    Thinking, ThinkingSoon, ThinkingStream,
};
