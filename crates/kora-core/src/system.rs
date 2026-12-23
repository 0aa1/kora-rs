//! Read-only system status and a fixed, allowlisted set of Windows controls.
//! No user text is ever placed into a command line.

use crate::fold::prepare;
use crate::policy::Action;
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemCommand {
    Status,
    Lock,
    VolumeUp,
    VolumeDown,
    VolumeMute,
    Shutdown,
    Restart,
    CancelShutdown,
    OpenApp(String),
}

impl SystemCommand {
    pub fn action(&self) -> Action {
        match self {
            Self::Status => Action::ReadSystemStatus,
            Self::Lock => Action::LockScreen,
            Self::VolumeUp | Self::VolumeDown | Self::VolumeMute => Action::SetVolume,
            Self::Shutdown => Action::Shutdown,
            Self::Restart => Action::Restart,
            Self::CancelShutdown => Action::CancelScheduledShutdown,
            Self::OpenApp(_) => Action::LaunchAllowlistedApp,
        }
    }
}

struct Patterns {
    status: Regex,
    lock: Regex,
    up: Regex,
    down: Regex,
    mute: Regex,
    shutdown: Regex,
    restart: Regex,
    cancel: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let r = |s: &str| Regex::new(s).unwrap();
        Patterns {
            status: r(r"^(?:sistem\s+durumu(?:nu)?(?:\s+(?:goster|soyle|ver))?|bilgisayar(?:in)?\s+durumu(?:\s+nasil)?|disk\s+durumu|bos\s+alan(?:\s+ne\s+kadar)?|ram(?:\s+(?:durumu|kullanimi))?|bellek(?:\s+(?:durumu|kullanimi))?|pil(?:\s+(?:durumu|yuzdesi|kac))?|islemci(?:\s+(?:durumu|kullanimi))?|cpu(?:\s+kullanimi)?|system\s+status|حالة\s+النظام)$"),
            lock: r(r"^(?:(?:bilgisayari|ekrani|pc'?yi)\s+kilitle|lock\s+(?:the\s+)?(?:computer|screen)|اقفل\s+الشاشة)$"),
            up: r(r"^(?:(?:(?:bilgisayarin|hoparlorun)\s+sesini|ses\s+seviyesini)\s+(?:ac|yukselt|artir|arttir)|volume\s+up)$"),
            down: r(r"^(?:(?:(?:bilgisayarin|hoparlorun)\s+sesini|ses\s+seviyesini)\s+(?:azalt|dusur|kis)|sesi\s+kis|volume\s+down)$"),
            mute: r(r"^(?:bilgisayari\s+sessize\s+al|hoparloru\s+(?:kapat|sustur)|bilgisayarin\s+sesini\s+(?:kapat|sustur)|mute)$"),
            shutdown: r(r"^(?:(?:bilgisayari|pc'?yi)\s+(?:kapat|kapa)|shut\s*down\s+(?:the\s+)?computer)$"),
            restart: r(r"^(?:(?:bilgisayari|pc'?yi)\s+(?:yeniden\s+baslat|resetle)|restart\s+(?:the\s+)?computer)$"),
            cancel: r(r"^(?:(?:kapatmayi|kapanmayi|yeniden\s+baslatmayi)\s+iptal\s+et|cancel\s+shutdown)$"),
        }
    })
}

/// Parses an explicit owner command.
pub fn parse(text: &str, apps: &BTreeMap<String, (String, String)>) -> Option<SystemCommand> {
    let folded = prepare(text).folded;
    if folded.is_empty() {
        return None;
    }
    let p = patterns();
    let checks: [(&Regex, SystemCommand); 8] = [
        (&p.status, SystemCommand::Status),
        (&p.lock, SystemCommand::Lock),
        (&p.up, SystemCommand::VolumeUp),
        (&p.down, SystemCommand::VolumeDown),
        (&p.mute, SystemCommand::VolumeMute),
        (&p.shutdown, SystemCommand::Shutdown),
        (&p.restart, SystemCommand::Restart),
        (&p.cancel, SystemCommand::CancelShutdown),
    ];
    for (re, cmd) in checks {
        if re.is_match(&folded) {
            return Some(cmd);
        }
    }
    for key in apps.keys() {
        let pat = format!(r"^(?:{}(?:'?(?:yi|yu|ni|nu|i|u))?\s+(?:ac|calistir|baslat)|open\s+{})$", key.replace(' ', r"\s+"), key.replace(' ', r"\s+"));
        if Regex::new(&pat).map(|r| r.is_match(&folded)).unwrap_or(false) {
            return Some(SystemCommand::OpenApp(key.clone()));
        }
    }
    None
}

/// Snapshot of the machine, read locally.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Status {
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub cpu_percent: f32,
    pub cores: usize,
    pub uptime_hours: f64,
    pub disks: Vec<(String, f64, f64)>,
}

