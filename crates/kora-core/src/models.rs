//! Local models: which .gguf files are in `models/`, what their names say
//! about them (family, parameters, quantisation), and switching between them.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct ModelInfo {
    pub file: String,
    /// "Qwen3", "Gemma 4" …
    pub family: String,
    /// "4 milyar", "26 milyar (etkin 4 milyar)"; None when the name does not say.
    pub parameters: Option<String>,
    /// "Q4_K_M (4 bit)"; None when the name does not say.
    pub quantisation: Option<String>,
    pub size_bytes: u64,
}

/// Text models in `<assets>/models`: vision models and projector files are left out.
pub fn list(assets: &Path, vision_file: Option<&str>) -> Vec<ModelInfo> {
    let dir = assets.join("models");
    let mut out: Vec<ModelInfo> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            let is_text = lower.ends_with(".gguf") && !lower.contains("mmproj") && !lower.contains("-vl-") && Some(name.as_str()) != vision_file;
            // Half-downloaded files are skipped
            let size = e.metadata().ok()?.len();
            (is_text && size > 100_000_000).then(|| describe(&name, size))
        })
        .collect();
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

pub fn describe(file: &str, size_bytes: u64) -> ModelInfo {
    let stem = file.trim_end_matches(".gguf");
    let lower = stem.to_lowercase();
    let family = if lower.contains("gemma-4") || lower.contains("gemma4") {
        "Gemma 4".to_string()
    } else if lower.contains("gemma") {
        "Gemma".to_string()
    } else if lower.contains("qwen3") {
        "Qwen3".to_string()
    } else if lower.contains("qwen") {
        "Qwen".to_string()
    } else if lower.contains("gpt-oss") {
        "gpt-oss".to_string()
    } else if lower.contains("phi") {
        "Phi".to_string()
    } else if lower.contains("llama") {
        "Llama".to_string()
    } else {
        stem.split(['-', '_']).next().unwrap_or(stem).to_string()
    };

    let re_params = regex::Regex::new(r"(?i)(?:^|[-_])(\d+(?:\.\d+)?)b(?:-a(\d+(?:\.\d+)?)b)?(?:[-_]|$)").unwrap();
    let parameters = re_params.captures(stem).map(|c| {
        let total = format!("{} milyar", &c[1]);
        match c.get(2) {
            Some(active) => format!("{total} (etkin {} milyar)", active.as_str()),
            None => total,
        }
    });

    let re_quant = regex::Regex::new(r"(?i)(?:^|[-_.])((?:UD-)?(?:IQ\d_[A-Z]+|Q\d_K(?:_[SML])?|Q\d_\d|BF16|F16))(?:$|[-_.])").unwrap();
    let quantisation = re_quant.captures(stem).map(|c| {
        let q = c[1].to_uppercase();
        let bits = q.trim_start_matches("UD-").chars().find(|ch| ch.is_ascii_digit()).map(|d| d.to_string());
        match (q.contains("16"), bits) {
            (true, _) => format!("{q} (16 bit, sıkıştırılmamış)"),
            (false, Some(b)) => format!("{q} ({b} bit)"),
            _ => q,
        }
    });

    ModelInfo { file: file.to_string(), family, parameters, quantisation, size_bytes }
}

pub fn human_size(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1_000_000_000.0)
}

/// Saves the chosen model in config/runtime.json, keeping every other setting.
pub fn save_choice(root: &Path, file: &str) -> Result<PathBuf, String> {
    let path = root.join("config/runtime.json");
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    v.get_mut("local_model")
        .and_then(|m| m.as_object_mut())
        .ok_or("runtime.json içinde local_model yok")?
        .insert("model_file".into(), serde_json::Value::String(file.to_string()));
    let out = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, out).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_file_name_says() {
        let q = describe("Qwen3-4B-Q4_K_M.gguf", 2_497_280_256);
        assert_eq!((q.family.as_str(), q.parameters.as_deref(), q.quantisation.as_deref()), ("Qwen3", Some("4 milyar"), Some("Q4_K_M (4 bit)")));
        let g = describe("gemma-4-26B-A4B-it-Q4_K_M.gguf", 17_040_000_000);
        assert_eq!(g.family, "Gemma 4");
        assert_eq!(g.parameters.as_deref(), Some("26 milyar (etkin 4 milyar)"));
        assert_eq!(human_size(g.size_bytes), "17.0 GB");
        let o = describe("gpt-oss-20b-mxfp4.gguf", 1);
        assert_eq!((o.family.as_str(), o.parameters.as_deref(), o.quantisation), ("gpt-oss", Some("20 milyar"), None));
        assert_eq!(describe("x-IQ4_XS.gguf", 1).quantisation.as_deref(), Some("IQ4_XS (4 bit)"));
    }

    #[test]
    fn lists_text_models_and_switches() {
        let d = tempfile::tempdir().unwrap();
        let models = d.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        for (name, big) in [("Qwen3-4B-Q4_K_M.gguf", true), ("Qwen2.5-VL-3B-Instruct-Q4_K_M.gguf", true), ("mmproj-x.gguf", true), ("gemma-4-26B-A4B-it-Q4_K_M.gguf", false)] {
            let f = std::fs::File::create(models.join(name)).unwrap();
            f.set_len(if big { 200_000_000 } else { 1000 }).unwrap(); // seyrek dosya, yer kaplamaz
        }
        let l = list(d.path(), Some("Qwen2.5-VL-3B-Instruct-Q4_K_M.gguf"));
        assert_eq!(l.iter().map(|m| m.file.as_str()).collect::<Vec<_>>(), ["Qwen3-4B-Q4_K_M.gguf"], "görüntü modeli, projektör ve yarım inmiş dosya listede yok");

        std::fs::create_dir_all(d.path().join("config")).unwrap();
        std::fs::write(d.path().join("config/runtime.json"), r#"{"assistant_name":"KORA","local_model":{"model_file":"a.gguf","context_length":8192}}"#).unwrap();
        save_choice(d.path(), "gemma-4-26B-A4B-it-Q4_K_M.gguf").unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(d.path().join("config/runtime.json")).unwrap()).unwrap();
        assert_eq!(v["local_model"]["model_file"], "gemma-4-26B-A4B-it-Q4_K_M.gguf");
        assert_eq!(v["local_model"]["context_length"], 8192);
        assert_eq!(v["assistant_name"], "KORA");
    }
}

#[cfg(test)]
mod name_tests {
    #[test]
    fn bartowski_name() {
        let g = super::describe("google_gemma-4-26B-A4B-it-Q4_K_M.gguf", 1);
        assert_eq!((g.family.as_str(), g.parameters.as_deref(), g.quantisation.as_deref()), ("Gemma 4", Some("26 milyar (etkin 4 milyar)"), Some("Q4_K_M (4 bit)")));
    }
}
