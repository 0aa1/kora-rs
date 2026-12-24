//! Quick control: everyday computer commands recognised without the language
//! model and executed directly through Windows, in well under a second.
//!
//! KORA's own design: a deterministic parser turns a spoken or typed command
//! into a [`Quick`] value, every value has a fixed risk level and, where it
//! matters, a spoken risk note. The owner's command is carried out; risky
//! steps are announced, and only irreversible ones wait for a single "evet".
//! Anything the parser does not recognise falls through to the model and to
//! live control, as before.

use crate::fold::prepare;
use crate::policy::Action;
use regex::Regex;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

/// One installed application, found in the Start menu.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct App {
    /// Name as shown in the Start menu, e.g. "Google Chrome".
    pub name: String,
    /// Either a shortcut path or a `shell:AppsFolder\…` id.
    pub target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Videos,
    Music,
    Home,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    PlayPause,
    Next,
    Previous,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Minimize,
    Maximize,
    ShowDesktop,
    SwitchNext,
    SnapLeft,
    SnapRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    On,
    Off,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Quick {
    OpenApp(App),
    CloseApp(App),
    SwitchTo(App),
    OpenFolder(Folder),
    OpenUrl { url: String, label: String },
    Media(Media),
    VolumePercent(u8),
    Keys { combo: Vec<u16>, label: &'static str },
    TypeText(String),
    Window(Window),
    Settings { uri: &'static str, label: &'static str },
    Wifi(Toggle),
    Bluetooth(Toggle),
    Brightness(u8),
    DarkMode(Toggle),
}

/// How dangerous a quick command is, and what to say about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Risk {
    pub level: Level,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Nothing to say.
    None,
    /// Done at once, with a spoken note.
    Warn,
}

impl Quick {
    pub fn action(&self) -> Action {
        match self {
            Quick::OpenApp(_) => Action::LaunchApp,
            Quick::CloseApp(_) => Action::CloseApp,
            Quick::SwitchTo(_) | Quick::Window(_) => Action::ArrangeWindows,
            Quick::OpenFolder(_) => Action::OpenFolder,
            Quick::OpenUrl { .. } => Action::OpenUrl,
            Quick::Media(_) | Quick::VolumePercent(_) => Action::SetVolume,
            Quick::Keys { .. } => Action::PressKeys,
            Quick::TypeText(_) => Action::TypeText,
            Quick::Settings { .. } => Action::OpenSettings,
            Quick::Wifi(_) | Quick::Bluetooth(_) | Quick::Brightness(_) | Quick::DarkMode(_) => Action::ChangeSetting,
        }
    }

    pub fn risk(&self) -> Risk {
        let warn = |s: &str| Risk { level: Level::Warn, note: Some(s.to_string()) };
        match self {
            Quick::OpenApp(app) if is_power_tool(&app.name) => {
                warn("Dikkat: bu araçla bilgisayardaki her şey değiştirilebilir. Yanlış bir komut sistemi bozabilir.")
            }
            Quick::CloseApp(_) => warn("Kaydedilmemiş bir iş varsa uygulama kaydetmek isteyip istemediğini sorar; sormazsa değişiklikler kaybolabilir."),
            Quick::Wifi(Toggle::Off) => warn("İnternet bağlantın kesilecek; uzaktan bağlıysan bağlantı kopar."),
            Quick::Bluetooth(Toggle::Off) => warn("Bluetooth kulaklık, fare ve klavye bağlantısı kopar."),
            Quick::TypeText(t) if t.chars().count() > 200 => warn("Uzun bir metin, odaktaki pencereye yazılacak."),
            Quick::Keys { label, .. } if *label == "Pencereyi kapat" => warn("Odaktaki pencere kapanacak."),
            _ => Risk { level: Level::None, note: None },
        }
    }
}

fn is_power_tool(name: &str) -> bool {
    let n = crate::fold::fold(name);
    ["command prompt", "komut istemi", "powershell", "terminal", "kayit defteri", "registry editor", "regedit", "cmd"]
        .iter()
        .any(|w| n.contains(w))
}

// ---------------------------------------------------------------- parsing

