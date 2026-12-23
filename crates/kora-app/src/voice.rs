//! Speech: spoken answers (feature `voice`) and offline listening with a
//! wake word (feature `stt`). Audio is never written to disk or sent anywhere.

use std::sync::mpsc::Sender;

/// Spoken answers through the operating system's offline voices.
pub struct Speaker {
    #[cfg(feature = "voice")]
    tts: Option<tts::Tts>,
}

/// Long answers are cut for speech; the full text stays on screen.
pub const MAX_SPOKEN_CHARS: usize = 500;

impl Speaker {
    pub fn new() -> Self {
        Self {
            #[cfg(feature = "voice")]
            tts: tts::Tts::default().ok(),
        }
    }

    pub fn available(&self) -> bool {
        #[cfg(feature = "voice")]
        {
            self.tts.is_some()
        }
        #[cfg(not(feature = "voice"))]
        {
            false
        }
    }

    /// Picks a voice matching the language code ("tr", "ar", "en") when one is installed.
    pub fn speak(&mut self, text: &str, lang: &str) {
        let spoken: String = text.chars().take(MAX_SPOKEN_CHARS).collect();
        #[cfg(feature = "voice")]
        if let Some(tts) = self.tts.as_mut() {
            if let Ok(voices) = tts.voices() {
                if let Some(v) = voices.iter().find(|v| v.language().primary_language() == lang) {
                    let _ = tts.set_voice(v);
                }
            }
            let _ = tts.speak(spoken, true);
        }
        #[cfg(not(feature = "voice"))]
        let _ = (spoken, lang);
    }

    pub fn stop(&mut self) {
        #[cfg(feature = "voice")]
        if let Some(tts) = self.tts.as_mut() {
            let _ = tts.stop();
        }
    }
}

/// Events from the listener thread.
#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "stt"), allow(dead_code))]
pub enum Heard {
    Wake,
    Command(String),
    Level(f32),
    Error(String),
}

/// True when `text` starts with the wake word or one of its aliases.
#[cfg_attr(not(feature = "stt"), allow(dead_code))]
pub fn is_wake(text: &str, wake: &str, aliases: &[String]) -> bool {
    let folded = kora_core::fold::prepare(text).folded;
    let first = folded.split_whitespace().next().unwrap_or("");
    let wake = kora_core::fold::fold(wake);
    first == wake || aliases.iter().any(|a| kora_core::fold::fold(a) == first)
}

/// Starts offline listening. Before the wake word, nothing is kept.
#[cfg(feature = "stt")]
pub fn listen(model_dir: std::path::PathBuf, wake: String, aliases: Vec<String>, tx: Sender<Heard>) {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    std::thread::spawn(move || {
        let Some(model) = vosk::Model::new(model_dir.to_string_lossy()) else {
            let _ = tx.send(Heard::Error("Konuşma modeli yüklenemedi.".into()));
            return;
        };
        let host = cpal::default_host();
        let Some(device) = host.default_input_device() else {
            let _ = tx.send(Heard::Error("Mikrofon bulunamadı.".into()));
            return;
        };
        let Ok(config) = device.default_input_config() else { return };
        let rate = config.sample_rate().0 as f32;
        let channels = config.channels() as usize;
        let Some(mut rec) = vosk::Recognizer::new(&model, rate) else { return };
        let (atx, arx) = std::sync::mpsc::channel::<Vec<i16>>();
        let stream = device.build_input_stream(
            &config.into(),
            move |data: &[f32], _| {
                let mono: Vec<i16> = data.chunks(channels).map(|c| (c[0] * i16::MAX as f32) as i16).collect();
                let _ = atx.send(mono);
            },
            |_| {},
            None,
        );
        let Ok(stream) = stream else {
            let _ = tx.send(Heard::Error("Mikrofon açılamadı.".into()));
            return;
        };
        let _ = stream.play();
        let mut awake_until: Option<std::time::Instant> = None;
        for chunk in arx {
            let level = chunk.iter().map(|s| (*s as f32 / i16::MAX as f32).abs()).fold(0.0, f32::max);
            let _ = tx.send(Heard::Level(level));
            if let Ok(vosk::DecodingState::Finalized) = rec.accept_waveform(&chunk) {
                let text = rec.result().single().map(|r| r.text.to_string()).unwrap_or_default();
                if text.trim().is_empty() {
                    continue;
                }
                let awake = awake_until.map(|t| t > std::time::Instant::now()).unwrap_or(false);
                if is_wake(&text, &wake, &aliases) {
                    let rest: String = text.split_whitespace().skip(1).collect::<Vec<_>>().join(" ");
                    if rest.split_whitespace().count() >= 2 {
                        let _ = tx.send(Heard::Command(rest));
                    } else {
                        let _ = tx.send(Heard::Wake);
                    }
                    awake_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(10));
                } else if awake {
                    let _ = tx.send(Heard::Command(text));
                    awake_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(10));
                }
            }
        }
    });
}

#[cfg(not(feature = "stt"))]
pub fn listen(_model_dir: std::path::PathBuf, _wake: String, _aliases: Vec<String>, tx: Sender<Heard>) {
    let _ = tx.send(Heard::Error("Bu sürüm sesli dinleme olmadan derlendi (stt özelliği kapalı).".into()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_word_and_aliases() {
        let aliases = vec!["kore".to_string(), "kura".to_string()];
        assert!(is_wake("Kora", "Kora", &aliases));
        assert!(is_wake("kore saat kaç", "Kora", &aliases));
        assert!(!is_wake("koray geldi", "Kora", &aliases));
    }
}
