//! Language detection for Turkish, Arabic and English replies.

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Lang {
    Tr,
    Ar,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Tr => "tr",
            Lang::Ar => "ar",
            Lang::En => "en",
        }
    }
    /// Instruction appended to the system prompt.
    pub fn reply_rule(self) -> &'static str {
        match self {
            Lang::Tr => "Kullanıcı Türkçe yazdı; Türkçe cevap ver.",
            Lang::Ar => "The user wrote in Arabic; answer in Arabic (العربية الفصحى المبسطة).",
            Lang::En => "The user wrote in English; answer in English.",
        }
    }
}

const TR_WORDS: &[&str] = &[
    "ve", "bir", "bu", "ne", "nasıl", "nasil", "için", "icin", "mi", "mı", "mu", "mü", "bana", "benim", "değil", "degil",
    "var", "yok", "saat", "kaç", "kac", "merhaba", "lütfen", "lutfen", "neden", "nedir", "şu", "su", "ile", "gibi",
];
const EN_WORDS: &[&str] = &[
    "the", "and", "what", "how", "is", "are", "you", "please", "can", "my", "me", "why", "who", "when", "this", "that", "hello", "open",
];

pub fn detect(text: &str) -> Lang {
    let arabic = text.chars().filter(|c| ('\u{0600}'..='\u{06FF}').contains(c) || ('\u{0750}'..='\u{077F}').contains(c)).count();
    let letters = text.chars().filter(|c| c.is_alphabetic()).count().max(1);
    if arabic * 3 >= letters {
        return Lang::Ar;
    }
    if text.chars().any(|c| "çğıöşüÇĞİÖŞÜ".contains(c)) {
        return Lang::Tr;
    }
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let tr = words.iter().filter(|w| TR_WORDS.contains(w)).count();
    let en = words.iter().filter(|w| EN_WORDS.contains(w)).count();
    if en > tr { Lang::En } else { Lang::Tr }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_three_languages() {
        assert_eq!(detect("Bugün hava nasıl?"), Lang::Tr);
        assert_eq!(detect("saat kac"), Lang::Tr);
        assert_eq!(detect("What is the weather like?"), Lang::En);
        assert_eq!(detect("كيف حالك اليوم؟"), Lang::Ar);
    }
}