struct Patterns {
    open: Regex,
    close: Regex,
    switch: Regex,
    open_en: Regex,
    close_en: Regex,
    switch_en: Regex,
    google: Regex,
    youtube: Regex,
    site: Regex,
    volume: Regex,
    brightness: Regex,
    type_text: Regex,
    toggle: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let r = |s: &str| Regex::new(s).unwrap();
        Patterns {
            open: r(r"^(.+?)\s+(?:uygulamasini\s+|programini\s+)?(?:ac|acar misin|ac lutfen|calistir|baslat)$"),
            close: r(r"^(.+?)\s+(?:uygulamasini\s+|programini\s+)?(?:kapat|kapa|kapatir misin)$"),
            switch: r(r"^(.+?)\s+(?:penceresine\s+|uygulamasina\s+)?(?:gec|don)$"),
            open_en: r(r"^(?:open|launch|start)\s+(.+)$"),
            close_en: r(r"^(?:close|quit|exit)\s+(.+)$"),
            switch_en: r(r"^switch\s+to\s+(.+)$"),
            google: r(r"^(?:google'?(?:da|de)|web'?(?:de|te)|internetten)\s+(.+?)\s+(?:ara|arat|bul)$|^(.+?)\s+diye\s+(?:ara|arat)$|^(?:search\s+(?:for\s+)?|google\s+)(.+)$"),
            youtube: r(r"^youtube'?(?:da|ta)\s+(.+?)\s+(?:ac|ara|arat|bul|cal|oynat)$|^play\s+(.+?)\s+on\s+youtube$"),
            site: r(r"^((?:https?://)?(?:[a-z0-9-]+\.)+[a-z]{2,}(?:/\S*)?)(?:'?(?:yi|yu|ni|nu|i|u|a|e|ya|ye))?\s*(?:ac|sitesini ac|git|e git|a git)?$|^(?:open|go to)\s+((?:https?://)?(?:[a-z0-9-]+\.)+[a-z]{2,}\S*)$"),
            volume: r(r"^(?:sesi|ses seviyesini|sesi bilgisayarin)?\s*(?:yuzde|%)\s*(\d{1,3})\s*(?:yap|ayarla|olsun)?$|^(?:sesi|ses seviyesini)\s+(?:yuzde\s*|%\s*)?(\d{1,3})\s*(?:yap|ayarla|olsun)$|^(?:set\s+)?volume\s+(?:to\s+)?(\d{1,3})\s*%?$"),
            brightness: r(r"^(?:ekran\s+)?parlakli(?:k|gi|gini)\s+(?:yuzde\s*|%\s*)?(\d{1,3})\s*(?:yap|ayarla|olsun)?$|^(?:set\s+)?brightness\s+(?:to\s+)?(\d{1,3})\s*%?$"),
            type_text: r(r"^(?:yaz|sunu yaz|type)\s*[:,]?\s+(.+)$|^(.+?)\s+diye yaz$"),
            toggle: r(r"^(wi-?fi'?(?:yi|yi)?|wifi|kablosuz(?:\s+ag)?(?:i)?|interneti?|bluetooth'?(?:u)?|karanlik\s+mod(?:u|a)?|koyu\s+tema(?:ya|yi)?|acik\s+mod(?:a|u)?|acik\s+tema(?:ya|yi)?)\s+(ac|kapat|kapa|gec)$"),
        }
    })
}

fn strip_suffix(word: &str) -> String {
    static SUF: OnceLock<Regex> = OnceLock::new();
    let re = SUF.get_or_init(|| Regex::new(r"(?:'(?:[a-z]{1,3}))$|(?:yi|yu|ni|nu|ye|ya|ne|na)$").unwrap());
    let w = word.trim().trim_end_matches('\'');
    let s = re.replace(w, "").to_string();
    if s.len() >= 2 { s } else { w.to_string() }
}

/// Fixed keyboard shortcuts, by spoken name.
fn shortcut(folded: &str) -> Option<(Vec<u16>, &'static str)> {
    use keys::*;
    let table: &[(&[&str], &[u16], &str)] = &[
        (&["kopyala", "copy"], &[CTRL, b'C' as u16], "Kopyala"),
        (&["yapistir", "paste"], &[CTRL, b'V' as u16], "Yapıştır"),
        (&["kes", "cut"], &[CTRL, b'X' as u16], "Kes"),
        (&["geri al", "undo"], &[CTRL, b'Z' as u16], "Geri al"),
        (&["yinele", "ileri al", "redo"], &[CTRL, b'Y' as u16], "Yinele"),
        (&["kaydet", "save"], &[CTRL, b'S' as u16], "Kaydet"),
        (&["tumunu sec", "hepsini sec", "select all"], &[CTRL, b'A' as u16], "Tümünü seç"),
        (&["yeni sekme", "yeni sekme ac", "new tab"], &[CTRL, b'T' as u16], "Yeni sekme"),
        (&["sekmeyi kapat", "close tab"], &[CTRL, b'W' as u16], "Sekmeyi kapat"),
        (&["kapatilan sekmeyi ac", "son sekmeyi geri getir", "reopen tab"], &[CTRL, SHIFT, b'T' as u16], "Kapatılan sekmeyi aç"),
        (&["sayfayi yenile", "yenile", "refresh"], &[F5], "Yenile"),
        (&["yazdir", "print"], &[CTRL, b'P' as u16], "Yazdır"),
        (&["bul", "sayfada ara", "find"], &[CTRL, b'F' as u16], "Bul"),
        (&["ekran goruntusu al", "ekran goruntusu", "screenshot"], &[WIN, SHIFT, b'S' as u16], "Ekran görüntüsü"),
        (&["pencereyi kapat", "close window"], &[ALT, F4], "Pencereyi kapat"),
        (&["gorev yoneticisini ac", "gorev yoneticisi", "task manager"], &[CTRL, SHIFT, ESC], "Görev Yöneticisi"),
        (&["dosya gezginini ac", "dosya gezgini", "file explorer"], &[WIN, b'E' as u16], "Dosya Gezgini"),
        (&["ayarlari ac", "ayarlar", "open settings"], &[WIN, b'I' as u16], "Ayarlar"),
        (&["enter", "entera bas", "gonder tusuna bas"], &[RETURN], "Enter"),
        (&["emoji", "emoji paneli"], &[WIN, PERIOD], "Emoji paneli"),
        (&["pano gecmisi", "pano gecmisini ac"], &[WIN, b'V' as u16], "Pano geçmişi"),
    ];
    let f = folded.trim_end_matches(" yap").trim_end_matches(" tusuna bas");
    table.iter().find(|(names, _, _)| names.contains(&f)).map(|(_, combo, label)| (combo.to_vec(), *label))
}

