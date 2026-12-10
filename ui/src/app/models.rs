//! The model catalog: built-in models combined with any runtime-discovered
//! local models or user-added custom models from Settings.

use crate::{
    backend::{
        CustomModelConfig, MakerBrand, NamedModel, ReasoningEffort, CLAUDE_CODE_ID, CODEX_ID,
        OPENCODE_GO_ID,
    },
    components::{Brand, Model, Provider},
};

const fn brand(file: &'static str, plain: bool) -> Brand {
    Brand { file, plain }
}

pub const CLAUDE: Brand = brand("claude-color", false);
pub const GEMINI: Brand = brand("gemini-color", false);
pub const GPT: Brand = brand("openai", true);
pub const META: Brand = brand("meta-color", false);
pub const QWEN_MARK: Brand = brand("qwen-color", false);
pub const OPENCODE: Brand = brand("opencode", true);
pub const CLAUDE_CODE: Brand = brand("claudecode-color", false);
pub const CODEX: Brand = brand("codex-color", false);

pub const QWEN: &str = "qwen4-35b";
pub const SONNET: &str = "claude-sonnet-5-5";
pub const ASTRA: &str = "gpt-6.2-astra";
pub const NEON: &str = "gemini-4-neon";

pub const LOCAL_PROVIDER: &str = "This machine";
pub const ANTHROPIC_PROVIDER: &str = "Anthropic";
pub const OPENAI_PROVIDER: &str = "OpenAI";
pub const GOOGLE_PROVIDER: &str = "Google";
pub const OPENCODE_GO_PROVIDER: &str = "OpenCode Go";
pub const CLAUDE_CODE_PROVIDER: &str = "Claude Code";
pub const CODEX_PROVIDER: &str = "Codex";

/// Model ids run by the Claude Code and Codex programs carry these prefixes; the
/// backend hands the rest to the program as its model.
pub const CLAUDE_CODE_PREFIX: &str = "claude-code/";
pub const CODEX_PREFIX: &str = "codex/";

/// Picker IDs for Go models carry this prefix so they never collide with the same model
/// sold directly (Go also serves `claude-haiku-5-5`, `gpt-6-luna`…). The backend strips it.
pub const OPENCODE_GO_PREFIX: &str = "opencode-go/";

/// Codex's current line, shown until Codex's own list for the plan has loaded.
const CODEX_LINE: [(&str, &str); 4] = [
    ("gpt-6.2-sol", "GPT-6.2 Sol"),
    ("gpt-6.2-astra", "GPT-6.2 Astra"),
    ("gpt-6.1-terra", "GPT-6.1 Terra"),
    ("gpt-6-luna", "GPT-6 Luna"),
];

fn provider(name: &str, brand: Option<Brand>) -> Provider {
    Provider {
        name: name.into(),
        brand,
    }
}

fn provider_by_name(name: &str) -> Provider {
    match name {
        LOCAL_PROVIDER => provider(LOCAL_PROVIDER, None),
        ANTHROPIC_PROVIDER => provider(ANTHROPIC_PROVIDER, Some(CLAUDE)),
        OPENAI_PROVIDER => provider(OPENAI_PROVIDER, Some(GPT)),
        GOOGLE_PROVIDER => provider(GOOGLE_PROVIDER, Some(GEMINI)),
        OPENCODE_GO_PROVIDER => provider(OPENCODE_GO_PROVIDER, Some(OPENCODE)),
        CLAUDE_CODE_PROVIDER => provider(CLAUDE_CODE_PROVIDER, Some(CLAUDE_CODE)),
        CODEX_PROVIDER => provider(CODEX_PROVIDER, Some(CODEX)),
        other => provider(other, None),
    }
}

pub fn brand_for(maker: MakerBrand) -> Option<Brand> {
    match maker {
        MakerBrand::Claude => Some(CLAUDE),
        MakerBrand::OpenAi => Some(GPT),
        MakerBrand::Gemini => Some(GEMINI),
        MakerBrand::Meta => Some(META),
        MakerBrand::Qwen => Some(QWEN_MARK),
        MakerBrand::Local => None,
    }
}

fn builtin(id: &str, name: &str, maker: Brand, prov: &str) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        maker: Some(maker),
        provider: provider_by_name(prov),
        efforts: efforts_for(id, prov),
    }
}

/// Claude through Anthropic's API can also not think at all.
const THINKING: [ReasoningEffort; 4] = [
    ReasoningEffort::Off,
    ReasoningEffort::Low,
    ReasoningEffort::Medium,
    ReasoningEffort::High,
];
/// Models that always reason, and only take how hard.
const REASONING: [ReasoningEffort; 3] =
    [ReasoningEffort::Low, ReasoningEffort::Medium, ReasoningEffort::High];

