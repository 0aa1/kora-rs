//! Recognisable critical data is denied before any text leaves the computer.
//!
//! This is a conservative detector, not a universal DLP guarantee. It is used
//! on every cloud request and every public web query in online mode, and to
//! redact secrets from the local journal.

use regex::Regex;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid built-in regex")
}

/// Lower-case ASCII labels: strips diacritics, maps `ı` to `i`.
fn ascii_labels(value: &str) -> String {
    value
        .nfd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .map(|c| if c == 'ı' { 'i' } else { c })
        .collect::<String>()
        .to_lowercase()
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = [bytes[i + 1], bytes[i + 2]];
            if let Some(b) = std::str::from_utf8(&hex).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| value.to_string())
}

/// Decodes one layer of common text encodings (JSON `\uXXXX`, HTML entities, URL).
fn decode_layer(value: &str) -> String {
    static UNI: OnceLock<Regex> = OnceLock::new();
    static ENT: OnceLock<Regex> = OnceLock::new();
    let uni = UNI.get_or_init(|| re(r"\\u([0-9a-fA-F]{4})"));
    let ent = ENT.get_or_init(|| re(r"&#(?:[xX]([0-9a-fA-F]+)|(\d+));"));
    let mut next = value.replace("\\\\", "\\");
    next = uni
        .replace_all(&next, |c: &regex::Captures| {
            u32::from_str_radix(&c[1], 16).ok().and_then(char::from_u32).map(String::from).unwrap_or_default()
        })
        .into_owned();
    next = next.replace("\\\"", "\"").replace("\\'", "'").replace("\\/", "/");
    next = ent
        .replace_all(&next, |c: &regex::Captures| {
            let code = match (c.get(1), c.get(2)) {
                (Some(h), _) => u32::from_str_radix(h.as_str(), 16).ok(),
                (_, Some(d)) => d.as_str().parse().ok(),
                _ => None,
            };
            code.and_then(char::from_u32).map(String::from).unwrap_or_else(|| c[0].to_string())
        })
        .into_owned();
    percent_decode(&next).nfkc().collect()
}

fn variants(text: &str) -> Vec<String> {
    let mut found = vec![text.to_string()];
    let mut value = text.to_string();
    for _ in 0..4 {
        let next = decode_layer(&value);
        if next == value {
            break;
        }
        found.push(next.clone());
        value = next;
    }
    let plus: Vec<String> = found.iter().map(|v| v.replace('+', " ")).collect();
    found.extend(plus);
    found.sort();
    found.dedup();
    found
}

fn is_placeholder(value: &str) -> bool {
    static P: OnceLock<Regex> = OnceLock::new();
    let p = P.get_or_init(|| {
        re(r"(?i)^(?:null|undefined|none|redacted|\[redacted\]|\[gizli bilgi sansurlendi\]|\[sansurlendi\]|\*{3,}|\.{3,}|<(?:your[_-]?)?(?:api[_-]?)?(?:key|token|password|secret|parola|sifre|iban)>|(?:your|enter|insert)[_-](?:api[_-])?(?:key|token|password|secret)(?:[_-]here)?|change[_-]?me)$")
    });
    let clean = ascii_labels(value.trim());
    clean.is_empty() || p.is_match(&clean)
}

/// Extracts the scalar value right after `key=` / `key:`.
fn scalar_value(tail: &str) -> (String, bool) {
    let clean = tail.trim_start();
    let mut chars = clean.chars();
    match chars.next() {
        Some(q @ ('"' | '\'')) => {
            let body: String = chars.take_while(|c| *c != q).collect();
            (body, true)
        }
        Some('<') => (clean.split_inclusive('>').next().unwrap_or(clean).to_string(), false),
        Some('[') => (clean.split_inclusive(']').next().unwrap_or(clean).to_string(), false),
        Some(_) => (
            clean.chars().take_while(|c| !c.is_whitespace() && !",;<>}]".contains(*c)).collect(),
            false,
        ),
        None => (String::new(), false),
    }
}

