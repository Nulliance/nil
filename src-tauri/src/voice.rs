//! Writes down what was said into the composer, through a speech service that
//! is already set up: an OpenAI or Google key, the custom endpoint, or a local
//! server that speaks OpenAI's API.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use crate::network::endpoint;
use crate::protocol::{AppSettings, LocalProtocol, ProviderKind, VoiceProvider};

/// The usual speech model for each kind of service.
const OPENAI_MODEL: &str = "gpt-4o-mini-transcribe";
const GOOGLE_MODEL: &str = "gemini-4-neon";
const WHISPER_MODEL: &str = "whisper-1";

/// What Gemini is asked to do with the recording.
const GOOGLE_INSTRUCTION: &str = "Write down exactly what is said in this recording, in the language \
it is spoken in. Reply with only the words, with no notes, labels or quotation marks. If nothing \
is said, reply with nothing.";

/// Where a recording goes to be written down.
#[derive(Debug, PartialEq)]
enum Service {
    /// An `/audio/transcriptions` endpoint, as OpenAI and Whisper servers have.
    Transcriptions {
        base: String,
        key: String,
        model: String,
    },
    Gemini {
        base: String,
        key: String,
        model: String,
    },
}

/// The service the voice setting points at, or the first one set up.
fn choose(settings: &AppSettings) -> Result<Service> {
    let voice = &settings.voice;
    let model = |usual: &str| {
        let own = voice.model.trim();
        if own.is_empty() { usual } else { own }.to_string()
    };
    let provider = |kind: ProviderKind, id: Option<&str>| {
        settings.providers.iter().find(|p| {
            p.enabled
                && p.kind == kind
                && id.is_none_or(|id| p.id == id)
                && !p.base_url.trim().is_empty()
        })
    };
    let base = |url: &str| url.trim().trim_end_matches('/').to_string();

    let openai = || {
        provider(ProviderKind::OpenAi, None)
            .filter(|p| !p.api_key.trim().is_empty())
            .map(|p| Service::Transcriptions {
                base: base(&p.base_url),
                key: p.api_key.trim().into(),
                model: model(OPENAI_MODEL),
            })
    };
    let google = || {
        provider(ProviderKind::Google, None)
            .filter(|p| !p.api_key.trim().is_empty())
            .map(|p| Service::Gemini {
                base: base(&p.base_url),
                key: p.api_key.trim().into(),
                model: model(GOOGLE_MODEL),
            })
    };
    let custom = || {
        provider(ProviderKind::OpenAiCompatible, Some("custom")).map(|p| {
            Service::Transcriptions {
                base: base(&p.base_url),
                key: p.api_key.trim().into(),
                model: model(WHISPER_MODEL),
            }
        })
    };
    let local = || {
        let server = &settings.local_server;
        let root = base(&server.base_url);
        (!root.is_empty()).then(|| Service::Transcriptions {
            base: if root.ends_with("/v1") { root } else { format!("{root}/v1") },
            key: server.api_key.trim().into(),
            model: model(WHISPER_MODEL),
        })
    };

    let chosen = match voice.provider {
        VoiceProvider::Auto => openai().or_else(google).or_else(custom).or_else(|| {
            // Ollama has no speech models, so only a server that speaks OpenAI's API
            (settings.local_server.protocol == LocalProtocol::OpenAiCompatible)
                .then(local)
                .flatten()
        }),
        VoiceProvider::OpenAi => openai(),
        VoiceProvider::Google => google(),
        VoiceProvider::Custom => custom(),
        VoiceProvider::Local => local(),
    };
    chosen.ok_or_else(|| {
        anyhow!(match voice.provider {
            VoiceProvider::Auto => "Voice input needs a speech service. Add an OpenAI or Google key in Settings → Providers, or pick one in Settings → General → Voice input.",
            VoiceProvider::OpenAi => "Voice input is set to OpenAI. Add your OpenAI key in Settings → Providers.",
            VoiceProvider::Google => "Voice input is set to Google. Add your Google key in Settings → Providers.",
            VoiceProvider::Custom => "Voice input is set to the custom endpoint. Add its address in Settings → Providers.",
            VoiceProvider::Local => "Voice input is set to the local server. Add its address in Settings → Providers.",
        })
    })
}