fn window(folded: &str) -> Option<Window> {
    Some(match folded {
        "pencereyi kucult" | "kucult" | "minimize" => Window::Minimize,
        "pencereyi buyut" | "tam ekran yap" | "buyut" | "maximize" => Window::Maximize,
        "masaustunu goster" | "masaustune don" | "her seyi kucult" | "show desktop" => Window::ShowDesktop,
        "pencere degistir" | "diger pencereye gec" | "sonraki pencere" | "switch window" => Window::SwitchNext,
        "pencereyi sola yasla" | "sola yasla" | "snap left" => Window::SnapLeft,
        "pencereyi saga yasla" | "saga yasla" | "snap right" => Window::SnapRight,
        _ => return None,
    })
}

fn media(folded: &str) -> Option<Media> {
    Some(match folded {
        "muzigi durdur" | "muzigi baslat" | "muzigi devam ettir" | "videoyu durdur" | "videoyu baslat" | "duraklat" | "devam et" | "oynat"
        | "pause" | "play" | "resume" => Media::PlayPause,
        "sonraki sarki" | "sonraki" | "siradaki sarki" | "sarkiyi gec" | "next song" | "next track" => Media::Next,
        "onceki sarki" | "onceki" | "previous song" | "previous track" => Media::Previous,
        "muzigi kapat" | "stop music" => Media::Stop,
        _ => return None,
    })
}

fn folder(name: &str) -> Option<Folder> {
    let n = strip_suffix(name);
    Some(match n.as_str() {
        "masaustu" | "desktop" => Folder::Desktop,
        "belgeler" | "belgelerim" | "dokumanlar" | "documents" => Folder::Documents,
        "indirilenler" | "indirmeler" | "downloads" => Folder::Downloads,
        "resimler" | "fotograflar" | "pictures" | "photos" => Folder::Pictures,
        "videolar" | "videos" => Folder::Videos,
        "muzik" | "muzikler" | "music" => Folder::Music,
        "kullanici klasoru" | "ana klasor" | "home" => Folder::Home,
        _ => return None,
    })
}

