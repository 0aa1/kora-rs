//! KORA desktop app.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod engine;
mod live;
mod ui;
mod voice;

use eframe::egui::{self, Align, Color32, CornerRadius, Frame, Key, Layout, Margin, RichText, Stroke, Vec2};
use kora_core::config::{Connectivity, LocalModel};
use kora_core::models::{self, ModelInfo};
use kora_core::lang::detect;
use kora_core::live::Step;
use kora_core::policy::UNLOCK_PHRASE;
use kora_core::{Assistant, Outcome, Pending};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use ui::orb::{Orb, OrbState};

const BG: Color32 = Color32::from_rgb(6, 10, 18);
const PANEL: Color32 = Color32::from_rgb(12, 20, 34);
const ACCENT: Color32 = Color32::from_rgb(64, 196, 255);
const DIM: Color32 = Color32::from_rgb(120, 150, 180);

enum Event {
    Delta(String),
    Done(Outcome),
}

struct Line {
    me: bool,
    text: String,
}

struct LiveRun {
    events: Receiver<live::LiveEvent>,
    replies: Sender<live::LiveReply>,
    stop: Arc<AtomicBool>,
    current: String,
    waiting: Option<Step>,
}

struct App {
    assistant: Arc<Assistant>,
    engine: engine::Engine,
    speaker: voice::Speaker,
    heard: Receiver<voice::Heard>,
    events_tx: Sender<Event>,
    events_rx: Receiver<Event>,
    lines: Vec<Line>,
    input: String,
    busy: bool,
    orb: Orb,
    state: OrbState,
    consent: Option<(String, String, Pending)>,
    live_offer: Option<String>,
    live: Option<LiveRun>,
    unlock_text: String,
    notice: Option<String>,
    speak_answers: bool,
    last_tick: f64,
    /// Commands from KORA_SCRIPT (one per line), sent one by one: a smoke test of the real pipeline.
    script: Vec<String>,
    /// Model the engine runs now (can differ from the one KORA started with).
    model_cfg: LocalModel,
    models: Vec<ModelInfo>,
    show_model: bool,
}

fn root_dir() -> PathBuf {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default();
    for candidate in [exe_dir.clone(), exe_dir.join(".."), exe_dir.join("../.."), exe_dir.join("../../.."), PathBuf::from(".")] {
        if candidate.join("config/runtime.json").exists() {
            return candidate;
        }
    }
    PathBuf::from(".")
}