fn credential_value(tail: &str, natural: bool) -> bool {
    static CALL: OnceLock<Regex> = OnceLock::new();
    static REF: OnceLock<Regex> = OnceLock::new();
    static WORD: OnceLock<Regex> = OnceLock::new();
    let call = CALL.get_or_init(|| re(r"(?i)^(?:[a-z_$][\w$]*\.)*[a-z_$][\w$]*\("));
    let reference = REF.get_or_init(|| re(r"(?i)^(?:process\.env\.|os\.environ(?:\.|\[)|config\.|settings\.|user\.)"));
    let word = WORD.get_or_init(|| re(r"(?i)^(?:nedir|ne|nasil|guvenli|guvensiz|yok|var|unut|degistir|olustur|gerekiyor|olmali)\b"));
    let (value, quoted) = scalar_value(tail);
    if is_placeholder(&value) {
        return false;
    }
    if !quoted && call.is_match(&value) && !value.contains(['"', '\'', '`']) {
        return false;
    }
    if !quoted && reference.is_match(&value) {
        return false;
    }
    if natural && word.is_match(&ascii_labels(&value)) {
        return false;
    }
    true
}

/// Turkish national ID checksum (T.C. Kimlik No).
pub fn valid_turkish_id(value: &str) -> bool {
    let digits: Vec<u32> = value.chars().filter(|c| !matches!(c, ' ' | '\t' | '-')).filter_map(|c| c.to_digit(10)).collect();
    let raw: String = value.chars().filter(|c| !matches!(c, ' ' | '\t' | '-')).collect();
    if raw.len() != 11 || digits.len() != 11 || digits[0] == 0 {
        return false;
    }
    let n = &digits;
    let odd = n[0] + n[2] + n[4] + n[6] + n[8];
    let even = n[1] + n[3] + n[5] + n[7];
    let tenth = ((odd as i64 * 7 - even as i64) % 10 + 10) % 10;
    tenth as u32 == n[9] && n[..10].iter().sum::<u32>() % 10 == n[10]
}

/// IBAN mod-97 checksum.
pub fn valid_iban(value: &str) -> bool {
    static SHAPE: OnceLock<Regex> = OnceLock::new();
    let shape = SHAPE.get_or_init(|| re(r"^[A-Z]{2}\d{2}[A-Z\d]{11,30}$"));
    let compact: String = value.chars().filter(|c| !matches!(c, ' ' | '\t' | '-')).collect::<String>().to_uppercase();
    if !shape.is_match(&compact) {
        return false;
    }
    let rotated = format!("{}{}", &compact[4..], &compact[..4]);
    let mut remainder: u64 = 0;
    for ch in rotated.chars() {
        let chunk = if ch.is_ascii_alphabetic() { (ch as u64 - 55).to_string() } else { ch.to_string() };
        for d in chunk.chars() {
            remainder = (remainder * 10 + d.to_digit(10).unwrap_or(0) as u64) % 97;
        }
    }
    remainder == 1
}

fn has_iban(value: &str) -> bool {
    static START: OnceLock<Regex> = OnceLock::new();
    let start = START.get_or_init(|| re(r"(?i)\b[A-Z]{2}[ \t-]?\d{2}"));
    for m in start.find_iter(value) {
        let rest: Vec<char> = value[m.start()..].chars().collect();
        let mut compact = String::new();
        for (i, ch) in rest.iter().enumerate() {
            if compact.len() >= 34 {
                break;
            }
            if ch.is_ascii_alphanumeric() {
                compact.push(*ch);
            } else if !matches!(ch, ' ' | '\t' | '-') {
                break;
            }
            let next_alnum = rest.get(i + 1).map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
            if compact.len() >= 15 && !next_alnum && valid_iban(&compact) {
                return true;
            }
        }
    }
    false
}

fn luhn(digits: &str) -> bool {
    let mut sum = 0;
    for (j, ch) in digits.chars().rev().enumerate() {
        let mut n = ch.to_digit(10).unwrap_or(0);
        if j % 2 == 1 {
            n *= 2;
            if n > 9 {
                n -= 9;
            }
        }
        sum += n;
    }
    sum % 10 == 0
}