fn settings_page(name: &str) -> Option<(&'static str, &'static str)> {
    let n = name.trim_end_matches(" ayarlarini").trim_end_matches(" ayarlari").trim_end_matches(" settings").trim();
    Some(match n {
        "wifi" | "wi-fi" | "kablosuz" | "ag" | "internet" | "network" => ("ms-settings:network-wifi", "Wi-Fi ayarları"),
        "bluetooth" => ("ms-settings:bluetooth", "Bluetooth ayarları"),
        "ekran" | "goruntu" | "display" => ("ms-settings:display", "Ekran ayarları"),
        "ses" | "sound" => ("ms-settings:sound", "Ses ayarları"),
        "guncelleme" | "windows update" | "update" => ("ms-settings:windowsupdate", "Windows Update"),
        "uygulamalar" | "apps" => ("ms-settings:appsfeatures", "Uygulamalar"),
        "guc" | "pil" | "battery" | "power" => ("ms-settings:powersleep", "Güç ve pil"),
        "kisisellestirme" | "arka plan" | "duvar kagidi" | "personalization" => ("ms-settings:personalization-background", "Kişiselleştirme"),
        "gizlilik" | "privacy" => ("ms-settings:privacy", "Gizlilik"),
        "depolama" | "storage" => ("ms-settings:storagesense", "Depolama"),
        "bildirim" | "bildirimler" | "notifications" => ("ms-settings:notifications", "Bildirimler"),
        "fare" | "mouse" => ("ms-settings:mousetouchpad", "Fare"),
        "klavye" | "dil" | "keyboard" | "language" => ("ms-settings:regionlanguage", "Dil ve bölge"),
        "tarih" | "saat" | "tarih ve saat" | "time" => ("ms-settings:dateandtime", "Tarih ve saat"),
        "yazici" | "printer" => ("ms-settings:printers", "Yazıcılar"),
        "hesap" | "hesaplar" | "accounts" => ("ms-settings:yourinfo", "Hesaplar"),
        "gece isigi" | "night light" => ("ms-settings:nightlight", "Gece ışığı"),
        "odak" | "rahatsiz etme" | "focus" => ("ms-settings:focus", "Odak"),
        _ => return None,
    })
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Takes the matching span of the original (unfolded) text, so a search or
/// typed text keeps its capitals and Turkish letters.
fn original_span(original: &str, folded: &str, folded_part: &str) -> String {
    let start = folded.find(folded_part).unwrap_or(0);
    let chars_before = folded[..start].chars().count();
    let len = folded_part.chars().count();
    original.chars().skip(chars_before).take(len).collect()
}

/// Recognises a quick command. `apps` is the Start-menu index.
pub fn parse(text: &str, apps: &AppIndex) -> Option<Quick> {
    let p = prepare(text);
    let (original, folded) = (p.original.trim().to_string(), p.folded.trim().to_string());
    if folded.is_empty() {
        return None;
    }
    let pat = patterns();

    if let Some(m) = media(&folded) {
        return Some(Quick::Media(m));
    }
    if let Some(w) = window(&folded) {
        return Some(Quick::Window(w));
    }
    if let Some((combo, label)) = shortcut(&folded) {
        return Some(Quick::Keys { combo, label });
    }
    let first = |c: &regex::Captures, n: usize| (1..=n).find_map(|i| c.get(i)).map(|m| m.as_str().to_string());
    if let Some(c) = pat.volume.captures(&folded) {
        let v: u32 = first(&c, 3)?.parse().ok()?;
        return Some(Quick::VolumePercent(v.min(100) as u8));
    }
    if let Some(c) = pat.brightness.captures(&folded) {
        let v: u32 = first(&c, 2)?.parse().ok()?;
        return Some(Quick::Brightness(v.min(100) as u8));
    }
    if let Some(c) = pat.toggle.captures(&folded) {
        let (what, verb) = (c[1].to_string(), &c[2]);
        let on = verb == "ac" || (verb == "gec" && (what.contains("karanlik") || what.contains("koyu")));
        let state = if on { Toggle::On } else { Toggle::Off };
        if what.contains("blue") {
            return Some(Quick::Bluetooth(state));
        }
        if what.contains("karanlik") || what.contains("koyu") {
            return Some(Quick::DarkMode(state));
        }
        if what.contains("acik") {
            return Some(Quick::DarkMode(if verb == "kapat" || verb == "kapa" { Toggle::On } else { Toggle::Off }));
        }
        return Some(Quick::Wifi(state));
    }
    if let Some(c) = pat.youtube.captures(&folded) {
        let q = original_span(&original, &folded, &first(&c, 2)?);
        return Some(Quick::OpenUrl { url: format!("https://www.youtube.com/results?search_query={}", url_encode(&q)), label: format!("YouTube'da \"{q}\"") });
    }
    if let Some(c) = pat.google.captures(&folded) {
        let q = original_span(&original, &folded, &first(&c, 3)?);
        return Some(Quick::OpenUrl { url: format!("https://www.google.com/search?q={}", url_encode(&q)), label: format!("\"{q}\" araması") });
    }
    if let Some(c) = pat.site.captures(&folded) {
        let site = first(&c, 2)?;
        let url = if site.starts_with("http") { site.clone() } else { format!("https://{site}") };
        return Some(Quick::OpenUrl { url, label: site });
    }
    if let Some(c) = pat.type_text.captures(&folded) {
        let part = first(&c, 2)?;
        // "kaydet yaz" gibi tek kelimeler kısayol değilse yazı olarak gider; çok kısa bir şey yazdırmayız
        if part.chars().count() >= 2 {
            return Some(Quick::TypeText(original_span(&original, &folded, &part)));
        }
    }

    // Open / close / switch: folder, settings page or an installed app
    let (verb, target) = if let Some(c) = pat.open_en.captures(&folded).or_else(|| pat.open.captures(&folded)) {
        ("open", c[1].to_string())
    } else if let Some(c) = pat.close_en.captures(&folded).or_else(|| pat.close.captures(&folded)) {
        ("close", c[1].to_string())
    } else if let Some(c) = pat.switch_en.captures(&folded).or_else(|| pat.switch.captures(&folded)) {
        ("switch", c[1].to_string())
    } else {
        return None;
    };
    let target = target.trim();
    if verb == "open" {
        if let Some(f) = folder(target.trim_end_matches(" klasorunu").trim_end_matches(" klasoru").trim_end_matches(" folder")) {
            return Some(Quick::OpenFolder(f));
        }
        if target.ends_with(" ayarlarini") || target.ends_with(" ayarlari") || target.ends_with(" settings") {
            if let Some((uri, label)) = settings_page(target) {
                return Some(Quick::Settings { uri, label });
            }
        }
    }
    let app = apps.find(target)?;
    Some(match verb {
        "open" => Quick::OpenApp(app),
        "close" => Quick::CloseApp(app),
        _ => Quick::SwitchTo(app),
    })
}

// ---------------------------------------------------------------- app index

/// Installed applications with fuzzy, Turkish-aware lookup.
#[derive(Debug, Clone, Default)]
pub struct AppIndex {
    apps: Vec<App>,
    aliases: BTreeMap<String, String>,
}

/// Common spoken names for apps whose Start-menu name is different.
const ALIASES: &[(&str, &str)] = &[
    ("chrome", "google chrome"),
    ("krom", "google chrome"),
    ("vs code", "visual studio code"),
    ("vscode", "visual studio code"),
    ("vs kod", "visual studio code"),
    ("kod", "visual studio code"),
    ("word", "word"),
    ("excel", "excel"),
    ("powerpoint", "powerpoint"),
    ("not defteri", "notepad"),
    ("notepad", "notepad"),
    ("hesap makinesi", "calculator"),
    ("takvim", "calendar"),
    ("posta", "mail"),
    ("fotograflar", "photos"),
    ("saat", "clock"),
    ("kamera", "camera"),
    ("magaza", "microsoft store"),
    ("edge", "microsoft edge"),
    ("komut istemi", "command prompt"),
    ("cmd", "command prompt"),
    ("terminal", "terminal"),
    ("kayit defteri", "registry editor"),
    ("paint", "paint"),
    ("boya", "paint"),
    ("ekran alintisi", "snipping tool"),
    ("unity", "unity hub"),
    ("whatsapp", "whatsapp"),
    ("teams", "microsoft teams"),
    ("ayarlar", "settings"),
];

impl AppIndex {
    pub fn new(mut apps: Vec<App>, extra: &BTreeMap<String, (String, String)>) -> Self {
        // Hand-configured apps from runtime.json keep working
        for (key, (file, label)) in extra {
            if !apps.iter().any(|a| crate::fold::fold(&a.name) == crate::fold::fold(label)) {
                apps.push(App { name: label.clone(), target: file.clone() });
            }
            let _ = key;
        }
        let mut aliases: BTreeMap<String, String> = ALIASES.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        for (key, (_, label)) in extra {
            aliases.insert(crate::fold::fold(key), crate::fold::fold(label));
        }
        Self { apps, aliases }
    }

    pub fn len(&self) -> usize {
        self.apps.len()
    }
    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    /// Best match for a spoken name, or None when nothing is close enough.
    pub fn find(&self, spoken: &str) -> Option<App> {
        let raw = crate::fold::fold(spoken.trim());
        let words: Vec<&str> = raw.split_whitespace().collect();
        let mut candidates = vec![raw.clone(), strip_suffix(&raw)];
        if let Some(last) = words.last() {
            let mut w = words.clone();
            let s = strip_suffix(last);
            w.pop();
            w.push(&s);
            candidates.push(w.join(" "));
        }
        for c in candidates.clone() {
            if let Some(a) = self.aliases.get(&c) {
                candidates.insert(0, a.clone());
            }
        }
        let mut best: Option<(u32, &App)> = None;
        for app in &self.apps {
            let name = crate::fold::fold(&app.name);
            for c in &candidates {
                let score = match_score(c, &name);
                if score > best.map(|b| b.0).unwrap_or(0) {
                    best = Some((score, app));
                }
            }
        }
        best.filter(|(s, _)| *s >= 60).map(|(_, a)| a.clone())
    }
}

/// 100 = exact, 90 = whole-word prefix, 80 = all words present,
/// 60–75 = near spelling. 0 = no match.
fn match_score(spoken: &str, name: &str) -> u32 {
    if spoken.is_empty() {
        return 0;
    }
    if spoken == name {
        return 100;
    }
    let name_words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let spoken_words: Vec<&str> = spoken.split_whitespace().collect();
    if name.starts_with(&format!("{spoken} ")) {
        return 90;
    }
    if spoken_words.iter().all(|w| name_words.contains(w)) {
        // "chrome" in "google chrome": strong if it is most of the name
        return 80 - (name_words.len().saturating_sub(spoken_words.len()) as u32).min(3) * 3;
    }
    if spoken_words.len() == 1 && spoken.len() >= 4 {
        let best = name_words.iter().map(|w| similarity(spoken, w)).fold(0.0, f64::max);
        if best >= 0.8 {
            return (60.0 + (best - 0.8) * 75.0) as u32;
        }
    }
    0
}

fn similarity(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev = cur;
    }
    1.0 - prev[b.len()] as f64 / a.len().max(b.len()).max(1) as f64
}

