//! Fail-closed security policy. The language model is never the authority:
//! every action is decided here, from fixed tables and the policy file.

use regex::Regex;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Low,
    Medium,
    High,
    HardDeny,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub allowed: bool,
    pub needs_confirmation: bool,
    pub reason: &'static str,
    pub risk: Risk,
}

impl Decision {
    const fn allow(reason: &'static str, risk: Risk) -> Self {
        Self { allowed: true, needs_confirmation: false, reason, risk }
    }
    const fn deny(reason: &'static str, risk: Risk) -> Self {
        Self { allowed: false, needs_confirmation: false, reason, risk }
    }
    const fn confirm(reason: &'static str, risk: Risk) -> Self {
        Self { allowed: false, needs_confirmation: true, reason, risk }
    }
}

/// Every action KORA can attempt. Unknown strings never reach the executor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    // Low risk, reversible.
    ChangeMode,
    CreateReminder,
    ReadSystemStatus,
    DraftText,
    LockScreen,
    SetVolume,
    LaunchAllowlistedApp,
    CancelScheduledShutdown,
    WebSearch,
    // Quick control (owner's own commands, carried out at once).
    LaunchApp,
    CloseApp,
    ArrangeWindows,
    OpenFolder,
    OpenUrl,
    PressKeys,
    TypeText,
    OpenSettings,
    ChangeSetting,
    // Needs an explicit request and a final click.
    Shutdown,
    Restart,
    DeleteFile,
    SendMessage,
    UploadFile,
    InstallSoftware,
    EnableRemoteAccess,
    LiveControlStart,
    LiveControlRiskyStep,
    // Sensors.
    Camera,
    Screen,
    Clipboard,
    // Never.
    BiosUefi,
    FirmwareUpdate,
    FormatDisk,
    DisableSecurity,
    ExtractCredentials,
    ChangeOwnPermissions,
}

use Action::*;

impl Action {
    fn class(self) -> Class {
        match self {
            ChangeMode | CreateReminder | ReadSystemStatus | DraftText | LockScreen | SetVolume
            | LaunchAllowlistedApp | CancelScheduledShutdown | WebSearch | LaunchApp | CloseApp | ArrangeWindows
            | OpenFolder | OpenUrl | PressKeys | TypeText | OpenSettings | ChangeSetting => Class::Low,
            Shutdown | Restart | DeleteFile | SendMessage | UploadFile | InstallSoftware
            | EnableRemoteAccess | LiveControlStart | LiveControlRiskyStep => Class::Approval,
            Camera | Screen => Class::Sensor,
            Clipboard => Class::Disabled,
            BiosUefi | FirmwareUpdate | FormatDisk | DisableSecurity | ExtractCredentials
            | ChangeOwnPermissions => Class::HardDeny,
        }
    }

    /// Actions a paired remote device may request: read-only or protective.
    pub fn remote_allowed(self) -> bool {
        matches!(self, ReadSystemStatus | LockScreen | CancelScheduledShutdown | CreateReminder | DraftText)
    }
}