/// Writes down a WAV recording.
pub async fn transcribe(http: &reqwest::Client, settings: &AppSettings, wav: Vec<u8>) -> Result<String> {
    if wav.len() <= 44 {
        return Err(anyhow!("Nothing was recorded."));
    }
    let text = match choose(settings)? {
        Service::Transcriptions { base, key, model } => {
            let (boundary, body) = multipart(&model, &wav);
            let mut request = http
                .post(format!("{base}/audio/transcriptions"))
                .header(
                    reqwest::header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(body);
            if !key.is_empty() {
                request = request.bearer_auth(key);
            }
            let response = request
                .send()
                .await
                .map_err(|e| anyhow!("Nothing answered at {} ({}).", endpoint(&base), e.without_url()))?;
            let status = response.status();
            let raw = response.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(anyhow!(
                    "{} could not write it down ({status}): {}",
                    endpoint(&base),
                    error_text(&raw)
                ));
            }
            serde_json::from_str::<Value>(&raw)
                .ok()
                .and_then(|v| v.get("text").and_then(Value::as_str).map(str::to_string))
                .unwrap_or(raw)
        }
        Service::Gemini { base, key, model } => {
            use base64::Engine;
            let body = json!({
                "contents": [{
                    "role": "user",
                    "parts": [
                        { "text": GOOGLE_INSTRUCTION },
                        { "inline_data": {
                            "mime_type": "audio/wav",
                            "data": base64::engine::general_purpose::STANDARD.encode(&wav),
                        }},
                    ],
                }],
                "generationConfig": { "temperature": 0 },
            });
            let response = http
                .post(format!("{base}/v1beta/models/{model}:generateContent"))
                .header("x-goog-api-key", key)
                .json(&body)
                .send()
                .await
                .map_err(|e| anyhow!("Nothing answered at {} ({}).", endpoint(&base), e.without_url()))?;
            let status = response.status();
            let raw = response.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(anyhow!("Google could not write it down ({status}): {}", error_text(&raw)));
            }
            gemini_text(&raw)
        }
    };
    Ok(text.trim().to_string())
}

/// A `multipart/form-data` body holding the model and the recording.
fn multipart(model: &str, wav: &[u8]) -> (String, Vec<u8>) {
    let boundary = format!("nil-voice-{:016x}", wav.len() as u64 ^ 0x9e37_79b9_7f4a_7c15);
    let mut body = Vec::with_capacity(wav.len() + 400);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{model}\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\njson\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\n\
             Content-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

/// The words in a Gemini reply.
fn gemini_text(raw: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return String::new();
    };
    v.pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect()
}

/// The message in a service's error reply.
fn error_text(raw: &str) -> String {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("error"))
                .or_else(|| v.get("message"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| crate::tools::truncate_str(raw.trim(), 240))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::VoiceConfig;

    fn with_keys(openai: &str, google: &str) -> AppSettings {
        let mut settings = AppSettings::default();
        for p in &mut settings.providers {
            match p.kind {
                ProviderKind::OpenAi => p.api_key = openai.into(),
                ProviderKind::Google => p.api_key = google.into(),
                _ => {}
            }
        }
        settings
    }

    #[test]
    fn voice_uses_the_first_service_set_up() {
        let both = with_keys("sk-a", "g-b");
        assert!(matches!(
            choose(&both).unwrap(),
            Service::Transcriptions { ref model, .. } if model == OPENAI_MODEL
        ));

        let google = with_keys("", "g-b");
        assert!(matches!(choose(&google).unwrap(), Service::Gemini { .. }));

        // Ollama has no speech models, so nothing is set up
        let none = with_keys("", "");
        assert!(choose(&none).is_err());

        let mut whisper = with_keys("", "");
        whisper.local_server.protocol = LocalProtocol::OpenAiCompatible;
        whisper.local_server.base_url = "http://localhost:8000/".into();
        assert_eq!(
            choose(&whisper).unwrap(),
            Service::Transcriptions {
                base: "http://localhost:8000/v1".into(),
                key: String::new(),
                model: WHISPER_MODEL.into(),
            }
        );
    }

    #[test]
    fn a_chosen_service_and_model_win() {
        let mut settings = with_keys("sk-a", "g-b");
        settings.voice = VoiceConfig {
            provider: VoiceProvider::Google,
            model: " gemini-4-carbon ".into(),
        };
        assert!(matches!(
            choose(&settings).unwrap(),
            Service::Gemini { ref model, .. } if model == "gemini-4-carbon"
        ));
        settings.voice.provider = VoiceProvider::Custom;
        assert!(choose(&settings).is_err());
    }

    #[test]
    fn replies_become_text() {
        let raw = r#"{"candidates":[{"content":{"parts":[{"text":"Hello "},{"text":"there"}]}}]}"#;
        assert_eq!(gemini_text(raw), "Hello there");
        let (boundary, body) = multipart("whisper-1", b"RIFF");
        let body = String::from_utf8(body).unwrap();
        assert!(body.starts_with(&format!("--{boundary}\r\n")));
        assert!(body.contains("name=\"model\"\r\n\r\nwhisper-1\r\n"));
        assert!(body.ends_with(&format!("RIFF\r\n--{boundary}--\r\n")));
        assert_eq!(error_text(r#"{"error":{"message":"bad file"}}"#), "bad file");
    }
}
