//! Reminders and assignments, parsed deterministically from the owner's text
//! (Turkish first, simple English too). Stored locally as JSON.

use crate::fold::prepare;
use chrono::{DateTime, Datelike, Duration, Local, NaiveTime, TimeZone, Weekday};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReminderCommand {
    Add { at: DateTime<Local>, title: String },
    List,
    Delete(usize),
    Clear,
    AddAssignment { due: Option<DateTime<Local>>, title: String },
    ListAssignments,
    CompleteAssignment(usize),
    Brief,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Reminder {
    pub at: DateTime<Local>,
    pub title: String,
    #[serde(default)]
    pub fired: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Assignment {
    pub title: String,
    pub due: Option<DateTime<Local>>,
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    reminders: Vec<Reminder>,
    assignments: Vec<Assignment>,
}

fn word_number(w: &str) -> Option<f64> {
    Some(match w {
        "bir" | "one" | "a" | "an" => 1.0,
        "iki" | "two" => 2.0,
        "uc" | "three" => 3.0,
        "dort" | "four" => 4.0,
        "bes" | "five" => 5.0,
        "on" | "ten" => 10.0,
        "onbes" | "fifteen" => 15.0,
        "yirmi" | "twenty" => 20.0,
        "otuz" | "thirty" => 30.0,
        "yarim" | "half" => 0.5,
        n => return n.parse().ok(),
    })
}

struct Grammar {
    relative: Regex,
    tomorrow: Regex,
    weekday: Regex,
    clock: Regex,
    period_hour: Regex,
    remind_word: Regex,
    list: Regex,
    delete: Regex,
    clear: Regex,
    assignment: Regex,
    list_assign: Regex,
    done: Regex,
    brief: Regex,
}

fn grammar() -> &'static Grammar {
    static G: OnceLock<Grammar> = OnceLock::new();
    G.get_or_init(|| {
        let r = |s: &str| Regex::new(s).unwrap();
        Grammar {
            relative: r(r"(?:in\s+)?\b(\d{1,3}|bir|iki|uc|dort|bes|on|onbes|yirmi|otuz|yarim|one|two|three|five|ten|fifteen|twenty|thirty|half|an?)\s*(saniye|sn|dakika|dk|saat|gun|hafta|seconds?|minutes?|mins?|hours?|days?)(?:\s+(\d{1,3})\s*(?:dakika|dk|minutes?))?(?:\s+sonra(?:ya|sinda)?)?\b"),
            tomorrow: r(r"\b(yarin|tomorrow|obur\s+gun|bugun|today)\b"),
            weekday: r(r"\b(pazartesi|sali|carsamba|persembe|cuma|cumartesi|pazar)(?:\s+gunu)?\b"),
            clock: r(r"\b(?:(sabah|ogleden\s+sonra|ogle|aksam|gece)\s+)?(?:saat\s+|at\s+)?(\d{1,2})[:.](\d{2})(?:'?(?:da|de|ta|te|a|e))?\b"),
            period_hour: r(r"\b(?:(sabah|ogleden\s+sonra|ogle|aksam|gece)\s+)?(?:saat|at)\s+(\d{1,2})(?:\s*(am|pm))?(?:'?(?:da|de|ta|te|a|e))?\b"),
            remind_word: r(r"\b(?:hatirlat\w*|uyar\w*|haber\s+ver\w*|alarm\s+kur\w*|remind(?:\s+me)?)\b"),
            list: r(r"^(?:hatirlaticilar(?:im|imi|i)?|hatirlaticilari(?:mi)?\s+(?:goster|listele|oku)|neleri?\s+hatirlatacaksin|(?:show|list)\s+(?:my\s+)?reminders)$"),
            delete: r(r"^(?:(\d{1,3})\.?\s*hatirlatici(?:yi)?\s+sil|delete\s+reminder\s+(\d{1,3}))$"),
            clear: r(r"^(?:(?:tum|butun)\s+hatirlaticilar(?:i|imi)\s+sil|clear\s+(?:all\s+)?reminders)$"),
            assignment: r(r"^(?:odev|proje|teslim)\s+ekle\b[\s:,-]*(.*)$"),
            list_assign: r(r"^(?:odevlerim|odevleri(?:mi)?\s+(?:goster|listele|soyle)|yaklasan\s+(?:teslimler|odevler)|teslimlerim)$"),
            done: r(r"^(\d{1,3})\.?\s*odev(?:i)?\s+(?:bitti|tamamlandi|tamam|teslim\s+edildi)$"),
            brief: r(r"^(?:gunluk\s+ozet|bugun\s+ne\s+var|bugunku\s+plan(?:im)?|gunun\s+ozeti|daily\s+brief)$"),
        }
    })
}

fn at_hour(day: DateTime<Local>, hour: u32, minute: u32) -> Option<DateTime<Local>> {
    let t = NaiveTime::from_hms_opt(hour, minute, 0)?;
    Local.from_local_datetime(&day.date_naive().and_time(t)).earliest()
}

fn adjust_period(period: Option<&str>, hour: u32) -> u32 {
    match period {
        Some(p) if (p.starts_with("aksam") || p.starts_with("ogleden") || p == "pm" || p == "gece") && hour < 12 => {
            if p == "gece" && hour < 5 { hour } else { hour + 12 }
        }
        Some("am") if hour == 12 => 0,
        _ => hour,
    }
}

/// Finds a moment in `folded`. Returns the time and the byte spans to cut from the title.
fn find_time(folded: &str, now: DateTime<Local>) -> Option<(DateTime<Local>, Vec<(usize, usize)>)> {
    let g = grammar();
    if let Some(c) = g.relative.captures(folded) {
        let n = word_number(&c[1])?;
        let unit = &c[2];
        let secs = if unit.starts_with('s') && !unit.starts_with("saat") {
            n
        } else if unit.starts_with("d") || unit.starts_with("min") {
            n * 60.0
        } else if unit.starts_with("saat") || unit.starts_with("hour") {
            n * 3600.0
        } else if unit.starts_with("gun") || unit.starts_with("day") {
            n * 86400.0
        } else {
            n * 604800.0
        };
        let extra = c.get(3).and_then(|m| m.as_str().parse::<f64>().ok()).unwrap_or(0.0) * 60.0;
        let m = c.get(0).unwrap();
        return Some((now + Duration::seconds((secs + extra) as i64), vec![(m.start(), m.end())]));
    }
    let mut spans = vec![];
    let mut day = now;
    let mut day_given = false;
    if let Some(m) = g.tomorrow.captures(folded) {
        let word = m.get(1).unwrap();
        day = match word.as_str() {
            "yarin" | "tomorrow" => now + Duration::days(1),
            "bugun" | "today" => now,
            _ => now + Duration::days(2),
        };
        day_given = true;
        spans.push((word.start(), word.end()));
    } else if let Some(m) = g.weekday.captures(folded) {
        let target = match &m[1] {
            "pazartesi" => Weekday::Mon,
            "sali" => Weekday::Tue,
            "carsamba" => Weekday::Wed,
            "persembe" => Weekday::Thu,
            "cuma" => Weekday::Fri,
            "cumartesi" => Weekday::Sat,
            _ => Weekday::Sun,
        };
        let mut ahead = (target.num_days_from_monday() as i64 - now.weekday().num_days_from_monday() as i64 + 7) % 7;
        if ahead == 0 {
            ahead = 7;
        }
        day = now + Duration::days(ahead);
        day_given = true;
        let whole = m.get(0).unwrap();
        spans.push((whole.start(), whole.end()));
    }
    let (hour, minute) = if let Some(c) = g.clock.captures(folded) {
        let whole = c.get(0).unwrap();
        spans.push((whole.start(), whole.end()));
        (adjust_period(c.get(1).map(|m| m.as_str()), c[2].parse().ok()?), c[3].parse().ok()?)
    } else if let Some(c) = g.period_hour.captures(folded) {
        let whole = c.get(0).unwrap();
        spans.push((whole.start(), whole.end()));
        let period = c.get(1).or(c.get(3)).map(|m| m.as_str());
        (adjust_period(period, c[2].parse().ok()?), 0)
    } else if day_given {
        (9, 0)
    } else {
        return None;
    };
    if hour > 23 || minute > 59 {
        return None;
    }
    let mut at = at_hour(day, hour, minute)?;
    if at <= now && !day_given {
        at = at + Duration::days(1);
    }
    Some((at, spans))
}

fn clean_title(folded: &str, original: &str, spans: &[(usize, usize)], extra: &Regex) -> String {
    // Folding keeps a 1:1 character mapping, so cut by character index.
    let fchars: Vec<char> = folded.chars().collect();
    let ochars: Vec<char> = original.chars().collect();
    let to_char = |byte: usize| folded[..byte].chars().count();
    let mut keep = vec![true; fchars.len()];
    let mut cut = |s: usize, e: usize| {
        for k in keep.iter_mut().take(e).skip(s) {
            *k = false;
        }
    };
    for (s, e) in spans {
        cut(to_char(*s), to_char(*e));
    }
    for m in extra.find_iter(folded) {
        cut(to_char(m.start()), to_char(m.end()));
    }
    let text: String = ochars.iter().zip(keep).filter(|(_, k)| *k).map(|(c, _)| c).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.trim_matches(|c: char| c.is_whitespace() || ":;,.-".contains(c));
    text.strip_prefix("to ").unwrap_or(text).to_string()
}

pub fn parse(text: &str, now: DateTime<Local>) -> Option<ReminderCommand> {
    let p = prepare(text);
    let f = p.folded.as_str();
    let g = grammar();
    if f.is_empty() {
        return None;
    }
    if g.list.is_match(f) {
        return Some(ReminderCommand::List);
    }
    if g.clear.is_match(f) {
        return Some(ReminderCommand::Clear);
    }
    if let Some(c) = g.delete.captures(f) {
        let n = c.get(1).or(c.get(2))?.as_str().parse().ok()?;
        return Some(ReminderCommand::Delete(n));
    }
    if g.list_assign.is_match(f) {
        return Some(ReminderCommand::ListAssignments);
    }
    if let Some(c) = g.done.captures(f) {
        return Some(ReminderCommand::CompleteAssignment(c[1].parse().ok()?));
    }
    if g.brief.is_match(f) {
        return Some(ReminderCommand::Brief);
    }
    static FILLER: OnceLock<Regex> = OnceLock::new();
    let filler = FILLER.get_or_init(|| {
        Regex::new(r"\b(?:bana\s+)?(?:hatirlat\w*|uyar\w*|haber\s+ver\w*|alarm\s+kur\w*|remind\s+me(?:\s+to)?|lutfen|diye|icin)\b|^(?:odev|proje|teslim)\s+ekle\b").unwrap()
    });
    if let Some(c) = g.assignment.captures(f) {
        let _ = c;
        let found = find_time(f, now);
        let spans = found.as_ref().map(|(_, s)| s.clone()).unwrap_or_default();
        let title = clean_title(f, &p.original, &spans, filler);
        if title.is_empty() {
            return None;
        }
        return Some(ReminderCommand::AddAssignment { due: found.map(|(t, _)| t), title });
    }
    let question = Regex::new(r"\b(?:nasil|nedir|neden|niye|how|what|why)\b").unwrap();
    if g.remind_word.is_match(f) && !question.is_match(f) {
        let (at, spans) = find_time(f, now)?;
        let title = clean_title(f, &p.original, &spans, filler);
        let title = if title.is_empty() { "Hatırlatma".to_string() } else { title };
        return Some(ReminderCommand::Add { at, title });
    }
    None
}

pub struct Reminders {
    path: PathBuf,
    store: Store,
}

fn when_text(at: &DateTime<Local>, now: &DateTime<Local>) -> String {
    let day = if at.date_naive() == now.date_naive() {
        "bugün".to_string()
    } else if at.date_naive() == (*now + Duration::days(1)).date_naive() {
        "yarın".to_string()
    } else {
        at.format("%d.%m.%Y").to_string()
    };
    format!("{day} {}", at.format("%H:%M"))
}

impl Reminders {
    pub fn open(path: PathBuf) -> Self {
        let store = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Self { path, store }
    }

    fn save(&self) -> Result<(), String> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.store).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }

    pub fn run(&mut self, cmd: ReminderCommand, now: DateTime<Local>) -> Result<String, String> {
        let pending: Vec<usize> = (0..self.store.reminders.len()).filter(|i| !self.store.reminders[*i].fired).collect();
        let reply = match cmd {
            ReminderCommand::Add { at, title } => {
                let reply = format!("Tamam, {} için hatırlatacağım: {}", when_text(&at, &now), title);
                self.store.reminders.push(Reminder { at, title, fired: false });
                self.store.reminders.sort_by_key(|r| r.at);
                reply
            }
            ReminderCommand::List => {
                if pending.is_empty() {
                    return Ok("Bekleyen hatırlatıcın yok.".into());
                }
                let lines: Vec<String> = pending.iter().enumerate().map(|(n, i)| {
                    let r = &self.store.reminders[*i];
                    format!("{}. {} — {}", n + 1, when_text(&r.at, &now), r.title)
                }).collect();
                return Ok(format!("Hatırlatıcıların:\n{}", lines.join("\n")));
            }
            ReminderCommand::Delete(n) => {
                let i = *pending.get(n.wrapping_sub(1)).ok_or("Bu numarada hatırlatıcı yok.")?;
                let r = self.store.reminders.remove(i);
                format!("Silindi: {}", r.title)
            }
            ReminderCommand::Clear => {
                self.store.reminders.retain(|r| r.fired);
                "Tüm hatırlatıcılar silindi.".into()
            }
            ReminderCommand::AddAssignment { due, title } => {
                let reply = match &due {
                    Some(d) => format!("Ödev eklendi: {title} (teslim: {})", when_text(d, &now)),
                    None => format!("Ödev eklendi: {title}"),
                };
                self.store.assignments.push(Assignment { title, due, done: false });
                reply
            }
            ReminderCommand::ListAssignments => {
                let open: Vec<&Assignment> = self.store.assignments.iter().filter(|a| !a.done).collect();
                if open.is_empty() {
                    return Ok("Açık ödevin yok.".into());
                }
                let lines: Vec<String> = open.iter().enumerate().map(|(n, a)| match &a.due {
                    Some(d) => format!("{}. {} — teslim {}", n + 1, a.title, when_text(d, &now)),
                    None => format!("{}. {}", n + 1, a.title),
                }).collect();
                return Ok(format!("Ödevlerin:\n{}", lines.join("\n")));
            }
            ReminderCommand::CompleteAssignment(n) => {
                let a = self.store.assignments.iter_mut().filter(|a| !a.done).nth(n.wrapping_sub(1)).ok_or("Bu numarada ödev yok.")?;
                a.done = true;
                format!("Tebrikler, tamamlandı: {}", a.title)
            }
            ReminderCommand::Brief => {
                let today: Vec<String> = self.store.reminders.iter().filter(|r| !r.fired && r.at.date_naive() == now.date_naive()).map(|r| format!("{} {}", r.at.format("%H:%M"), r.title)).collect();
                let soon: Vec<String> = self.store.assignments.iter().filter(|a| !a.done && a.due.map(|d| d - now < Duration::days(3)).unwrap_or(false)).map(|a| a.title.clone()).collect();
                return Ok(format!(
                    "Bugün: {}\nYaklaşan teslimler: {}",
                    if today.is_empty() { "hatırlatıcı yok".into() } else { today.join(", ") },
                    if soon.is_empty() { "yok".into() } else { soon.join(", ") }
                ));
            }
        };
        self.save()?;
        Ok(reply)
    }

    /// Returns reminders that are due and marks them fired.
    pub fn due(&mut self, now: DateTime<Local>) -> Vec<Reminder> {
        let mut out = vec![];
        for r in self.store.reminders.iter_mut().filter(|r| !r.fired && r.at <= now) {
            r.fired = true;
            out.push(r.clone());
        }
        if !out.is_empty() {
            let _ = self.save();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 22, 14, 0, 0).unwrap()
    }

    #[test]
    fn relative_reminders() {
        match parse("10 dakika sonra çayı ocaktan almayı hatırlat", now()) {
            Some(ReminderCommand::Add { at, title }) => {
                assert_eq!(at, now() + Duration::minutes(10));
                assert_eq!(title, "çayı ocaktan almayı");
            }
            other => panic!("{other:?}"),
        }
        match parse("remind me in 2 hours to call mom", now()) {
            Some(ReminderCommand::Add { at, title }) => {
                assert_eq!(at, now() + Duration::hours(2));
                assert_eq!(title, "call mom");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn absolute_reminders() {
        match parse("yarın saat 9:30'da sunumu hatırlat", now()) {
            Some(ReminderCommand::Add { at, .. }) => assert_eq!(at, Local.with_ymd_and_hms(2026, 12, 23, 9, 30, 0).unwrap()),
            other => panic!("{other:?}"),
        }
        match parse("akşam saat 7'de ilacını hatırlat", now()) {
            Some(ReminderCommand::Add { at, .. }) => assert_eq!(at.format("%H:%M").to_string(), "19:00"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn list_and_assignments() {
        assert_eq!(parse("hatırlatıcılarımı göster", now()), Some(ReminderCommand::List));
        assert_eq!(parse("2. hatırlatıcıyı sil", now()), Some(ReminderCommand::Delete(2)));
        match parse("ödev ekle veri yapıları ödevi cuma", now()) {
            Some(ReminderCommand::AddAssignment { due: Some(d), title }) => {
                assert_eq!(d.weekday(), Weekday::Fri);
                assert_eq!(title, "veri yapıları ödevi");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(parse("hatırlatma nasıl kurulur", now()), None);
    }

    #[test]
    fn store_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Reminders::open(dir.path().join("r.json"));
        let t = now() + Duration::minutes(5);
        r.run(ReminderCommand::Add { at: t, title: "test".into() }, now()).unwrap();
        assert!(r.run(ReminderCommand::List, now()).unwrap().contains("test"));
        assert!(r.due(now()).is_empty());
        assert_eq!(r.due(t).len(), 1);
        let again = Reminders::open(dir.path().join("r.json"));
        assert_eq!(again.store.reminders.len(), 1);
    }
}