/// The efforts a model can be asked for, as the backend sends them; none
/// where it sends nothing.
pub fn efforts_for(id: &str, provider: &str) -> &'static [ReasoningEffort] {
    let id = id.to_ascii_lowercase();
    match provider {
        CLAUDE_CODE_PROVIDER | CODEX_PROVIDER => &REASONING,
        ANTHROPIC_PROVIDER if id.starts_with("claude") => &THINKING,
        OPENAI_PROVIDER if openai_reasons(&id) => &REASONING,
        GOOGLE_PROVIDER if gemini_thinks(&id) => &REASONING,
        LOCAL_PROVIDER if id.contains("gpt-oss") => &REASONING,
        _ => &[],
    }
}

/// Gemini models whose thinking can be set: 2.5, and 3 onwards.
fn gemini_thinks(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("gemini-") else {
        return false;
    };
    let mut numbers = rest.split(|c: char| !c.is_ascii_digit());
    let major = numbers.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    let minor = numbers.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    major >= 3 || (major, minor) == (2, 5)
}

/// OpenAI's reasoning models: the o-series, and GPT-5 onwards.
fn openai_reasons(id: &str) -> bool {
    if ["o1", "o3", "o4"].iter().any(|series| id.starts_with(series)) {
        return true;
    }
    id.strip_prefix("gpt-")
        .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|major| major.parse::<u32>().ok())
        .is_some_and(|major| major >= 5)
}

/// The current line of each maker, plus any discovered local models, the models listed by
/// OpenCode Go, and custom models.
pub fn catalog(
    discovered_local: &[String],
    go_models: &[NamedModel],
    codex_models: &[NamedModel],
    custom: &[CustomModelConfig],
) -> Vec<Model> {
    let mut all = Vec::with_capacity(
        20 + discovered_local.len() + go_models.len() + codex_models.len() + custom.len(),
    );
    let mut seen = std::collections::HashSet::with_capacity(all.capacity());

    // Prepend discovered local models first without O(L*M) Vec::insert(0, ...) shifts
    // (preserve original reverse-prepend order where the last discovered ends up first)
    let builtins = [
        builtin(QWEN, "Qwen4 35B", QWEN_MARK, LOCAL_PROVIDER),
        builtin("muse-glimmer-30b", "Muse Glimmer 30B", META, LOCAL_PROVIDER),
        builtin("gpt-oss-120b", "gpt-oss 120B", GPT, LOCAL_PROVIDER),
        builtin("gpt-oss-20b", "gpt-oss 20B", GPT, LOCAL_PROVIDER),
        builtin("claude-fable-5-2", "Claude Fable 5.2", CLAUDE, ANTHROPIC_PROVIDER),
        builtin("claude-opus-5-5", "Claude Opus 5.5", CLAUDE, ANTHROPIC_PROVIDER),
        builtin(SONNET, "Claude Sonnet 5.5", CLAUDE, ANTHROPIC_PROVIDER),
        builtin("claude-haiku-5-5", "Claude Haiku 5.5", CLAUDE, ANTHROPIC_PROVIDER),
        builtin("gpt-6.2-astra", "GPT-6.2 Astra", GPT, OPENAI_PROVIDER),
        builtin("gpt-6.2-sol", "GPT-6.2 Sol", GPT, OPENAI_PROVIDER),
        builtin("gpt-6.1-terra", "GPT-6.1 Terra", GPT, OPENAI_PROVIDER),
        builtin("gpt-6-luna", "GPT-6 Luna", GPT, OPENAI_PROVIDER),
        builtin("gemini-4-carbon", "Gemini 4 Carbon", GEMINI, GOOGLE_PROVIDER),
        builtin("gemini-4-neon", "Gemini 4 Neon", GEMINI, GOOGLE_PROVIDER),
        builtin("gemini-4-hydrogen", "Gemini 4 Hydrogen", GEMINI, GOOGLE_PROVIDER),
        builtin("gemini-3.8-flash", "Gemini 3.8 Flash", GEMINI, GOOGLE_PROVIDER),
        builtin(
            "gemini-3.5-flash-lite",
            "Gemini 3.5 Flash-Lite",
            GEMINI,
            GOOGLE_PROVIDER,
        ),
        // Claude Code runs these by their full names
        builtin("claude-code/claude-opus-5-5", "Claude Opus 5.5", CLAUDE_CODE, CLAUDE_CODE_PROVIDER),
        builtin("claude-code/claude-sonnet-5-5", "Claude Sonnet 5.5", CLAUDE_CODE, CLAUDE_CODE_PROVIDER),
        builtin("claude-code/claude-haiku-5-5", "Claude Haiku 5.5", CLAUDE_CODE, CLAUDE_CODE_PROVIDER),
    ];

    let codex: Vec<(String, String)> = if codex_models.is_empty() {
        CODEX_LINE
            .iter()
            .map(|(id, name)| (format!("{CODEX_PREFIX}{id}"), (*name).to_string()))
            .collect()
    } else {
        codex_models.iter().map(|m| (m.id.clone(), m.name.clone())).collect()
    };

    for m in &builtins {
        seen.insert(m.id.clone());
    }
    for (id, _) in &codex {
        seen.insert(id.clone());
    }

    // Collect unique discovered local models in reverse so order matches original `insert(0)`
    let mut local_prepends = Vec::new();
    for local_id in discovered_local {
        if seen.insert(local_id.clone()) {
            local_prepends.push(Model {
                id: local_id.clone(),
                name: local_id.clone(),
                maker: infer_brand(local_id),
                provider: provider_by_name(LOCAL_PROVIDER),
                efforts: &[],
            });
        }
    }
    local_prepends.reverse();
    all.extend(local_prepends);
    all.extend(builtins);

    for (id, name) in codex {
        all.push(Model {
            id,
            name,
            maker: Some(CODEX),
            provider: provider_by_name(CODEX_PROVIDER),
            efforts: &REASONING,
        });
    }

    for go in go_models {
        let id = format!("{OPENCODE_GO_PREFIX}{}", go.id);
        if seen.insert(id.clone()) {
            all.push(Model {
                id,
                name: go.name.clone(),
                // A maker with a logo keeps it; the rest (Kimi, GLM, DeepSeek…) show Go's.
                maker: infer_brand(&go.id).or(Some(OPENCODE)),
                provider: provider_by_name(OPENCODE_GO_PROVIDER),
                efforts: &[],
            });
        }
    }

    for item in custom {
        if item.id.trim().is_empty() {
            continue;
        }
        if seen.insert(item.id.clone()) {
            let prov_name = if item.provider_name.trim().is_empty() {
                "Custom endpoint"
            } else {
                item.provider_name.trim()
            };
            all.push(Model {
                id: item.id.clone(),
                name: if item.name.trim().is_empty() {
                    item.id.clone()
                } else {
                    item.name.clone()
                },
                maker: brand_for(item.maker),
                provider: provider_by_name(prov_name),
                efforts: efforts_for(&item.id, prov_name),
            });
        }
    }

    all
}

