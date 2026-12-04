//! The models on offer. A sample, like everything else in the mockup.

use crate::components::{Brand, Model, Provider};

const fn brand(file: &'static str, plain: bool) -> Brand {
    Brand { file, plain }
}

const CLAUDE: Brand = brand("claude-color", false);
const GEMINI: Brand = brand("gemini-color", false);
const GPT: Brand = brand("openai", true);
const META: Brand = brand("meta-color", false);
const QWEN_MARK: Brand = brand("qwen-color", false);

const fn provider(name: &'static str, brand: Option<&'static Brand>) -> Provider {
    Provider { name, brand }
}

const LOCAL: Provider = provider("This machine", None);
const ANTHROPIC: Provider = provider("Anthropic", Some(&CLAUDE));
const OPENAI: Provider = provider("OpenAI", Some(&GPT));
const GOOGLE: Provider = provider("Google", Some(&GEMINI));

const fn model(
    id: &'static str,
    name: &'static str,
    maker: &'static Brand,
    provider: &'static Provider,
) -> Model {
    Model {
        id,
        name,
        maker,
        provider,
    }
}

pub const QWEN: &str = "qwen4-35b";
pub const SONNET: &str = "claude-sonnet-5-5";
pub const ASTRA: &str = "gpt-6.2-astra";
pub const NEON: &str = "gemini-4-neon";

/// The current line of each maker, as of December 2026.
pub static MODELS: [Model; 17] = [
    model(QWEN, "Qwen4 35B", &QWEN_MARK, &LOCAL),
    model("muse-glimmer-30b", "Muse Glimmer 30B", &META, &LOCAL),
    model("gpt-oss-120b", "gpt-oss 120B", &GPT, &LOCAL),
    model("gpt-oss-20b", "gpt-oss 20B", &GPT, &LOCAL),
    model("claude-fable-5-2", "Claude Fable 5.2", &CLAUDE, &ANTHROPIC),
    model("claude-opus-5-5", "Claude Opus 5.5", &CLAUDE, &ANTHROPIC),
    model(SONNET, "Claude Sonnet 5.5", &CLAUDE, &ANTHROPIC),
    model("claude-haiku-5-5", "Claude Haiku 5.5", &CLAUDE, &ANTHROPIC),
    model("gpt-6.2-astra", "GPT-6.2 Astra", &GPT, &OPENAI),
    model("gpt-6.2-sol", "GPT-6.2 Sol", &GPT, &OPENAI),
    model("gpt-6.1-terra", "GPT-6.1 Terra", &GPT, &OPENAI),
    model("gpt-6-luna", "GPT-6 Luna", &GPT, &OPENAI),
    model("gemini-4-carbon", "Gemini 4 Carbon", &GEMINI, &GOOGLE),
    model("gemini-4-neon", "Gemini 4 Neon", &GEMINI, &GOOGLE),
    model("gemini-4-hydrogen", "Gemini 4 Hydrogen", &GEMINI, &GOOGLE),
    model("gemini-3.8-flash", "Gemini 3.8 Flash", &GEMINI, &GOOGLE),
    model(
        "gemini-3.5-flash-lite",
        "Gemini 3.5 Flash-Lite",
        &GEMINI,
        &GOOGLE,
    ),
];

/// The display name for a model id.
pub fn name(id: &'static str) -> &'static str {
    MODELS
        .iter()
        .find(|model| model.id == id)
        .map_or(id, |model| model.name)
}

/// Whether a model runs here, so that nothing it is sent leaves.
pub fn is_local(id: &str) -> bool {
    MODELS
        .iter()
        .any(|model| model.id == id && model.provider.brand.is_none())
}
