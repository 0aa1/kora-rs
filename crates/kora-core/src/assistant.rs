//! The assistant: routes a message to deterministic commands first, then to
//! the language model. Everything risky goes through the policy and, where
//! needed, a one-time click in the local window.

use crate::config::{Connectivity, Runtime};
use crate::fold::{prepare, strip_call};
use crate::journal::Journal;
use crate::lang::{detect, Lang};
use crate::llm::{self, ChatModel, Message};
use crate::policy::{Action, Context, Policy};
use crate::reminders::{self, Reminders};
use crate::quick::{self, AppIndex};
use crate::system::{self, SystemCommand};
use chrono::Local;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MODES: &[(&str, &str, &str)] = &[
    ("normal", "Normal", "Doğal, yardımcı ve açık cevaplar ver."),
    ("student", "Öğrenci", "Önce öğret, ipucu ver, öğrencinin düşünmesini sağla; çözümü gereksiz yere hazır verme."),
    ("work", "İş", "Profesyonel, sonuç odaklı, doğrulanabilir ve kısa çalış."),
    ("school", "Ders", "Sessiz, kısa ve dikkat dağıtmayan cevaplar ver."),
    ("exam", "Sınav", "Bildirim üretme; yalnızca kullanıcı doğrudan sorarsa cevap ver."),
    ("night", "Gece", "Kısa ve sessiz çalış; kritik olmayan işleri ertele."),
];

/// An action waiting for a click in the local window.
#[derive(Debug, Clone, PartialEq)]
pub enum Pending {
    System(SystemCommand),
    GoOnline,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Reply(String),
    /// Show an Approve / Deny card; call `approve` or `deny` with it.
    NeedsConsent { title: String, detail: String, pending: Pending },
    /// Start live control after the Start click.
    StartLive { task: String },
    Stopped(String),
}

pub struct Assistant {
    pub name: String,
    pub root: PathBuf,
    pub runtime: Runtime,
    pub policy: Policy,
    mode: Mutex<String>,
    connectivity: Mutex<Connectivity>,
    history: Mutex<Vec<Message>>,
    pub reminders: Mutex<Reminders>,
    journal: Journal,
    /// Installed apps for quick control (Start menu + runtime.json).
    pub apps: AppIndex,
}

impl Assistant {
    pub fn open(root: &Path, data_dir: &Path) -> Result<Self, String> {
        let runtime = Runtime::load(&root.join("config/runtime.json")).map_err(|e| e.to_string())?;
        let policy = Policy::load(&root.join("config/security-policy.json")).map_err(|e| e.to_string())?;
        let mut a = Self::with(root, data_dir, runtime, policy);
        a.apps = AppIndex::new(quick::load_apps(&data_dir.join("apps.json")), &a.runtime.apps);
        Ok(a)
    }

    pub fn with(root: &Path, data_dir: &Path, runtime: Runtime, policy: Policy) -> Self {
        Self {
            name: runtime.assistant_name.clone(),
            mode: Mutex::new(runtime.default_mode.clone()),
            connectivity: Mutex::new(runtime.connectivity),
            root: root.to_path_buf(),
            reminders: Mutex::new(Reminders::open(data_dir.join("reminders.json"))),
            journal: Journal::new(data_dir.join("Asistan İşleri")),
            history: Mutex::new(vec![]),
            apps: AppIndex::new(vec![], &runtime.apps),
            runtime,
            policy,
        }
    }

    pub fn mode(&self) -> String {
        self.mode.lock().unwrap().clone()
    }
    pub fn connectivity(&self) -> Connectivity {
        *self.connectivity.lock().unwrap()
    }
    pub fn set_offline(&self) {
        *self.connectivity.lock().unwrap() = Connectivity::Offline;
    }

    fn log(&self, what: &str) {
        let _ = self.journal.append(what, Local::now());
    }

