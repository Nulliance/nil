//! Records speech from the microphone for the composer, as a WAV file every
//! speech service accepts: one channel, 16 kHz, 16-bit.

use std::{cell::RefCell, rc::Rc};

use leptos::{
    prelude::window,
    wasm_bindgen::{closure::Closure, JsCast, JsValue},
};
use web_sys::{
    js_sys::Reflect, AudioContext, AudioProcessingEvent, MediaStream, MediaStreamAudioSourceNode,
    MediaStreamConstraints, MediaStreamTrack, ScriptProcessorNode,
};

/// The rate speech services work at; more only makes the file larger.
const SPEECH_RATE: u32 = 16_000;
/// How long one recording may run, in seconds.
pub const LONGEST: u32 = 300;

/// A recording under way.
pub struct Recorder {
    context: AudioContext,
    stream: MediaStream,
    source: MediaStreamAudioSourceNode,
    node: ScriptProcessorNode,
    samples: Rc<RefCell<Vec<f32>>>,
    _on_audio: Closure<dyn FnMut(AudioProcessingEvent)>,
}

impl Recorder {
    /// Asks for the microphone and starts listening. `on_level` hears how loud
    /// each moment is, from 0 to 1.
    pub async fn start(on_level: impl Fn(f32) + 'static) -> Result<Self, String> {
        let devices = window()
            .navigator()
            .media_devices()
            .map_err(|_| "This window has no access to a microphone.".to_string())?;
        let constraints = MediaStreamConstraints::new();
        constraints.set_audio(&JsValue::TRUE);
        let asked = devices
            .get_user_media_with_constraints(&constraints)
            .map_err(microphone_error)?;
        let stream: MediaStream = wasm_bindgen_futures::JsFuture::from(asked)
            .await
            .map_err(microphone_error)?
            .unchecked_into();

        let setup = || -> Result<Recorder, JsValue> {
            let context = AudioContext::new()?;
            let source = context.create_media_stream_source(&stream)?;
            let node = context
                .create_script_processor_with_buffer_size_and_number_of_input_channels_and_number_of_output_channels(
                    4096, 1, 1,
                )?;
            let samples = Rc::new(RefCell::new(Vec::<f32>::new()));
            let heard = samples.clone();
            let on_audio = Closure::<dyn FnMut(AudioProcessingEvent)>::new(
                move |event: AudioProcessingEvent| {
                    let Ok(chunk) = event.input_buffer().and_then(|b| b.get_channel_data(0))
                    else {
                        return;
                    };
                    on_level(loudness(&chunk));
                    heard.borrow_mut().extend_from_slice(&chunk);
                },
            );
            node.set_onaudioprocess(Some(on_audio.as_ref().unchecked_ref()));
            source.connect_with_audio_node(&node)?;
            // The node only runs while it leads somewhere; it writes silence
            node.connect_with_audio_node(&context.destination())?;
            let _ = context.resume();
            Ok(Recorder {
                context,
                stream: stream.clone(),
                source,
                node,
                samples,
                _on_audio: on_audio,
            })
        };
        setup().map_err(|_| {
            stop_tracks(&stream);
            "The microphone could not be started.".to_string()
        })
    }

    /// Stops listening and gives the recording as a WAV file.
    pub fn finish(self) -> Vec<u8> {
        let rate = self.context.sample_rate();
        let samples = std::mem::take(&mut *self.samples.borrow_mut());
        self.release();
        wav(&downsample(&samples, rate, SPEECH_RATE as f32))
    }

    /// Stops listening and lets the microphone go.
    pub fn release(self) {
        self.node.set_onaudioprocess(None);
        let _ = self.source.disconnect();
        let _ = self.node.disconnect();
        let _ = self.context.close();
        stop_tracks(&self.stream);
    }
}

fn stop_tracks(stream: &MediaStream) {
    for track in stream.get_tracks() {
        if let Ok(track) = track.dyn_into::<MediaStreamTrack>() {
            track.stop();
        }
    }
}

/// Says why the microphone could not be had, in the person's terms.
fn microphone_error(error: JsValue) -> String {
    let name = Reflect::get(&error, &"name".into())
        .ok()
        .and_then(|n| n.as_string())
        .unwrap_or_default();
    match name.as_str() {
        "NotAllowedError" | "SecurityError" => {
            "Microphone access was turned down. Allow it for Nil Agent in your system's privacy settings."
        }
        "NotFoundError" | "OverconstrainedError" => "No microphone was found.",
        "NotReadableError" | "AbortError" => "The microphone is in use by something else.",
        _ => "The microphone could not be started.",
    }
    .to_string()
}

/// How loud a stretch of sound is, from 0 to 1, scaled so speech fills it.
fn loudness(chunk: &[f32]) -> f32 {
    if chunk.is_empty() {
        return 0.0;
    }
    let power = chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32;
    (power.sqrt() * 6.0).min(1.0)
}

/// Brings sound down to a lower rate, averaging what falls between samples.
fn downsample(samples: &[f32], from: f32, to: f32) -> Vec<f32> {
    if from <= to || samples.is_empty() {
        return samples.to_vec();
    }
    let step = from / to;
    let count = (samples.len() as f32 / step) as usize;
    (0..count)
        .map(|i| {
            let start = (i as f32 * step) as usize;
            let end = (((i + 1) as f32 * step) as usize).clamp(start + 1, samples.len());
            samples[start..end].iter().sum::<f32>() / (end - start) as f32
        })
        .collect()
}

/// A mono 16-bit WAV file of the samples, at the speech rate.
fn wav(samples: &[f32]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // plain samples
    out.extend_from_slice(&1u16.to_le_bytes()); // one channel
    out.extend_from_slice(&SPEECH_RATE.to_le_bytes());
    out.extend_from_slice(&(SPEECH_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_become_speech_rate_wav() {
        let second: Vec<f32> = (0..48_000).map(|i| if i % 2 == 0 { 0.5 } else { -0.5 }).collect();
        let low = downsample(&second, 48_000.0, 16_000.0);
        assert_eq!(low.len(), 16_000);
        assert!(low.iter().all(|s| s.abs() < 0.2));

        let file = wav(&low);
        assert_eq!(file.len(), 44 + 32_000);
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(&file[24..28], &16_000u32.to_le_bytes());
        assert_eq!(&file[40..44], &32_000u32.to_le_bytes());

        assert_eq!(loudness(&[]), 0.0);
        assert_eq!(loudness(&[1.0, -1.0]), 1.0);
    }
}
