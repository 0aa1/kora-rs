//! Turkish-aware text folding.
//!
//! Commands are matched on a folded form: lower-cased with Turkish rules
//! (`I` → `ı`, `İ` → `i`), Turkish letters mapped to ASCII, whitespace
//! collapsed and trailing sentence punctuation removed.

/// Folds one character. Returns the ASCII-ish lower form.
fn fold_char(ch: char) -> char {
    let lower = match ch {
        'I' => 'ı',
        'İ' => 'i',
        c => c.to_lowercase().next().unwrap_or(c),
    };
    match lower {
        'ç' => 'c',
        'ğ' => 'g',
        'ı' => 'i',
        'ö' => 'o',
        'ş' => 's',
        'ü' => 'u',
        'â' => 'a',
        'î' => 'i',
        'û' => 'u',
        '’' | '‘' => '\'',
        c => c,
    }
}

/// Folds a whole string without trimming.
pub fn fold(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

/// Collapses whitespace and strips trailing `.!?…`.
pub fn tidy(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '!' | '?' | '…'))
        .to_string()
}

/// Tidied original text together with its folded form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub original: String,
    pub folded: String,
}

pub fn prepare(text: &str) -> Prepared {
    let original = tidy(text);
    let folded = fold(&original);
    Prepared { original, folded }
}

/// Removes a leading call such as "KORA," or "hey KORA" from a command.
pub fn strip_call(text: &str, name: &str) -> String {
    let prepared = prepare(text);
    let name = fold(name.trim());
    if name.is_empty() {
        return prepared.original;
    }
    let mut rest = prepared.folded.as_str();
    let mut consumed = 0usize;
    for greeting in ["hey ", "selam ", "merhaba "] {
        if let Some(r) = rest.strip_prefix(greeting) {
            consumed += greeting.chars().count();
            rest = r;
            break;
        }
    }
    if let Some(after) = rest.strip_prefix(name.as_str()) {
        let sep: String = after
            .chars()
            .take_while(|c| c.is_whitespace() || ",.:;!?-".contains(*c))
            .collect();
        if !sep.is_empty() || after.is_empty() {
            consumed += name.chars().count() + sep.chars().count();
            return prepared.original.chars().skip(consumed).collect::<String>().trim().to_string();
        }
    }
    prepared.original
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_turkish_letters() {
        assert_eq!(fold("Bilgisayarı KİLİTLE"), "bilgisayari kilitle");
        assert_eq!(fold("Işık Göğüs Şüphe"), "isik gogus suphe");
    }

    #[test]
    fn prepare_trims_punctuation() {
        let p = prepare("  Sistem   durumu?! ");
        assert_eq!(p.original, "Sistem durumu");
        assert_eq!(p.folded, "sistem durumu");
    }

    #[test]
    fn strips_call() {
        assert_eq!(strip_call("KORA, bilgisayarı kilitle", "KORA"), "bilgisayarı kilitle");
        assert_eq!(strip_call("hey kora saat kaç", "KORA"), "saat kaç");
        assert_eq!(strip_call("Koray geldi mi", "KORA"), "Koray geldi mi");
    }
}