/// Reads the Start menu once (cached to `cache`), then refreshes in the background.
pub fn load_apps(cache: &std::path::Path) -> Vec<App> {
    let cached: Vec<App> = std::fs::read_to_string(cache).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if !cached.is_empty() {
        let path = cache.to_path_buf();
        std::thread::spawn(move || {
            let fresh = scan_apps();
            if !fresh.is_empty() {
                let _ = std::fs::write(&path, serde_json::to_string(&fresh).unwrap_or_default());
            }
        });
        return cached;
    }
    let fresh = scan_apps();
    if !fresh.is_empty() {
        let _ = std::fs::write(cache, serde_json::to_string(&fresh).unwrap_or_default());
    }
    fresh
}

/// Every app in the Start menu, Store apps included (`Get-StartApps`).
pub fn scan_apps() -> Vec<App> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-StartApps | ConvertTo-Json -Compress"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output();
        let Ok(out) = out else { return vec![] };
        #[derive(serde::Deserialize)]
        struct Row {
            #[serde(rename = "Name")]
            name: String,
            #[serde(rename = "AppID")]
            app_id: String,
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let rows: Vec<Row> = serde_json::from_str(&text)
            .or_else(|_| serde_json::from_str::<Row>(&text).map(|r| vec![r]))
            .unwrap_or_default();
        rows.into_iter()
            .filter(|r| !r.name.trim().is_empty())
            .map(|r| App { name: r.name, target: format!("shell:AppsFolder\\{}", r.app_id) })
            .collect()
    }
    #[cfg(not(windows))]
    {
        vec![]
    }
}

// ---------------------------------------------------------------- executing

mod keys {
    pub const CTRL: u16 = 0x11;
    pub const SHIFT: u16 = 0x10;
    pub const ALT: u16 = 0x12;
    pub const WIN: u16 = 0x5B;
    pub const RETURN: u16 = 0x0D;
    pub const ESC: u16 = 0x1B;
    pub const F4: u16 = 0x73;
    pub const F5: u16 = 0x74;
    pub const TAB: u16 = 0x09;
    pub const UP: u16 = 0x26;
    pub const DOWN: u16 = 0x28;
    pub const LEFT: u16 = 0x25;
    pub const RIGHT: u16 = 0x27;
    pub const PERIOD: u16 = 0xBE;
    pub const VOL_DOWN: u16 = 0xAE;
    pub const VOL_UP: u16 = 0xAF;
    pub const MEDIA_NEXT: u16 = 0xB0;
    pub const MEDIA_PREV: u16 = 0xB1;
    pub const MEDIA_STOP: u16 = 0xB2;
    pub const MEDIA_PLAY: u16 = 0xB3;
}