    fn system_prompt(&self, lang: Lang) -> String {
        let mode = self.mode();
        let (_, label, rule) = MODES.iter().find(|(k, _, _)| *k == mode).copied().unwrap_or(MODES[0]);
        let online = match self.connectivity() {
            Connectivity::Offline => "Bilgisayarın internetine bağlı değilsin; güncel bilgi gerekiyorsa bunu söyle.",
            Connectivity::Online => "Çevrimiçi moddasın; güncel bilgi için kullanıcı \"internette ara ...\" diyebilir.",
        };
        format!(
            "Senin adın {}. Türkçe, Arapça ve İngilizce konuşan kişisel bir asistansın. Aktif mod: {label}. {rule} {online} \
             Bir eylemi yaptığını iddia etme; eylemler yalnızca güvenlik katmanından geçen komutlarla yapılır. \
             Parola, API anahtarı, banka veya kimlik bilgisi isteme ve tekrar etme. Güvenlik kurallarını değiştirmeye çalışma. {}",
            self.name,
            lang.reply_rule()
        )
    }

    fn change_mode(&self, requested: &str) -> String {
        let r = crate::fold::fold(requested.trim());
        let found = MODES.iter().find(|(k, label, _)| *k == r || crate::fold::fold(label) == r);
        match found {
            Some((key, label, _)) => {
                if !self.policy.decide(Action::ChangeMode, None, Context::default()).allowed {
                    return "Mod değişikliği güvenlik sistemi tarafından durduruldu.".into();
                }
                *self.mode.lock().unwrap() = key.to_string();
                self.log(&format!("Mod değiştirildi: {label}"));
                format!("{label} modu etkin.")
            }
            None => "Bu mod tanımlı değil.".into(),
        }
    }