fn data_dir(root: &std::path::Path) -> PathBuf {
    root.join("state")
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut style = (*cc.egui_ctx.global_style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = PANEL;
        style.visuals.extreme_bg_color = Color32::from_rgb(8, 14, 24);
        style.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.5);
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        cc.egui_ctx.set_global_style(style);
        install_fonts(&cc.egui_ctx);

        let root = root_dir();
        let assistant = Arc::new(Assistant::open(&root, &data_dir(&root)).expect("config/runtime.json ve config/security-policy.json gerekli"));
        let mut engine = engine::Engine::new(&root, &assistant.runtime.local_model);
        let assets = assistant.runtime.assets(&root);
        let notice = engine.start(&assets, &assistant.runtime.local_model, &assistant.policy).err();
        let model_cfg = assistant.runtime.local_model.clone();
        let models = models::list(&assets, model_cfg.vision_model_file.as_deref());
        let (htx, hrx) = channel();
        voice::listen(assets.join("speech/models/vosk-model-small-tr-0.3"), assistant.runtime.speech.wake_word.clone(), assistant.runtime.speech.wake_word_aliases.clone(), htx);
        let (etx, erx) = channel();
        let name = assistant.name.clone();
        Self {
            assistant,
            engine,
            speaker: voice::Speaker::new(),
            heard: hrx,
            events_tx: etx,
            events_rx: erx,
            lines: vec![Line { me: false, text: format!("Merhaba, ben {name}. Yazarak ya da \"{name}\" diyerek başlayabilirsin.") }],
            input: String::new(),
            busy: false,
            orb: Orb::new(),
            state: OrbState::Idle,
            consent: None,
            live_offer: None,
            live: None,
            unlock_text: String::new(),
            notice,
            speak_answers: true,
            last_tick: 0.0,
            script: std::env::var("KORA_SCRIPT").map(|s| s.lines().rev().map(String::from).collect()).unwrap_or_default(),
            model_cfg,
            models,
            show_model: false,
        }
    }

    /// Shows the model in use with its settings, and lets KORA switch to another local model.
    fn model_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut chosen: Option<String> = None;
        let cur = self.model_cfg.clone();
        let size = self.models.iter().find(|m| m.file == cur.model_file).map(|m| m.size_bytes).unwrap_or(0);
        let info = models::describe(&cur.model_file, size);
        let unknown = "bilinmiyor".to_string();
        egui::Window::new("Model ve ayarlar").open(&mut open).collapsible(false).resizable(false).default_width(420.0).show(ctx, |ui| {
            egui::Grid::new("model_grid").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                let mut row = |k: &str, v: String| {
                    ui.label(RichText::new(k).color(DIM));
                    ui.label(v);
                    ui.end_row();
                };
                row("Model", info.family.clone());
                row("Dosya", cur.model_file.clone());
                row("Parametre", info.parameters.clone().unwrap_or(unknown.clone()));
                row("Sıkıştırma", info.quantisation.clone().unwrap_or(unknown.clone()));
                row("Boyut", if size > 0 { models::human_size(size) } else { unknown.clone() });
                row("Bağlam (token)", cur.context_length.to_string());
                row("En uzun cevap (token)", cur.max_output_tokens.to_string());
                row("Ekran kartına katman", cur.gpu_layers.to_string());
                row("Sıcaklık", kora_core::llm::TEMPERATURE.to_string());
                row("Görüntü modeli", cur.vision_model_file.clone().unwrap_or(unknown.clone()));
                row("Motor", if self.engine.running() { "çalışıyor".into() } else { "durdu".into() });
            });
            ui.separator();
            ui.label(RichText::new("Bilgisayardaki modeller").strong());
            if self.models.is_empty() {
                ui.label(RichText::new("models klasöründe model yok.").color(DIM));
            }
            for m in &self.models {
                ui.horizontal(|ui| {
                    let label = format!("{} · {} · {}", m.family, m.parameters.clone().unwrap_or(unknown.clone()), models::human_size(m.size_bytes));
                    if m.file == cur.model_file {
                        ui.label(RichText::new(format!("● {label}")).color(ACCENT));
                    } else {
                        ui.label(label);
                        if ui.button("Bunu kullan").clicked() {
                            chosen = Some(m.file.clone());
                        }
                    }
                });
            }
        });
        if !open {
            self.show_model = false;
        }
        if let Some(file) = chosen {
            self.engine.stop();
            self.model_cfg.model_file = file.clone();
            let assets = self.assistant.runtime.assets(&self.assistant.root);
            self.notice = match self.engine.start(&assets, &self.model_cfg, &self.assistant.policy) {
                Err(e) => Some(e),
                Ok(()) => match models::save_choice(&self.assistant.root, &file) {
                    Ok(_) => Some("Model değişti. Büyük model ilk açılışta biraz bekletebilir.".into()),
                    Err(e) => Some(format!("Model değişti ama ayara yazılamadı: {e}")),
                },
            };
        }
    }

    fn send(&mut self, text: String) {
        let text = text.trim().to_string();
        if text.is_empty() || self.busy {
            return;
        }
        // Onay kartı açıkken tek bir "evet" ya da "hayır" kartı cevaplar
        if let Some((_, _, pending)) = self.consent.clone() {
            if let Some(yes) = self.assistant.consent_answer(&text) {
                self.lines.push(Line { me: true, text: text.clone() });
                let reply = if yes { self.assistant.approve(pending) } else { self.assistant.deny() };
                self.consent = None;
                self.say(&reply);
                return;
            }
        }
        self.lines.push(Line { me: true, text: text.clone() });
        self.lines.push(Line { me: false, text: String::new() });
        self.busy = true;
        self.state = OrbState::Thinking;
        let assistant = self.assistant.clone();
        let tx = self.events_tx.clone();
        std::thread::spawn(move || {
            let delta_tx = tx.clone();
            let outcome = assistant.handle(&text, false, &mut |d| {
                let _ = delta_tx.send(Event::Delta(d.to_string()));
            });
            let _ = tx.send(Event::Done(outcome));
        });
    }

    fn say(&mut self, text: &str) {
        if let Some(last) = self.lines.last_mut() {
            if !last.me && last.text.is_empty() {
                last.text = text.to_string();
            } else {
                self.lines.push(Line { me: false, text: text.to_string() });
            }
        }
        if self.speak_answers && self.speaker.available() {
            self.state = OrbState::Speaking;
            let lang = detect(text).code();
            self.speaker.speak(text, lang);
        }
    }

    fn emergency_stop(&mut self) {
        self.assistant.policy.emergency_stop();
        self.engine.stop();
        self.speaker.stop();
        if let Some(run) = self.live.take() {
            run.stop.store(true, Ordering::SeqCst);
        }
        self.consent = None;
        self.state = OrbState::Stopped;
        self.lines.push(Line { me: false, text: "Acil durdurma etkin. Motor durdu, tüm yetkiler kapandı.".into() });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.events_rx.try_recv() {
            match ev {
                Event::Delta(d) => {
                    if let Some(last) = self.lines.last_mut() {
                        last.text.push_str(&d);
                    }
                }
                Event::Done(outcome) => {
                    self.busy = false;
                    self.state = OrbState::Idle;
                    match outcome {
                        Outcome::Reply(r) => {
                            if let Some(last) = self.lines.last_mut() {
                                last.text.clear();
                            }
                            self.say(&r);
                        }
                        Outcome::NeedsConsent { title, detail, pending } => {
                            if let Some(last) = self.lines.last_mut() {
                                last.text = format!("Onay bekliyor: {title}. \"Evet\" de ya da Onayla'ya tıkla.");
                            }
                            self.consent = Some((title, detail, pending));
                        }
                        Outcome::StartLive { task } => {
                            if let Some(last) = self.lines.last_mut() {
                                last.text = format!("Canlı Kontrol hazır: \"{task}\". Başlatmak için Başlat'a tıkla.");
                            }
                            self.live_offer = Some(task);
                        }
                        Outcome::Stopped(r) => {
                            self.engine.stop();
                            self.state = OrbState::Stopped;
                            if let Some(last) = self.lines.last_mut() {
                                last.text = r;
                            }
                        }
                    }
                }
            }
        }
        while let Ok(h) = self.heard.try_recv() {
            match h {
                voice::Heard::Wake => {
                    self.state = OrbState::Listening;
                    self.speaker.speak("Dinliyorum", "tr");
                }
                voice::Heard::Command(c) => self.send(c),
                voice::Heard::Level(l) => self.orb.level = self.orb.level * 0.7 + l * 0.3,
                voice::Heard::Error(e) => self.notice = Some(e),
            }
        }
        let mut finished = None;
        if let Some(run) = self.live.as_mut() {
            while let Ok(ev) = run.events.try_recv() {
                match ev {
                    live::LiveEvent::Step(s) => run.current = s.thought,
                    live::LiveEvent::NeedsApproval(s) => run.waiting = Some(s),
                    live::LiveEvent::Refused(r) | live::LiveEvent::Paused(r) | live::LiveEvent::Finished(r) | live::LiveEvent::Error(r) => finished = Some(r),
                }
            }
        }
        if let Some(r) = finished {
            self.live = None;
            self.state = OrbState::Idle;
            self.say(&format!("Canlı Kontrol: {r}"));
        }
        // Reminders, once a second.
        let now = ctx.input(|i| i.time);
        if now - self.last_tick > 1.0 {
            self.last_tick = now;
            if !self.busy && self.consent.is_none() && now > 1.5 {
                if let Some(next) = self.script.pop() {
                    self.send(next);
                }
            }
            let due = self.assistant.reminders.lock().unwrap().due(chrono::Local::now());
            for r in due {
                self.say(&format!("Hatırlatma: {}", r.title));
            }
        }
    }

    fn start_live(&mut self, task: String) {
        let model = match self.assistant.model() {
            Ok(m) => m,
            Err(e) => {
                self.say(&format!("Canlı Kontrol başlatılamadı: {e}"));
                return;
            }
        };
        let (etx, erx) = channel();
        let (rtx, rrx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        live::run(task.clone(), detect(&task).reply_rule().to_string(), model, stop.clone(), etx, rrx);
        self.state = OrbState::Live;
        self.live = Some(LiveRun { events: erx, replies: rtx, stop, current: "Ekrana bakıyorum…".into(), waiting: None });
    }
}