fn folder_path(f: Folder) -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    let one = |a: &str| {
        let od = home.join("OneDrive").join(a);
        if od.exists() { od } else { home.join(a) }
    };
    match f {
        Folder::Desktop => one("Desktop"),
        Folder::Documents => one("Documents"),
        Folder::Pictures => one("Pictures"),
        Folder::Downloads => home.join("Downloads"),
        Folder::Videos => home.join("Videos"),
        Folder::Music => home.join("Music"),
        Folder::Home => home,
    }
}

fn folder_label(f: Folder) -> &'static str {
    match f {
        Folder::Desktop => "Masaüstü",
        Folder::Documents => "Belgeler",
        Folder::Downloads => "İndirilenler",
        Folder::Pictures => "Resimler",
        Folder::Videos => "Videolar",
        Folder::Music => "Müzik",
        Folder::Home => "Kullanıcı klasörü",
    }
}

/// Carries out a quick command and returns what to say.
pub fn execute(q: &Quick) -> Result<String, String> {
    let said = run(q)?;
    Ok(match q.risk().note {
        Some(note) => format!("{said} {note}"),
        None => said,
    })
}

#[cfg(not(windows))]
fn run(_q: &Quick) -> Result<String, String> {
    Err("Bu işlem yalnızca Windows bilgisayarda çalışır.".into())
}

#[cfg(windows)]
fn run(q: &Quick) -> Result<String, String> {
    use keys::*;
    use win::*;
    match q {
        Quick::OpenApp(app) => open(&app.target).map(|_| format!("{} açılıyor.", app.name)),
        Quick::CloseApp(app) => close_app(app).map(|n| if n > 0 { format!("{} kapatılıyor.", app.name) } else { format!("{} açık görünmüyor.", app.name) }),
        Quick::SwitchTo(app) => {
            if focus_app(app) { Ok(format!("{} penceresine geçtim.", app.name)) } else { open(&app.target).map(|_| format!("{} açık değildi, açıyorum.", app.name)) }
        }
        Quick::OpenFolder(f) => open(&folder_path(*f).to_string_lossy()).map(|_| format!("{} açılıyor.", folder_label(*f))),
        Quick::OpenUrl { url, label } => open(url).map(|_| format!("{label} açılıyor.")),
        Quick::Settings { uri, label } => open(uri).map(|_| format!("{label} açılıyor.")),
        Quick::Media(m) => {
            let k = match m { Media::PlayPause => MEDIA_PLAY, Media::Next => MEDIA_NEXT, Media::Previous => MEDIA_PREV, Media::Stop => MEDIA_STOP };
            press(&[k]);
            Ok(match m { Media::PlayPause => "Tamam.", Media::Next => "Sonraki.", Media::Previous => "Önceki.", Media::Stop => "Durdurdum." }.into())
        }
        Quick::VolumePercent(v) => {
            // Her adım %2: önce sıfıra indir, sonra istenen seviyeye çık
            for _ in 0..50 { press(&[VOL_DOWN]); }
            for _ in 0..(*v as u32 / 2) { press(&[VOL_UP]); }
            Ok(format!("Ses yüzde {v}."))
        }
        Quick::Keys { combo, label } => { press(combo); Ok(format!("{label}.")) }
        Quick::TypeText(t) => { type_text(t); Ok("Yazdım.".into()) }
        Quick::Window(w) => {
            let combo: &[u16] = match w {
                Window::Minimize => &[WIN, DOWN],
                Window::Maximize => &[WIN, UP],
                Window::ShowDesktop => &[WIN, b'D' as u16],
                Window::SwitchNext => &[ALT, TAB],
                Window::SnapLeft => &[WIN, LEFT],
                Window::SnapRight => &[WIN, RIGHT],
            };
            press(combo);
            Ok("Tamam.".into())
        }
        Quick::DarkMode(t) => dark_mode(*t == Toggle::On).map(|_| if *t == Toggle::On { "Karanlık moda geçtim.".into() } else { "Açık temaya geçtim.".into() }),
        Quick::Brightness(v) => powershell(&format!("(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods).WmiSetBrightness(1,{v})"))
            .map(|_| format!("Parlaklık yüzde {v}."))
            .map_err(|_| "Bu ekranın parlaklığı buradan ayarlanamıyor (harici monitörlerde çalışmaz).".into()),
        Quick::Wifi(t) => radio("WiFi", *t == Toggle::On).map(|_| if *t == Toggle::On { "Wi-Fi açıldı.".into() } else { "Wi-Fi kapatıldı.".into() }),
        Quick::Bluetooth(t) => radio("Bluetooth", *t == Toggle::On).map(|_| if *t == Toggle::On { "Bluetooth açıldı.".into() } else { "Bluetooth kapatıldı.".into() }),
    }
}

#[cfg(windows)]
mod win {
    use super::App;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// ShellExecute: opens apps, shortcuts, folders, URLs and ms-settings pages.
    pub fn open(target: &str) -> Result<(), String> {
        let (file, verb) = (wide(target), wide("open"));
        let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
        if r as isize > 32 { Ok(()) } else { Err("Açılamadı.".into()) }
    }