fn infer_brand(id: &str) -> Option<Brand> {
    let lower = id.to_ascii_lowercase();
    if lower.contains("qwen") {
        Some(QWEN_MARK)
    } else if lower.contains("llama") || lower.contains("muse") {
        Some(META)
    } else if lower.contains("gpt") {
        Some(GPT)
    } else if lower.contains("claude") {
        Some(CLAUDE)
    } else if lower.contains("gemini") || lower.contains("gemma") {
        Some(GEMINI)
    } else {
        None
    }
}

/// The display name for a model id within a catalog.
pub fn name_in(models: &[Model], id: &str) -> String {
    models
        .iter()
        .find(|model| model.id == id)
        .map_or_else(|| id.to_string(), |model| model.name.clone())
}

/// Whether a model runs here, so that nothing it is sent leaves.
pub fn is_local_in(models: &[Model], id: &str) -> bool {
    models
        .iter()
        .find(|model| model.id == id)
        .is_some_and(|model| model.provider.name == LOCAL_PROVIDER)
}

/// Returns the provider ID ("anthropic", "openai", "google", "opencode-go", "custom") for a cloud model, or None if local.
pub fn provider_id_for(models: &[Model], id: &str) -> Option<&'static str> {
    // Go models are known by their prefix even before Go's model list has loaded.
    if id.starts_with(OPENCODE_GO_PREFIX) {
        return Some(OPENCODE_GO_ID);
    }
    if id.starts_with(CLAUDE_CODE_PREFIX) {
        return Some(CLAUDE_CODE_ID);
    }
    if id.starts_with(CODEX_PREFIX) {
        return Some(CODEX_ID);
    }
    let model = models.iter().find(|m| m.id == id)?;
    match model.provider.name.as_str() {
        LOCAL_PROVIDER => None,
        ANTHROPIC_PROVIDER => Some("anthropic"),
        OPENAI_PROVIDER => Some("openai"),
        GOOGLE_PROVIDER => Some("google"),
        OPENCODE_GO_PROVIDER => Some(OPENCODE_GO_ID),
        CLAUDE_CODE_PROVIDER => Some(CLAUDE_CODE_ID),
        CODEX_PROVIDER => Some(CODEX_ID),
        _ => Some("custom"),
    }
}
