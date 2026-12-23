//! Live control executor: takes screenshots, asks the model for the next
//! step, runs it through the safety gate and moves the mouse.
//!
//! The owner always has priority: if the mouse moves away from where KORA
//! left it, the task pauses at once.

#[cfg(feature = "live")]
use kora_core::live::{gate, Gate, LiveAction, Session};
use kora_core::live::Step;
use kora_core::llm::ChatModel;
use std::sync::atomic::AtomicBool;
#[cfg(feature = "live")]
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "live"), allow(dead_code))]
pub enum LiveEvent {
    Step(Step),
    NeedsApproval(Step),
    Refused(String),
    Paused(String),
    Finished(String),
    Error(String),
}

pub enum LiveReply {
    Approve,
    Deny,
}

#[cfg(feature = "live")]
mod io {
    use base64::Engine as _;
    use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};

    pub struct Screen {
        pub width: u32,
        pub height: u32,
        pub jpeg_b64: String,
    }

    pub fn capture() -> Result<Screen, String> {
        let monitor = xcap::Monitor::all().map_err(|e| e.to_string())?.into_iter().find(|m| m.is_primary().unwrap_or(false)).ok_or("Ekran bulunamadı.")?;
        let img = monitor.capture_image().map_err(|e| e.to_string())?;
        let (width, height) = (img.width(), img.height());
        let rgb = image::DynamicImage::ImageRgba8(img).resize(1280, 1280, image::imageops::FilterType::Triangle).to_rgb8();
        let mut buf = std::io::Cursor::new(Vec::new());
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 70).encode_image(&rgb).map_err(|e| e.to_string())?;
        Ok(Screen { width, height, jpeg_b64: base64::engine::general_purpose::STANDARD.encode(buf.into_inner()) })
    }

    pub struct Hands {
        enigo: Enigo,
        last: Option<(i32, i32)>,
    }

    impl Hands {
        pub fn new() -> Result<Self, String> {
            Ok(Self { enigo: Enigo::new(&Settings::default()).map_err(|e| e.to_string())?, last: None })
        }

        /// True when the owner moved the mouse since KORA's last move.
        pub fn owner_took_over(&self) -> bool {
            match (self.last, self.enigo.location()) {
                (Some((x, y)), Ok((cx, cy))) => (x - cx).abs() > 8 || (y - cy).abs() > 8,
                _ => false,
            }
        }

        pub fn click(&mut self, x: i32, y: i32, double: bool) -> Result<(), String> {
            self.enigo.move_mouse(x, y, Coordinate::Abs).map_err(|e| e.to_string())?;
            self.enigo.button(Button::Left, Direction::Click).map_err(|e| e.to_string())?;
            if double {
                self.enigo.button(Button::Left, Direction::Click).map_err(|e| e.to_string())?;
            }
            self.last = Some((x, y));
            Ok(())
        }

        pub fn type_text(&mut self, text: &str) -> Result<(), String> {
            self.enigo.text(text).map_err(|e| e.to_string())
        }

        pub fn scroll(&mut self, dy: i32) -> Result<(), String> {
            self.enigo.scroll(dy, Axis::Vertical).map_err(|e| e.to_string())
        }

        pub fn key(&mut self, combo: &str) -> Result<(), String> {
            let parts: Vec<String> = combo.split('+').map(|p| p.trim().to_lowercase()).collect();
            let to_key = |p: &str| -> Option<Key> {
                Some(match p {
                    "ctrl" | "control" => Key::Control,
                    "alt" => Key::Alt,
                    "shift" => Key::Shift,
                    "win" | "meta" => Key::Meta,
                    "enter" | "return" => Key::Return,
                    "tab" => Key::Tab,
                    "esc" | "escape" => Key::Escape,
                    "backspace" => Key::Backspace,
                    "delete" => Key::Delete,
                    "up" => Key::UpArrow,
                    "down" => Key::DownArrow,
                    "left" => Key::LeftArrow,
                    "right" => Key::RightArrow,
                    "space" => Key::Space,
                    s if s.chars().count() == 1 => Key::Unicode(s.chars().next()?),
                    _ => return None,
                })
            };
            let keys: Vec<Key> = parts.iter().map(|p| to_key(p).ok_or(format!("Bilinmeyen tuş: {p}"))).collect::<Result<_, _>>()?;
            let (mods, last) = keys.split_at(keys.len().saturating_sub(1));
            for k in mods {
                self.enigo.key(*k, Direction::Press).map_err(|e| e.to_string())?;
            }
            for k in last {
                self.enigo.key(*k, Direction::Click).map_err(|e| e.to_string())?;
            }
            for k in mods.iter().rev() {
                self.enigo.key(*k, Direction::Release).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
    }
}

/// Runs one live-control task on a background thread.
pub fn run(task: String, lang_rule: String, model: Box<dyn ChatModel>, stop: Arc<AtomicBool>, events: Sender<LiveEvent>, replies: Receiver<LiveReply>) {
    std::thread::spawn(move || {
        #[cfg(not(feature = "live"))]
        {
            let _ = (task, lang_rule, model, stop, replies);
            let _ = events.send(LiveEvent::Error("Bu sürüm Canlı Kontrol olmadan derlendi (live özelliği kapalı).".into()));
        }
        #[cfg(feature = "live")]
        {
            let mut session = Session::new(task, &lang_rule);
            let mut hands = match io::Hands::new() {
                Ok(h) => h,
                Err(e) => {
                    let _ = events.send(LiveEvent::Error(e));
                    return;
                }
            };
            loop {
                if stop.load(Ordering::SeqCst) {
                    let _ = events.send(LiveEvent::Finished("Durduruldu.".into()));
                    return;
                }
                if hands.owner_took_over() {
                    let _ = events.send(LiveEvent::Paused("Fareyi sen aldın; görev duraklatıldı.".into()));
                    return;
                }
                let screen = match io::capture() {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = events.send(LiveEvent::Error(e));
                        return;
                    }
                };
                let step = match session.next(model.as_ref(), &screen.jpeg_b64) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = events.send(LiveEvent::Error(e));
                        return;
                    }
                };
                match gate(&step) {
                    Gate::Refuse(why) => {
                        let _ = events.send(LiveEvent::Refused(why));
                        return;
                    }
                    Gate::Confirm(_) => {
                        let _ = events.send(LiveEvent::NeedsApproval(step.clone()));
                        match replies.recv() {
                            Ok(LiveReply::Approve) => {}
                            _ => {
                                let _ = events.send(LiveEvent::Finished("Adım onaylanmadı; görev durduruldu.".into()));
                                return;
                            }
                        }
                    }
                    Gate::Run => {}
                }
                let _ = events.send(LiveEvent::Step(step.clone()));
                let px = |v: u32, total: u32| (v as f64 / 1000.0 * total as f64) as i32;
                let result = match &step.action {
                    LiveAction::Click { x, y, double } => hands.click(px(*x, screen.width), px(*y, screen.height), *double),
                    LiveAction::Type { text } => hands.type_text(text),
                    LiveAction::Key { combo } => hands.key(combo),
                    LiveAction::Scroll { dy } => hands.scroll(*dy),
                    LiveAction::Wait { ms } => {
                        std::thread::sleep(std::time::Duration::from_millis((*ms).min(5000)));
                        Ok(())
                    }
                    LiveAction::Point { .. } => Ok(()),
                    LiveAction::Ask { question } => {
                        let _ = events.send(LiveEvent::Paused(question.clone()));
                        return;
                    }
                    LiveAction::Done { summary } => {
                        let _ = events.send(LiveEvent::Finished(summary.clone()));
                        return;
                    }
                };
                if let Err(e) = result {
                    let _ = events.send(LiveEvent::Error(e));
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(350));
            }
        }
    });
}