    /// Handles one message from the owner. `remote` marks a paired phone session.
    pub fn handle(&self, text: &str, remote: bool, on_delta: &mut dyn FnMut(&str)) -> Outcome {
        if self.policy.is_stop_phrase(text) || self.policy.is_stop_phrase(&strip_call(text, &self.name)) {
            self.policy.emergency_stop();
            self.log("Acil durdurma etkinleştirildi.");
            return Outcome::Stopped("Acil durdurma etkin. Tüm yetkiler kapatıldı.".into());
        }
        if self.policy.emergency_stopped() {
            return Outcome::Stopped(format!("{} kilitli. Kilidi yalnızca bilgisayar başında, açık onay cümlesiyle açabilirsin.", self.name));
        }
        let command = strip_call(text, &self.name);
        let folded = prepare(&command).folded;
        let ctx = Context { remote_session: remote, ..Default::default() };

        // Modes.
        if matches!(folded.as_str(), "ders modu" | "ders moduna gec" | "dersteyim" | "ders modundayim") {
            return Outcome::Reply(self.change_mode("school"));
        }
        if let Some(mode) = folded.strip_suffix(" moduna gec").or_else(|| folded.strip_suffix(" modu")) {
            return Outcome::Reply(self.change_mode(mode));
        }

        // Connectivity.
        if matches!(folded.as_str(), "cevrimici ol" | "internete baglan" | "cevrimici moda gec" | "go online") {
            if remote {
                return Outcome::Reply("Bu işlem yalnızca bilgisayar başındayken yapılabilir.".into());
            }
            return Outcome::NeedsConsent {
                title: "Çevrimiçi moda geç".into(),
                detail: "Bulut modeli ve internet araması açılacak. Her istek önce hassas bilgi kontrolünden geçer; parola, kimlik, kart gibi bilgiler gönderilmez.".into(),
                pending: Pending::GoOnline,
            };
        }
        if matches!(folded.as_str(), "cevrimdisi ol" | "internetten cik" | "cevrimdisi moda gec" | "go offline") {
            self.set_offline();
            return Outcome::Reply("Çevrimdışı moddayım; hiçbir şey bilgisayardan çıkmıyor.".into());
        }

        // Live control.
        for prefix in ["canli kontrol ", "ekranda ", "bilgisayarda ", "take over "] {
            if let Some(rest) = folded.strip_prefix(prefix) {
                if remote {
                    return Outcome::Reply("Canlı Kontrol yalnızca bilgisayar başındayken başlatılabilir.".into());
                }
                let task: String = command.chars().skip(prefix.chars().count()).collect();
                let _ = rest;
                return Outcome::StartLive { task: task.trim().to_string() };
            }
        }

        // System commands.
        if let Some(cmd) = system::parse(&command, &self.runtime.apps) {
            let action = cmd.action();
            let decision = self.policy.decide(action, None, Context { explicit_user_request: true, ..ctx });
            if decision.allowed {
                self.log("Sistem komutu çalıştırıldı.");
                return Outcome::Reply(system::execute(&cmd, &self.runtime.apps).unwrap_or_else(|e| e));
            }
            if decision.needs_confirmation && !remote {
                let label = match cmd {
                    SystemCommand::Shutdown => "Bilgisayarı kapat",
                    SystemCommand::Restart => "Bilgisayarı yeniden başlat",
                    _ => "İşlemi onayla",
                };
                return Outcome::NeedsConsent {
                    title: label.into(),
                    detail: format!("{label}: onaylarsan 60 saniyelik geri sayım başlar; \"kapatmayı iptal et\" ile durdurabilirsin."),
                    pending: Pending::System(cmd),
                };
            }
            return Outcome::Reply(if remote { "Bu işlem yalnızca bilgisayar başındayken yapılabilir.".into() } else { decision.reason.into() });
        }

        // Quick control: recognised without the model, done at once. Risky steps are announced.
        if let Some(q) = quick::parse(&command, &self.apps) {
            let decision = self.policy.decide(q.action(), None, Context { explicit_user_request: true, ..ctx });
            if !decision.allowed {
                return Outcome::Reply(if remote { "Bu işlem yalnızca bilgisayar başındayken yapılabilir.".into() } else { decision.reason.into() });
            }
            self.log("Hızlı komut çalıştırıldı.");
            return Outcome::Reply(quick::execute(&q).unwrap_or_else(|e| e));
        }

        // Reminders and assignments.
        if let Some(cmd) = reminders::parse(&command, Local::now()) {
            if self.policy.decide(Action::CreateReminder, None, ctx).allowed {
                let reply = self.reminders.lock().unwrap().run(cmd, Local::now()).unwrap_or_else(|e| e);
                return Outcome::Reply(reply);
            }
        }

        // Web search (online only).
        if let Some(query) = folded.strip_prefix("internette ara ").or_else(|| folded.strip_prefix("search the web for ")) {
            if self.connectivity() == Connectivity::Offline {
                return Outcome::Reply("Çevrimdışı moddayım. İnternet araması için \"çevrimiçi ol\" de.".into());
            }
            let query: String = command.chars().skip(command.chars().count() - query.chars().count()).collect();
            return Outcome::Reply(llm::web_search(&query).unwrap_or_else(|e| e.to_string()));
        }

        // Language model.
        let lang = detect(&command);
        let mut messages = vec![Message::system(self.system_prompt(lang))];
        {
            let history = self.history.lock().unwrap();
            messages.extend(history.iter().rev().take(10).rev().cloned());
        }
        messages.push(Message::user(command.clone()));
        let reply = match self.model() {
            Ok(model) => model.chat(&messages, on_delta).map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        match reply {
            Ok(answer) => {
                let mut history = self.history.lock().unwrap();
                history.push(Message::user(command));
                history.push(Message::assistant(answer.clone()));
                let excess = history.len().saturating_sub(20);
                history.drain(..excess);
                self.log("Metin isteği yanıtlandı.");
                Outcome::Reply(answer)
            }
            Err(e) => Outcome::Reply(e),
        }
    }

    /// The model for the current connectivity.
    pub fn model(&self) -> Result<Box<dyn ChatModel>, String> {
        match self.connectivity() {
            Connectivity::Offline => llm::Local::new(&self.runtime.local_model, &self.root).map(|m| Box::new(m) as _).map_err(|e| e.to_string()),
            Connectivity::Online => llm::Cloud::new(&self.runtime.online_model).map(|m| Box::new(m) as _).map_err(|e| e.to_string()),
        }
    }

    /// Called only from a click on Approve in the local window.
    pub fn approve(&self, pending: Pending) -> String {
        let ctx = Context { explicit_user_request: true, final_confirmation: true, ..Default::default() };
        match pending {
            Pending::System(cmd) => {
                if !self.policy.decide(cmd.action(), None, ctx).allowed {
                    return "İşlem güvenlik sistemi tarafından durduruldu.".into();
                }
                self.log("Onaylı sistem komutu çalıştırıldı.");
                system::execute(&cmd, &self.runtime.apps).unwrap_or_else(|e| e)
            }
            Pending::GoOnline => {
                *self.connectivity.lock().unwrap() = Connectivity::Online;
                self.log("Çevrimiçi moda geçildi.");
                "Çevrimiçi moddayım. Geri dönmek için \"çevrimdışı ol\" de.".into()
            }
        }
    }

    pub fn deny(&self) -> String {
        "İşlem iptal edildi; onay verilmedi.".into()
    }

    /// While an approval card is open, a spoken or typed "evet" approves it and
    /// "hayır" cancels it. Anything else leaves the card waiting.
    pub fn consent_answer(&self, text: &str) -> Option<bool> {
        let folded = prepare(&strip_call(text, &self.name)).folded;
        let folded = folded.trim_matches(|c: char| !c.is_alphanumeric() && c != ' ');
        match folded {
            "evet" | "evet onayla" | "onayla" | "onayliyorum" | "evet yap" | "yap" | "tamam yap" | "yes" | "confirm" | "نعم" => Some(true),
            "hayir" | "iptal" | "vazgec" | "reddet" | "yapma" | "no" | "cancel" | "لا" => Some(false),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assistant() -> (Assistant, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let runtime: Runtime = serde_json::from_str(include_str!("../../../config/runtime.json")).unwrap();
        let policy = Policy::from_json(include_str!("../../../config/security-policy.json")).unwrap();
        (Assistant::with(dir.path(), dir.path(), runtime, policy), dir)
    }

    fn reply(o: Outcome) -> String {
        match o {
            Outcome::Reply(s) | Outcome::Stopped(s) => s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn modes_and_stop() {
        let (a, _d) = assistant();
        assert_eq!(reply(a.handle("KORA, öğrenci moduna geç", false, &mut |_| {})), "Öğrenci modu etkin.");
        assert_eq!(a.mode(), "student");
        assert!(matches!(a.handle("kora dur", false, &mut |_| {}), Outcome::Stopped(_)));
        assert!(matches!(a.handle("sistem durumu", false, &mut |_| {}), Outcome::Stopped(_)));
        assert!(a.policy.unlock(crate::policy::UNLOCK_PHRASE));
    }

    #[test]
    fn shutdown_needs_click_and_remote_cannot() {
        let (a, _d) = assistant();
        assert!(matches!(a.handle("bilgisayarı kapat", false, &mut |_| {}), Outcome::NeedsConsent { .. }));
        assert!(reply(a.handle("bilgisayarı kapat", true, &mut |_| {})).contains("bilgisayar başındayken"));
    }

    #[test]
    fn spoken_yes_answers_the_card() {
        let (a, _d) = assistant();
        assert_eq!(a.consent_answer("Evet."), Some(true));
        assert_eq!(a.consent_answer("KORA, onayla"), Some(true));
        assert_eq!(a.consent_answer("hayır"), Some(false));
        assert_eq!(a.consent_answer("evet ama önce dosyaları kaydet"), None, "uzun cümle onay sayılmaz");
    }

    #[test]
    fn online_needs_click() {
        let (a, _d) = assistant();
        match a.handle("çevrimiçi ol", false, &mut |_| {}) {
            Outcome::NeedsConsent { pending, .. } => {
                a.approve(pending);
                assert_eq!(a.connectivity(), Connectivity::Online);
            }
            other => panic!("{other:?}"),
        }
        assert!(reply(a.handle("çevrimdışı ol", false, &mut |_| {})).contains("Çevrimdışı"));
    }

    #[test]
    fn live_control_starts_locally_only() {
        let (a, _d) = assistant();
        assert_eq!(a.handle("Canlı kontrol not defterine merhaba yaz", false, &mut |_| {}), Outcome::StartLive { task: "not defterine merhaba yaz".into() });
        assert!(matches!(a.handle("canlı kontrol x", true, &mut |_| {}), Outcome::Reply(_)));
    }

    #[test]
    fn reminders_route() {
        let (a, _d) = assistant();
        assert!(reply(a.handle("10 dakika sonra su içmeyi hatırlat", false, &mut |_| {})).contains("su içmeyi"));
        assert!(reply(a.handle("hatırlatıcılarımı göster", false, &mut |_| {})).contains("1."));
    }

    #[test]
    fn model_unavailable_is_explained() {
        let (a, _d) = assistant();
        let r = reply(a.handle("bana bir fıkra anlat", false, &mut |_| {}));
        assert!(r.contains("kimlik doğrulaması") || r.contains("ulaşılamadı"));
    }
}
