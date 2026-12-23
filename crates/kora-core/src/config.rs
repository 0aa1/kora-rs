//! Runtime configuration (config/runtime.json).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Connectivity {
    /// Nothing leaves the computer. The default.
    #[default]
    Offline,
    /// Cloud model and web search are allowed, after the sensitive-data check.
    Online,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalModel {
    pub server_url: String,
    pub model_alias: String,
    pub model_file: String,
    #[serde(default)]
    pub vision_model_file: Option<String>,
    pub context_length: u32,
    pub max_output_tokens: u32,
    pub gpu_layers: u32,
    pub token_file: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    OpenaiCompatible,
    Anthropic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineModel {
    pub provider: Provider,
    pub base_url: String,
    pub model: String,
    /// Name of the environment variable holding the key. The key itself is never stored in config.
    pub api_key_env: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Speech {
    pub wake_word: String,
    #[serde(default)]
    pub wake_word_aliases: Vec<String>,
    pub languages: Vec<String>,
    pub store_audio: bool,
    pub store_transcripts: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Runtime {
    pub assistant_name: String,
    pub default_mode: String,
    pub available_modes: Vec<String>,
    #[serde(default)]
    pub connectivity: Connectivity,
    pub local_model: LocalModel,
    pub online_model: OnlineModel,
    pub speech: Speech,
    /// Folded app name → (executable, label). Only these can be opened.
    pub apps: BTreeMap<String, (String, String)>,
}

impl Runtime {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("ayar dosyası okunamadı: {0}")]
    Io(#[from] std::io::Error),
    #[error("ayar dosyası geçersiz: {0}")]
    Parse(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_runtime_parses() {
        let r: super::Runtime = serde_json::from_str(include_str!("../../../config/runtime.json")).unwrap();
        assert_eq!(r.connectivity, super::Connectivity::Offline);
        assert!(r.apps.contains_key("not defteri"));
    }
}