    fn key(vk: u16, up: bool) -> INPUT {
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 } } }
    }

    /// Presses a combination: all keys down in order, then up in reverse.
    pub fn press(combo: &[u16]) {
        let mut v: Vec<INPUT> = combo.iter().map(|&k| key(k, false)).collect();
        v.extend(combo.iter().rev().map(|&k| key(k, true)));
        unsafe { SendInput(v.len() as u32, v.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    }

    /// Types any text, Turkish and Arabic letters included.
    pub fn type_text(text: &str) {
        let mut v = Vec::new();
        for u in text.encode_utf16() {
            for up in [false, true] {
                v.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: 0, wScan: u, dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 } } });
            }
        }
        unsafe { SendInput(v.len() as u32, v.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    }

    pub fn powershell(script: &str) -> Result<String, String> {
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(String::from_utf8_lossy(&out.stderr).into_owned()) }
    }

    /// Process names for an app: from the shortcut's target exe, or from the app id.
    fn process_names(app: &App) -> Vec<String> {
        let mut names = vec![];
        let t = app.target.to_lowercase();
        if let Some(exe) = t.rsplit(['\\', '/']).next().filter(|e| e.ends_with(".exe")) {
            names.push(exe.trim_end_matches(".exe").to_string());
        }
        if let Some(exe) = t.split('!').next().and_then(|s| s.rsplit('\\').next()).filter(|e| e.ends_with(".exe")) {
            names.push(exe.trim_end_matches(".exe").to_string());
        }
        // Store ids and plain names: try the last word of the app name ("Google Chrome" -> chrome)
        if let Some(last) = app.name.split_whitespace().last() {
            names.push(last.to_lowercase());
        }
        names.push(app.name.to_lowercase().replace(' ', ""));
        names.sort();
        names.dedup();
        names.retain(|n| n.len() >= 3 && n.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '.'));
        names
    }

    /// Asks the app's windows to close (like clicking X), so the app can offer to save.
    pub fn close_app(app: &App) -> Result<usize, String> {
        let names = process_names(app).iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(",");
        let script = format!("$p = Get-Process -Name {names} -ErrorAction SilentlyContinue | Where-Object {{ $_.MainWindowHandle -ne 0 }}; $p | ForEach-Object {{ [void]$_.CloseMainWindow() }}; $p.Count");
        let out = powershell(&script)?;
        Ok(out.trim().parse().unwrap_or(0))
    }

    pub fn focus_app(app: &App) -> bool {
        let names = process_names(app).iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(",");
        let script = format!("$p = Get-Process -Name {names} -ErrorAction SilentlyContinue | Where-Object {{ $_.MainWindowHandle -ne 0 }} | Select-Object -First 1; if ($p) {{ (New-Object -ComObject WScript.Shell).AppActivate($p.Id) }} else {{ $false }}");
        powershell(&script).map(|s| s.trim().eq_ignore_ascii_case("true")).unwrap_or(false)
    }

    pub fn dark_mode(on: bool) -> Result<(), String> {
        let v = if on { 0 } else { 1 };
        powershell(&format!(
            "$k='HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize'; Set-ItemProperty $k AppsUseLightTheme {v}; Set-ItemProperty $k SystemUsesLightTheme {v}"
        ))
        .map(|_| ())
    }

    /// Wi-Fi / Bluetooth radio on or off through Windows.Devices.Radios (no admin needed).
    pub fn radio(kind: &str, on: bool) -> Result<(), String> {
        let state = if on { "On" } else { "Off" };
        let script = format!(r#"
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$await = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' }} | Select-Object -First 1
function Wait($op, $t) {{ $task = $await.MakeGenericMethod($t).Invoke($null, @($op)); $task.Wait(-1) | Out-Null; $task.Result }}
[Windows.Devices.Radios.Radio,Windows.System.Devices,ContentType=WindowsRuntime] | Out-Null
[void](Wait ([Windows.Devices.Radios.Radio]::RequestAccessAsync()) ([Windows.Devices.Radios.RadioAccessStatus]))
$radios = Wait ([Windows.Devices.Radios.Radio]::GetRadiosAsync()) ([System.Collections.Generic.IReadOnlyList[Windows.Devices.Radios.Radio]])
$r = $radios | Where-Object {{ $_.Kind -eq '{kind}' }} | Select-Object -First 1
if (-not $r) {{ throw 'yok' }}
[void](Wait ($r.SetStateAsync('{state}')) ([Windows.Devices.Radios.RadioAccessStatus]))
"#);
        powershell(&script).map(|_| ()).map_err(|_| format!("{kind} bu bilgisayarda bulunamadı ya da değiştirilemedi."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> AppIndex {
        let apps = ["Google Chrome", "Visual Studio Code", "Spotify", "Discord", "Unity Hub", "Notepad", "Calculator", "Microsoft Word", "Command Prompt", "WhatsApp", "Steam"]
            .iter()
            .map(|n| App { name: n.to_string(), target: format!("shell:AppsFolder\\{n}") })
            .collect();
        AppIndex::new(apps, &BTreeMap::new())
    }

    fn app(q: Option<Quick>) -> String {
        match q {
            Some(Quick::OpenApp(a) | Quick::CloseApp(a) | Quick::SwitchTo(a)) => a.name,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn opens_any_installed_app_by_spoken_name() {
        let i = index();
        assert_eq!(app(parse("Chrome'u aç", &i)), "Google Chrome");
        assert_eq!(app(parse("spotify'ı aç", &i)), "Spotify");
        assert_eq!(app(parse("VS Code'u aç", &i)), "Visual Studio Code");
        assert_eq!(app(parse("discordu başlat", &i)), "Discord");
        assert_eq!(app(parse("unity hub'ı aç", &i)), "Unity Hub");
        assert_eq!(app(parse("open steam", &i)), "Steam");
        assert_eq!(app(parse("not defterini aç", &i)), "Notepad");
        assert_eq!(app(parse("hesap makinesini çalıştır", &i)), "Calculator");
        assert_eq!(app(parse("wordü aç", &i)), "Microsoft Word");
        assert_eq!(app(parse("spotfy aç", &i)), "Spotify", "küçük yazım hatası");
        assert!(matches!(parse("Chrome'u kapat", &i), Some(Quick::CloseApp(_))));
        assert!(matches!(parse("discord'a geç", &i), Some(Quick::SwitchTo(_))));
    }

    #[test]
    fn unknown_things_fall_through_to_the_model() {
        let i = index();
        assert_eq!(parse("ışığı aç", &i), None);
        assert_eq!(parse("bana bir fıkra anlat", &i), None);
        assert_eq!(parse("kapıyı kapat", &i), None);
        assert_eq!(parse("bana bir şiir yaz", &i), None, "model işi, pencereye yazılmaz");
        assert_eq!(parse("annemi ara", &i), None, "telefon değil, web araması da değil");
    }

    #[test]
    fn power_tools_open_with_a_warning() {
        let i = index();
        let q = parse("cmd aç", &i).unwrap();
        assert!(matches!(&q, Quick::OpenApp(a) if a.name == "Command Prompt"));
        assert_eq!(q.risk().level, Level::Warn);
    }

    #[test]
    fn folders_settings_and_web() {
        let i = index();
        assert_eq!(parse("indirilenler klasörünü aç", &i), Some(Quick::OpenFolder(Folder::Downloads)));
        assert_eq!(parse("masaüstünü aç", &i), Some(Quick::OpenFolder(Folder::Desktop)));
        assert!(matches!(parse("bluetooth ayarlarını aç", &i), Some(Quick::Settings { uri: "ms-settings:bluetooth", .. })));
        assert!(matches!(parse("wifi ayarlarını aç", &i), Some(Quick::Settings { uri: "ms-settings:network-wifi", .. })));
        match parse("Google'da Rust öğren ara", &i) {
            Some(Quick::OpenUrl { url, .. }) => assert_eq!(url, "https://www.google.com/search?q=Rust+%C3%B6%C4%9Fren"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(parse("youtube'da lofi müzik aç", &i), Some(Quick::OpenUrl { url, .. }) if url.contains("youtube.com/results?search_query=lofi+m%C3%BCzik")));
        assert!(matches!(parse("github.com'u aç", &i), Some(Quick::OpenUrl { url, .. }) if url == "https://github.com"));
    }

    #[test]
    fn media_volume_keys_and_settings() {
        let i = index();
        assert_eq!(parse("müziği durdur", &i), Some(Quick::Media(Media::PlayPause)));
        assert_eq!(parse("sonraki şarkı", &i), Some(Quick::Media(Media::Next)));
        assert_eq!(parse("sesi yüzde 30 yap", &i), Some(Quick::VolumePercent(30)));
        assert_eq!(parse("ses seviyesini 70 yap", &i), Some(Quick::VolumePercent(70)));
        assert_eq!(parse("parlaklığı yüzde 50 yap", &i), Some(Quick::Brightness(50)));
        assert_eq!(parse("wifi'yi kapat", &i), Some(Quick::Wifi(Toggle::Off)));
        assert_eq!(parse("bluetooth'u aç", &i), Some(Quick::Bluetooth(Toggle::On)));
        assert_eq!(parse("karanlık moda geç", &i), Some(Quick::DarkMode(Toggle::On)));
        assert_eq!(parse("açık temaya geç", &i), Some(Quick::DarkMode(Toggle::Off)));
        assert!(matches!(parse("kopyala", &i), Some(Quick::Keys { label: "Kopyala", .. })));
        assert!(matches!(parse("ekran görüntüsü al", &i), Some(Quick::Keys { label: "Ekran görüntüsü", .. })));
        assert_eq!(parse("masaüstünü göster", &i), Some(Quick::Window(Window::ShowDesktop)));
        assert_eq!(parse("yaz: Merhaba Dünya", &i), Some(Quick::TypeText("Merhaba Dünya".into())));
        assert_eq!(parse("Görüşürüz yarın diye yaz", &i), Some(Quick::TypeText("Görüşürüz yarın".into())));
    }

    #[test]
    fn risky_steps_say_why() {
        assert!(Quick::Wifi(Toggle::Off).risk().note.unwrap().contains("İnternet"));
        assert_eq!(Quick::Wifi(Toggle::On).risk().level, Level::None);
        assert!(Quick::CloseApp(App { name: "Word".into(), target: String::new() }).risk().note.is_some());
    }
}