/// Adds a system font with Arabic glyphs as a fallback (Segoe UI on Windows, Noto/DejaVu elsewhere).
fn install_fonts(ctx: &egui::Context) {
    let candidates = [
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    let mut fonts = egui::FontDefinitions::default();
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert("system".into(), Arc::new(egui::FontData::from_owned(bytes)));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(family).or_default().push("system".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, add);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.poll(ctx);
        if ctx.input(|i| i.modifiers.ctrl && i.modifiers.alt && i.modifiers.shift && i.key_pressed(Key::F12)) {
            self.emergency_stop();
        }
        let stopped = self.assistant.policy.emergency_stopped();

        egui::Panel::top("top").frame(Frame::new().fill(BG).inner_margin(Margin::symmetric(16, 10))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&self.assistant.name).size(22.0).strong().color(ACCENT));
                ui.label(RichText::new("Keep Offline, Reason Anywhere").size(12.0).color(DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("ACİL DURDUR").strong().color(Color32::WHITE)).fill(Color32::from_rgb(170, 30, 30))).clicked() {
                        self.emergency_stop();
                    }
                    let (txt, col) = match self.assistant.connectivity() {
                        Connectivity::Offline => ("ÇEVRİMDIŞI", Color32::from_rgb(80, 220, 140)),
                        Connectivity::Online => ("ÇEVRİMİÇİ", Color32::from_rgb(255, 190, 70)),
                    };
                    ui.label(RichText::new(txt).color(col));
                    let mode = self.assistant.mode();
                    let label = kora_core::assistant::MODES.iter().find(|m| m.0 == mode).map(|m| m.1).unwrap_or("Normal");
                    ui.label(RichText::new(format!("Mod: {label}")).color(DIM));
                    ui.checkbox(&mut self.speak_answers, "Sesli yanıt");
                    let short = models::describe(&self.model_cfg.model_file, 0);
                    let tag = format!("Model: {}{}", short.family, short.parameters.map(|p| format!(" · {p}")).unwrap_or_default());
                    if ui.button(tag).on_hover_text("Kullanılan model ve ayarları").clicked() {
                        self.show_model = !self.show_model;
                        if self.show_model {
                            let assets = self.assistant.runtime.assets(&self.assistant.root);
                            self.models = models::list(&assets, self.model_cfg.vision_model_file.as_deref());
                        }
                    }
                });
            });
        });

        if self.show_model {
            self.model_window(ctx);
        }

        egui::Panel::bottom("input").frame(Frame::new().fill(BG).inner_margin(Margin::symmetric(16, 12))).show(ui, |ui| {
            if stopped {
                card(ui, |ui| {
                    ui.label(RichText::new("Kilitli. Açmak için şu cümleyi aynen yaz:").color(Color32::from_rgb(255, 120, 120)));
                    ui.label(RichText::new(UNLOCK_PHRASE).monospace());
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut self.unlock_text);
                        if ui.button("Kilidi aç").clicked() && self.assistant.policy.unlock(&self.unlock_text) {
                            self.unlock_text.clear();
                            self.state = OrbState::Idle;
                            let assets = self.assistant.runtime.assets(&self.assistant.root);
                            self.notice = self.engine.start(&assets, &self.model_cfg, &self.assistant.policy).err();
                            self.lines.push(Line { me: false, text: "Kilit açıldı.".into() });
                        }
                    });
                });
                return;
            }
            ui.horizontal(|ui| {
                let edit = ui.add_sized([ui.available_width() - 90.0, 36.0], egui::TextEdit::singleline(&mut self.input).hint_text("Bir şey yaz… (ör. \"10 dakika sonra su içmeyi hatırlat\")").font(egui::TextStyle::Body));
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if (ui.add_sized([80.0, 36.0], egui::Button::new("Gönder")).clicked() || enter) && !self.input.trim().is_empty() {
                    let text = std::mem::take(&mut self.input);
                    self.send(text);
                    edit.request_focus();
                }
            });
        });

        egui::Panel::left("orb").exact_size(380.0).resizable(false).frame(Frame::new().fill(BG)).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(20.0);
                let state = if stopped { OrbState::Stopped } else { self.state };
                self.orb.paint(ui, state, 340.0);
                let label = match state {
                    OrbState::Idle => "Hazır",
                    OrbState::Listening => "Dinliyorum",
                    OrbState::Thinking => "Düşünüyorum",
                    OrbState::Speaking => "Konuşuyorum",
                    OrbState::Live => "Canlı Kontrol",
                    OrbState::Stopped => "Durduruldu",
                };
                ui.label(RichText::new(label).size(18.0).color(state.color()));
                if let Some(n) = &self.notice {
                    ui.add_space(8.0);
                    ui.label(RichText::new(n).size(12.0).color(DIM));
                }
                ui.add_space(12.0);
                if let Some(task) = self.live_offer.clone() {
                    card(ui, |ui| {
                        ui.label(RichText::new("Canlı Kontrol").strong().color(OrbState::Live.color()));
                        ui.label(&task);
                        ui.label(RichText::new("Fareye dokunursan durur. Gönderme, silme, satın alma için onay ister.").size(11.0).color(DIM));
                        ui.horizontal(|ui| {
                            if ui.button("Başlat").clicked() {
                                self.live_offer = None;
                                self.start_live(task.clone());
                            }
                            if ui.button("Vazgeç").clicked() {
                                self.live_offer = None;
                            }
                        });
                    });
                }
                let mut stop_live = false;
                if let Some(run) = self.live.as_mut() {
                    card(ui, |ui| {
                        ui.label(RichText::new("Canlı Kontrol çalışıyor").strong().color(OrbState::Live.color()));
                        ui.label(&run.current);
                        if let Some(step) = run.waiting.clone() {
                            ui.label(RichText::new(format!("Onay gerekiyor: {}", step.thought)).color(Color32::from_rgb(255, 190, 70)));
                            ui.horizontal(|ui| {
                                if ui.button("Onayla").clicked() {
                                    let _ = run.replies.send(live::LiveReply::Approve);
                                    run.waiting = None;
                                }
                                if ui.button("Reddet").clicked() {
                                    let _ = run.replies.send(live::LiveReply::Deny);
                                    run.waiting = None;
                                }
                            });
                        }
                        if ui.button("Durdur").clicked() {
                            stop_live = true;
                        }
                    });
                }
                if stop_live {
                    if let Some(run) = self.live.take() {
                        run.stop.store(true, Ordering::SeqCst);
                    }
                    self.state = OrbState::Idle;
                }
            });
        });

        egui::CentralPanel::default().frame(Frame::new().fill(BG).inner_margin(Margin::symmetric(16, 8))).show(ui, |ui| {
            if let Some((title, detail, pending)) = self.consent.clone() {
                card(ui, |ui| {
                    ui.label(RichText::new(&title).strong().size(16.0).color(Color32::from_rgb(255, 190, 70)));
                    ui.label(&detail);
                    ui.horizontal(|ui| {
                        if ui.button("Onayla").clicked() {
                            let reply = self.assistant.approve(pending.clone());
                            self.consent = None;
                            self.say(&reply);
                        }
                        if ui.button("Reddet").clicked() {
                            let reply = self.assistant.deny();
                            self.consent = None;
                            self.say(&reply);
                        }
                    });
                });
            }
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                for line in &self.lines {
                    let (align, fill, color) = if line.me {
                        (Align::Max, ACCENT.gamma_multiply(0.18), Color32::WHITE)
                    } else {
                        (Align::Min, PANEL, Color32::from_rgb(210, 230, 245))
                    };
                    ui.with_layout(Layout::top_down(align), |ui| {
                        Frame::new().fill(fill).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                            ui.set_max_width(ui.available_width() * 0.85);
                            let text = if line.text.is_empty() { "…" } else { &line.text };
                            ui.label(RichText::new(text).color(color).size(15.0));
                        });
                    });
                }
            });
        });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("KORA").with_inner_size([1180.0, 720.0]).with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native("KORA", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
