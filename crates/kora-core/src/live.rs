//! Live control ("Canlı Kontrol"): the assistant watches the screen and uses
//! the mouse and keyboard to finish a task you describe.
//!
//! This module is the brain and the safety gate. The app crate captures the
//! screen and moves the mouse. Rules that cannot be switched off:
//! * A task starts only after a click on Start in the local window.
//! * Touching the mouse or keyboard pauses the task at once.
//! * Sending, deleting, buying, submitting or installing waits for a click.
//! * Password fields, banking and security settings are never touched.
//! * A task stops after a fixed number of steps.

use crate::llm::{ChatModel, Content, LlmError, Message, Part};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

pub const MAX_STEPS: usize = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum LiveAction {
    /// Coordinates are in 0..1000 of the screenshot, independent of resolution.
    Click { x: u32, y: u32, #[serde(default)] double: bool },
    Type { text: String },
    Key { combo: String },
    Scroll { dy: i32 },
    Wait { ms: u64 },
    /// Show where to click, without clicking (teaching mode).
    Point { x: u32, y: u32, label: String },
    Ask { question: String },
    Done { summary: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// What the model sees and intends, in one sentence (shown to the user).
    pub thought: String,
    #[serde(flatten)]
    pub action: LiveAction,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Gate {
    Run,
    /// Needs a click on the local Approve button first.
    Confirm(String),
    Refuse(String),
}

fn risky() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)\b(?:g[öo]nder|send|sil|delete|remove|kald[ıi]r|sat[ıi]n\s*al|buy|purchase|[öo]de|pay|checkout|submit|onayla|confirm|y[üu]kle|install|format|payla[şs]|post|publish|tweet)\b").unwrap()
    })
}

fn forbidden() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)\b(?:parola|[şs]ifre|password|passcode|pin|cvv|banka|bank(?:ing)?|kredi\s*kart|credit\s*card|iban|bios|uefi|g[üu]venlik\s+duvar|firewall|antivir|defender|bitlocker|regedit|kay[ıi]t\s+defteri)\b").unwrap()
    })
}

/// Decides whether a step may run.
pub fn gate(step: &Step) -> Gate {
    let said = match &step.action {
        LiveAction::Type { text } => format!("{} {}", step.thought, text),
        LiveAction::Key { combo } => format!("{} {}", step.thought, combo),
        _ => step.thought.clone(),
    };
    if forbidden().is_match(&said) {
        return Gate::Refuse("Parola, banka ve güvenlik ayarlarına Canlı Kontrol dokunmaz; bu adımı sen yap.".into());
    }
    if let LiveAction::Type { text } = &step.action {
        if crate::sensitive::contains_sensitive(text) {
            return Gate::Refuse("Yazılacak metinde hassas bilgi var; Canlı Kontrol bunu yazmaz.".into());
        }
    }
    let commits = matches!(step.action, LiveAction::Click { .. } | LiveAction::Key { .. });
    if commits && risky().is_match(&step.thought) {
        return Gate::Confirm(format!("Onay gerekiyor: {}", step.thought));
    }
    if let LiveAction::Key { combo } = &step.action {
        let c = combo.to_lowercase();
        if c.contains("delete") || c == "shift+delete" || c.contains("alt+f4") {
            return Gate::Confirm(format!("Onay gerekiyor: {} ({combo})", step.thought));
        }
    }
    Gate::Run
}