struct Rules {
    assignment: Regex,
    natural: Regex,
    auth: Regex,
    bearer: Regex,
    cookie: Regex,
    url: Regex,
    tc: Regex,
    bank: Regex,
    pin: Regex,
    phone: Regex,
    private_key: Regex,
    vendor_token: Regex,
    jwt: Regex,
    tr_iban: Regex,
    email: Regex,
    eleven: Regex,
    card: Regex,
}

fn rules() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| Rules {
        assignment: re(r#"(?:^|[^\p{L}\p{N}])(?:[a-z\d]+[_-])*(?:api[ _-]?(?:key|anahtari?)(?:m|im|miz)?|access[ _-]?token|auth[ _-]?token|refresh[ _-]?token|client[ _-]?secret|token(?:im)?|session(?:[ _-]?(?:id|key|token))?|secret|password|passwd|pwd|parola(?:m|miz|niz)?|sifre(?:m|miz|niz)?)["']?\s*[:=]\s*"#),
        natural: re(r"\b(?:sifrem|parolam|api\s+anahtarim|erisim\s+anahtarim|tokenim)\s+(?:(?:su|bu|is)\s*[:=]?\s*)?"),
        auth: re(r#"\bauthorization["']?\s*[:=]\s*["']?\s*(?:bearer|basic)\s+"#),
        bearer: re(r"\bbearer\s+([a-z\d_.~+/=-]{12,})"),
        cookie: re(r#"\b(?:cookie|set-cookie)["']?\s*[:=]\s*"#),
        url: re(r#"(?i)\b(?:https?|postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|redis|amqps?|ftp)://([^\s<>"'/@]+)@"#),
        tc: re(r#"(?i)(?:t\.?c\.?\s*(?:kimlik)?(?:\s*(?:no|numarasi|numaram))?|kimlik\s*numarasi|ssn)["']?\s*[:=]?\s*["']?\d[\d -]{8,}"#),
        bank: re(r#"(?i)(?:banka\s*)?(?:hesap\s*(?:no(?:m)?|numarasi|numaram)|bank[ _-]?account(?:[ _-]?(?:no|number))?)["']?\s*[:=]?\s*["']?\d[\d -]{3,}"#),
        pin: re(r#"(?i)\b(?:cvv|cvc|(?:banka\s*|kart\s*|atm\s*)?pin|otp|dogrulama\s*kod(?:u|um))["']?\s*[:=]\s*["']?\d{3,8}\b"#),
        phone: re(r#"(?i)(?:telefon(?:um)?|phone|cep\s*(?:numarasi|no(?:m)?))["']?\s*[:=]?\s*["']?\+?\d[\d ()-]{8,}"#),
        private_key: re(r"-----BEGIN (?:[A-Z\d]+ )?PRIVATE KEY-----"),
        vendor_token: re(r"\b(?:sk-[A-Za-z\d_-]{12,}|gh[pousr]_[A-Za-z\d]{15,}|github_pat_[A-Za-z\d_]{20,}|glpat-[A-Za-z\d_-]{12,}|xox[baprs]-[A-Za-z\d-]{10,}|xapp-[A-Za-z\d-]{10,}|AIza[A-Za-z\d_-]{20,}|(?:AKIA|ASIA)[A-Z\d]{16}|ya29\.[A-Za-z\d_-]{12,}|GOCSPX-[A-Za-z\d_-]{12,})\b"),
        jwt: re(r"\beyJ[A-Za-z\d_-]{10,}\.[A-Za-z\d_-]{10,}\.[A-Za-z\d_-]{10,}\b"),
        tr_iban: re(r"(?i)\bTR\s*(?:\d[\s-]*){24}\b"),
        email: re(r"(?i)\b[A-Z\d._%+-]+@[A-Z\d.-]+\.[A-Z]{2,}\b"),
        eleven: re(r"(?:^|[^\d])((?:\d[ -]?){10}\d)(?:[^\d]|$)"),
        card: re(r"\b(?:\d[ -]?){12,18}\d\b"),
    })
}

fn has_critical_value(value: &str) -> bool {
    let r = rules();
    let labels = ascii_labels(value);
    for m in r.assignment.find_iter(&labels) {
        if credential_value(&labels[m.end()..], false) {
            return true;
        }
    }
    for m in r.natural.find_iter(&labels) {
        let tail = &labels[m.end()..];
        if tail.trim_start().starts_with([':', '=']) {
            continue;
        }
        if credential_value(tail, true) {
            return true;
        }
    }
    for m in r.auth.find_iter(&labels) {
        if credential_value(&labels[m.end()..], false) {
            return true;
        }
    }
    for c in r.bearer.captures_iter(&labels) {
        if !is_placeholder(&c[1]) {
            return true;
        }
    }
    for m in r.cookie.find_iter(&labels) {
        if credential_value(&labels[m.end()..], false) {
            return true;
        }
    }
    if r.url.is_match(value) {
        return true;
    }
    r.tc.is_match(&labels) || r.bank.is_match(&labels) || r.pin.is_match(&labels) || r.phone.is_match(&labels)
}

/// True when `text` contains a recognisable credential or critical personal identifier.
pub fn contains_sensitive(text: &str) -> bool {
    let r = rules();
    for value in variants(text) {
        if has_critical_value(&value)
            || r.private_key.is_match(&value)
            || r.vendor_token.is_match(&value)
            || r.jwt.is_match(&value)
            || r.tr_iban.is_match(&value)
            || has_iban(&value)
            || r.email.is_match(&value)
        {
            return true;
        }
        for c in r.eleven.captures_iter(&value) {
            if valid_turkish_id(&c[1]) {
                return true;
            }
        }
        for m in r.card.find_iter(&value) {
            let digits: String = m.as_str().chars().filter(|c| c.is_ascii_digit()).collect();
            if (13..=19).contains(&digits.len()) && luhn(&digits) {
                return true;
            }
        }
    }
    false
}

/// Replaces obvious secrets for the local journal.
pub fn redact(text: &str) -> String {
    static RULES: OnceLock<Vec<Regex>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        vec![
            re(r"(?i)\b(?:api[_ -]?key|token|secret|password|parola|şifre)\s*[:=]\s*\S+"),
            re(r"\b(?:sk|pk|ghp|github_pat)_[A-Za-z0-9_-]{12,}\b"),
            re(r"(?i)\bTR\d{24}\b"),
            re(r"(?:^|[^\d])(?:\d[ -]?){12,18}\d"),
        ]
    });
    let mut out = text.to_string();
    for rule in rules {
        out = rule.replace_all(&out, "[GİZLİ BİLGİ SANSÜRLENDİ]").into_owned();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_credentials() {
        assert!(contains_sensitive("api_key = abc123def456"));
        assert!(contains_sensitive("şifrem 12345678"));
        assert!(contains_sensitive("Authorization: Bearer abcdefghijklmnop"));
        assert!(contains_sensitive("token: ghp_abcdefghijklmnopqrstu"));
        assert!(contains_sensitive("postgres://user:pass@db.local/app"));
        assert!(contains_sensitive("-----BEGIN RSA PRIVATE KEY-----"));
    }

    #[test]
    fn allows_placeholders_and_questions() {
        assert!(!contains_sensitive("api_key = <your-api-key>"));
        assert!(!contains_sensitive("password: changeme"));
        assert!(!contains_sensitive("şifrem nedir diye sordu"));
        assert!(!contains_sensitive("token = process.env.TOKEN"));
        assert!(!contains_sensitive("Python resmi dokümantasyonu"));
    }

    #[test]
    fn blocks_identifiers() {
        assert!(valid_turkish_id("10000000146"));
        assert!(contains_sensitive("kimliğim 10000000146"));
        assert!(contains_sensitive("TR33 0006 1005 1978 6457 8413 26"));
        assert!(contains_sensitive("kart 4111 1111 1111 1111"));
        assert!(contains_sensitive("mail: ali@example.com"));
        assert!(!contains_sensitive("telefonu 3 kere çaldı"));
    }

    #[test]
    fn decodes_encoded_secrets() {
        assert!(contains_sensitive("api%5Fkey%3Dabc123def456"));
    }

    #[test]
    fn redacts_journal() {
        let r = redact("password: hunter22 ve sk_abcdefghijklmnop");
        assert!(!r.contains("hunter22"));
        assert!(!r.contains("sk_abcdefghijklmnop"));
    }
}