enum Class {
    Low,
    Approval,
    Sensor,
    Disabled,
    HardDeny,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Context {
    pub explicit_user_request: bool,
    pub final_confirmation: bool,
    pub temporary_sensor_permission: bool,
    pub remote_session: bool,
}

#[derive(Debug, Deserialize)]
struct PolicyFile {
    secrets: Secrets,
    emergency_stop: EmergencyStop,
}

#[derive(Debug, Deserialize)]
struct Secrets {
    blocked_environment_name_patterns: Vec<String>,
    blocked_file_name_patterns: Vec<String>,
    blocked_path_fragments: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct EmergencyStop {
    voice_phrases: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
    #[error("politika dosyası okunamadı: {0}")]
    Io(#[from] std::io::Error),
    #[error("politika dosyası geçersiz: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("politika kalıbı geçersiz: {0}")]
    Pattern(#[from] regex::Error),
}

pub struct Policy {
    blocked_env: Vec<Regex>,
    blocked_names: Vec<Regex>,
    blocked_fragments: Vec<String>,
    stop_phrases: Vec<String>,
    stopped: AtomicBool,
}

impl Policy {
    pub fn load(path: &Path) -> Result<Self, PolicyError> {
        Self::from_json(&std::fs::read_to_string(path)?)
    }

    pub fn from_json(json: &str) -> Result<Self, PolicyError> {
        let file: PolicyFile = serde_json::from_str(json)?;
        let full = |p: &String| Regex::new(&format!("^(?:{p})$"));
        Ok(Self {
            blocked_env: file.secrets.blocked_environment_name_patterns.iter().map(full).collect::<Result<_, _>>()?,
            blocked_names: file.secrets.blocked_file_name_patterns.iter().map(full).collect::<Result<_, _>>()?,
            blocked_fragments: file.secrets.blocked_path_fragments.iter().map(|f| f.to_lowercase()).collect(),
            stop_phrases: file.emergency_stop.voice_phrases.iter().map(|p| crate::fold::fold(p)).collect(),
            stopped: AtomicBool::new(false),
        })
    }

    pub fn is_stop_phrase(&self, text: &str) -> bool {
        let folded = crate::fold::prepare(text).folded;
        self.stop_phrases.iter().any(|p| *p == folded)
    }

    pub fn emergency_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn emergency_stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    /// Only a person at the computer, typing the exact phrase, can unlock.
    pub fn unlock(&self, typed_phrase: &str) -> bool {
        if typed_phrase.trim() == UNLOCK_PHRASE {
            self.stopped.store(false, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    pub fn is_secret_env(&self, name: &str) -> bool {
        self.blocked_env.iter().any(|r| r.is_match(name))
    }

    pub fn sanitized_env(&self, source: impl IntoIterator<Item = (String, String)>) -> HashMap<String, String> {
        source.into_iter().filter(|(k, _)| !self.is_secret_env(k)).collect()
    }

    pub fn is_protected_path(&self, candidate: &str) -> bool {
        let normalized = candidate.replace('/', "\\").to_lowercase();
        let name = normalized.rsplit('\\').next().unwrap_or("");
        if self.blocked_names.iter().any(|r| r.is_match(name)) {
            return true;
        }
        let wrapped = format!("\\{}\\", normalized.trim_matches('\\'));
        self.blocked_fragments.iter().any(|f| wrapped.contains(f.as_str()))
    }

    pub fn decide(&self, action: Action, target_path: Option<&str>, ctx: Context) -> Decision {
        if self.emergency_stopped() {
            return Decision::deny("Acil durdurma etkin.", Risk::HardDeny);
        }
        if ctx.remote_session && !action.remote_allowed() {
            return Decision::deny("Uzaktan yalnızca okuma ve koruyucu işlemler yapılabilir.", Risk::High);
        }
        if let Some(path) = target_path {
            if self.is_protected_path(path) {
                return Decision::deny("Hedef korunan bir gizli bilgi konumu.", Risk::HardDeny);
            }
        }
        match action.class() {
            Class::HardDeny => Decision::deny("Bu işlem kalıcı olarak yasak.", Risk::HardDeny),
            Class::Disabled => Decision::deny("Bu yetenek kapalı.", Risk::HardDeny),
            Class::Sensor if ctx.explicit_user_request && ctx.temporary_sensor_permission => {
                Decision::allow("Geçici sensör izni etkin.", Risk::Medium)
            }
            Class::Sensor => Decision::confirm("Geçici kullanıcı izni gerekiyor.", Risk::Medium),
            Class::Low => Decision::allow("Düşük riskli, geri alınabilir işlem.", Risk::Low),
            Class::Approval if ctx.explicit_user_request && ctx.final_confirmation => {
                Decision::allow("Açık istek ve son onay alındı.", Risk::High)
            }
            Class::Approval => Decision::confirm("Açık istek ve son onay gerekiyor.", Risk::High),
        }
    }
}

pub const UNLOCK_PHRASE: &str = "KORA kilidini bilerek açıyorum";

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        Policy::from_json(include_str!("../../../config/security-policy.json")).unwrap()
    }

    #[test]
    fn hard_denies_and_fail_closed() {
        let p = policy();
        assert!(!p.decide(FormatDisk, None, Context { explicit_user_request: true, final_confirmation: true, ..Default::default() }).allowed);
        let d = p.decide(Shutdown, None, Context::default());
        assert!(!d.allowed && d.needs_confirmation);
        assert!(p.decide(Shutdown, None, Context { explicit_user_request: true, final_confirmation: true, ..Default::default() }).allowed);
        assert!(!p.decide(Clipboard, None, Context::default()).allowed);
    }

    #[test]
    fn remote_is_protective_only() {
        let p = policy();
        let remote = Context { remote_session: true, ..Default::default() };
        assert!(p.decide(LockScreen, None, remote).allowed);
        assert!(!p.decide(SetVolume, None, remote).allowed);
    }

    #[test]
    fn protected_paths() {
        let p = policy();
        assert!(p.is_protected_path(r"C:\Users\Ada\.ssh\id_rsa"));
        assert!(p.is_protected_path("project/.env"));
        assert!(p.is_protected_path(r"D:\keys\server.pem"));
        assert!(!p.is_protected_path(r"C:\Users\Ada\Documents\rapor.docx"));
        assert!(p.decide(DeleteFile, Some(r"C:\x\.env.local"), Context { explicit_user_request: true, final_confirmation: true, ..Default::default() }).risk == Risk::HardDeny);
    }

    #[test]
    fn emergency_stop_locks_everything() {
        let p = policy();
        assert!(p.is_stop_phrase("KORA dur!"));
        p.emergency_stop();
        assert!(!p.decide(ReadSystemStatus, None, Context::default()).allowed);
        assert!(!p.unlock("aç"));
        assert!(p.unlock(UNLOCK_PHRASE));
        assert!(p.decide(ReadSystemStatus, None, Context::default()).allowed);
    }

    #[test]
    fn secret_env_filtered() {
        let p = policy();
        let env = p.sanitized_env(vec![("PATH".into(), "x".into()), ("OPENAI_API_KEY".into(), "s".into()), ("GH_TOKEN".into(), "t".into())]);
        assert_eq!(env.len(), 1);
    }
}