/// Extracts the first JSON object from a model answer.
pub fn parse_step(answer: &str) -> Result<Step, String> {
    let clean = crate::llm::strip_thinking(answer);
    let start = clean.find('{').ok_or("Modelden adım gelmedi.")?;
    let mut depth = 0;
    let mut end = None;
    let mut in_str = false;
    let mut escaped = false;
    for (i, ch) in clean[start..].char_indices() {
        if in_str {
            match (escaped, ch) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(start + i + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let json = &clean[start..end.ok_or("Adım yarım geldi.")?];
    let step: Step = serde_json::from_str(json).map_err(|e| format!("Adım okunamadı: {e}"))?;
    if let LiveAction::Click { x, y, .. } | LiveAction::Point { x, y, .. } = &step.action {
        if *x > 1000 || *y > 1000 {
            return Err("Koordinat ekran dışında.".into());
        }
    }
    Ok(step)
}

pub fn system_prompt(lang_rule: &str) -> String {
    format!(
        "You control a Windows computer for the user, step by step, by looking at screenshots. \
         Reply with ONE JSON object and nothing else: \
         {{\"thought\": \"<one short sentence: what you see and what you do>\", \"action\": \"click|type|key|scroll|wait|point|ask|done\", ...}}. \
         click: {{\"x\":0-1000,\"y\":0-1000,\"double\":false}} (coordinates relative to the screenshot, 1000 = full width/height). \
         type: {{\"text\":\"...\"}}. key: {{\"combo\":\"ctrl+s\"}}. scroll: {{\"dy\":-3}}. wait: {{\"ms\":800}}. \
         point: {{\"x\":..,\"y\":..,\"label\":\"...\"}} to show the user where something is without clicking. \
         ask: {{\"question\":\"...\"}} when you need the user. done: {{\"summary\":\"...\"}} when finished. \
         Never type passwords, card numbers or personal IDs; never open banking, BIOS, firewall or antivirus settings. \
         Say clearly in thought when a step sends, deletes, buys, submits or installs something. {lang_rule}"
    )
}

/// One live-control session: keeps the history and asks the model for the next step.
pub struct Session {
    pub task: String,
    pub history: Vec<String>,
    pub steps: usize,
    lang_rule: String,
}

impl Session {
    pub fn new(task: impl Into<String>, lang_rule: &str) -> Self {
        Self { task: task.into(), history: vec![], steps: 0, lang_rule: lang_rule.into() }
    }

    /// Asks for the next step given a fresh screenshot (JPEG, base64).
    pub fn next(&mut self, model: &dyn ChatModel, screenshot_b64: &str) -> Result<Step, String> {
        if self.steps >= MAX_STEPS {
            return Ok(Step { thought: "Adım sınırına ulaşıldı.".into(), action: LiveAction::Done { summary: format!("{MAX_STEPS} adım sınırı doldu; görev durduruldu.") } });
        }
        self.steps += 1;
        let recent = self.history.iter().rev().take(8).rev().cloned().collect::<Vec<_>>().join("\n");
        let messages = vec![
            Message::system(system_prompt(&self.lang_rule)),
            Message {
                role: "user".into(),
                content: Content::Parts(vec![
                    Part::Text(format!("Task: {}\nSteps so far:\n{}\nStep {} of at most {MAX_STEPS}. Current screen:", self.task, if recent.is_empty() { "(none)".into() } else { recent }, self.steps)),
                    Part::Image { mime: "image/jpeg".into(), base64: screenshot_b64.to_string() },
                ]),
            },
        ];
        let answer = model.chat(&messages, &mut |_| {}).map_err(|e: LlmError| e.to_string())?;
        let step = parse_step(&answer)?;
        self.history.push(format!("{}. {}", self.steps, step.thought));
        Ok(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steps() {
        let s = parse_step("<think>x</think> Sure: {\"thought\":\"Not Defteri'ni açıyorum\",\"action\":\"click\",\"x\":120,\"y\":980}").unwrap();
        assert_eq!(s.action, LiveAction::Click { x: 120, y: 980, double: false });
        let s = parse_step("{\"thought\":\"yazıyorum\",\"action\":\"type\",\"text\":\"merhaba {dünya}\"}").unwrap();
        assert_eq!(s.action, LiveAction::Type { text: "merhaba {dünya}".into() });
        assert!(parse_step("{\"thought\":\"x\",\"action\":\"click\",\"x\":5000,\"y\":1}").is_err());
    }

    #[test]
    fn gates_risky_and_forbidden() {
        let send = Step { thought: "Gönder düğmesine tıklıyorum".into(), action: LiveAction::Click { x: 1, y: 1, double: false } };
        assert!(matches!(gate(&send), Gate::Confirm(_)));
        let pw = Step { thought: "Parola alanına yazıyorum".into(), action: LiveAction::Type { text: "abc".into() } };
        assert!(matches!(gate(&pw), Gate::Refuse(_)));
        let secret = Step { thought: "metni yazıyorum".into(), action: LiveAction::Type { text: "api_key=abcd1234efgh".into() } };
        assert!(matches!(gate(&secret), Gate::Refuse(_)));
        let open = Step { thought: "Başlat menüsünü açıyorum".into(), action: LiveAction::Click { x: 1, y: 1, double: false } };
        assert_eq!(gate(&open), Gate::Run);
    }
}