pub fn status() -> Status {
    use sysinfo::{Disks, System};
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let mut sys = System::new();
    sys.refresh_memory();
    sys.refresh_cpu_usage();
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    sys.refresh_cpu_usage();
    let disks = Disks::new_with_refreshed_list()
        .iter()
        .map(|d| (d.mount_point().display().to_string(), d.available_space() as f64 / GB, d.total_space() as f64 / GB))
        .filter(|(_, _, total)| *total > 1.0)
        .collect();
    Status {
        ram_used_gb: sys.used_memory() as f64 / GB,
        ram_total_gb: sys.total_memory() as f64 / GB,
        cpu_percent: sys.global_cpu_usage(),
        cores: sys.cpus().len(),
        uptime_hours: System::uptime() as f64 / 3600.0,
        disks,
    }
}

pub fn status_text(s: &Status) -> String {
    let mut lines = vec!["Sistem durumu:".to_string()];
    lines.push(format!(
        "RAM: {:.1} / {:.1} GB kullanımda (%{:.0})",
        s.ram_used_gb,
        s.ram_total_gb,
        100.0 * s.ram_used_gb / s.ram_total_gb.max(0.001)
    ));
    lines.push(format!("İşlemci: %{:.0} ({} çekirdek)", s.cpu_percent, s.cores));
    for (mount, free, total) in &s.disks {
        let warn = if free / total < 0.1 { " — yer azalıyor!" } else { "" };
        lines.push(format!("{mount} sürücüsü: {free:.1} GB boş / {total:.1} GB{warn}"));
    }
    lines.push(format!("Açık kalma süresi: {:.1} saat", s.uptime_hours));
    lines.join("\n")
}

/// Executes an already-authorized control. Windows only; elsewhere it explains.
pub fn execute(cmd: &SystemCommand, apps: &BTreeMap<String, (String, String)>) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::process::Command;
        const PS: [&str; 5] = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command"];
        let volume = |key: u8, times: u8| {
            format!("$w = New-Object -ComObject WScript.Shell; 1..{times} | ForEach-Object {{ $w.SendKeys([char]{key}) }}")
        };
        let run = |file: &str, args: &[&str]| -> Result<(), String> {
            Command::new(file).args(args).status().map(|_| ()).map_err(|_| "İşlem tamamlanamadı.".to_string())
        };
        match cmd {
            SystemCommand::Lock => run("rundll32.exe", &["user32.dll,LockWorkStation"]).map(|_| "Bilgisayar kilitlendi.".into()),
            SystemCommand::VolumeUp => run("powershell.exe", &[PS[0], PS[1], PS[2], PS[3], PS[4], &volume(175, 5)]).map(|_| "Sesi yükselttim.".into()),
            SystemCommand::VolumeDown => run("powershell.exe", &[PS[0], PS[1], PS[2], PS[3], PS[4], &volume(174, 5)]).map(|_| "Sesi kıstım.".into()),
            SystemCommand::VolumeMute => run("powershell.exe", &[PS[0], PS[1], PS[2], PS[3], PS[4], &volume(173, 1)]).map(|_| "Sesi kapattım veya açtım.".into()),
            SystemCommand::Shutdown => run("shutdown.exe", &["/s", "/t", "60"]).map(|_| "Bilgisayar 60 saniye içinde kapanacak. Vazgeçersen \"kapatmayı iptal et\" de.".into()),
            SystemCommand::Restart => run("shutdown.exe", &["/r", "/t", "60"]).map(|_| "Bilgisayar 60 saniye içinde yeniden başlayacak.".into()),
            SystemCommand::CancelShutdown => run("shutdown.exe", &["/a"]).map(|_| "Planlanan kapatma iptal edildi.".into()),
            SystemCommand::OpenApp(key) => {
                let (file, label) = apps.get(key).ok_or("Bu uygulama izin listesinde değil.")?;
                Command::new(file).spawn().map_err(|_| "Uygulama açılamadı.".to_string())?;
                Ok(format!("{label} açılıyor."))
            }
            SystemCommand::Status => Ok(status_text(&status())),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = apps;
        match cmd {
            SystemCommand::Status => Ok(status_text(&status())),
            _ => Err("Bu işlem yalnızca Windows bilgisayarda çalışır.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> BTreeMap<String, (String, String)> {
        let mut m = BTreeMap::new();
        m.insert("not defteri".into(), ("notepad.exe".into(), "Not Defteri".into()));
        m
    }

    #[test]
    fn parses_commands() {
        let a = apps();
        assert_eq!(parse("Bilgisayarı kilitle.", &a), Some(SystemCommand::Lock));
        assert_eq!(parse("sistem durumunu göster", &a), Some(SystemCommand::Status));
        assert_eq!(parse("Not defterini aç", &a), Some(SystemCommand::OpenApp("not defteri".into())));
        assert_eq!(parse("kapatmayı iptal et", &a), Some(SystemCommand::CancelShutdown));
        assert_eq!(parse("lock the screen", &a), Some(SystemCommand::Lock));
        assert_eq!(parse("cmd aç", &a), None);
        assert_eq!(parse("bilgisayarı kapat ve dosyaları sil", &a), None);
    }

    #[test]
    fn status_reads() {
        let s = status();
        assert!(s.ram_total_gb > 0.0);
        assert!(status_text(&s).contains("RAM"));
    }
}
