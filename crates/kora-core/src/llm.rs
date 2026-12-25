//! Language model clients.
//!
//! * `Local`: the loopback-only llama.cpp server (OpenAI-compatible API),
//!   authenticated with a random local token. Works without internet.
//! * `Cloud`: an OpenAI-compatible or Anthropic endpoint, used only in online
//!   mode and only after every message passed the sensitive-data check.

/// Sampling temperature for every local and online answer.
pub const TEMPERATURE: f64 = 0.4;

use crate::config::{LocalModel, OnlineModel, Provider};
use crate::sensitive::contains_sensitive;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Message {
    pub role: String,
    pub content: Content,
}

/// Text, or text plus a screenshot (for live control).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Content {
    Text(String),
    Parts(Vec<Part>),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Part {
    Text(String),
    /// PNG/JPEG bytes as base64, with mime type.
    Image { mime: String, base64: String },
}

impl Message {
    pub fn system(t: impl Into<String>) -> Self {
        Self { role: "system".into(), content: Content::Text(t.into()) }
    }
    pub fn user(t: impl Into<String>) -> Self {
        Self { role: "user".into(), content: Content::Text(t.into()) }
    }
    pub fn assistant(t: impl Into<String>) -> Self {
        Self { role: "assistant".into(), content: Content::Text(t.into()) }
    }
    pub fn text(&self) -> String {
        match &self.content {
            Content::Text(t) => t.clone(),
            Content::Parts(parts) => parts.iter().filter_map(|p| if let Part::Text(t) = p { Some(t.as_str()) } else { None }).collect::<Vec<_>>().join("\n"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("Yerel yapay zekâ motoruna ulaşılamadı.")]
    Unavailable,
    #[error("Yerel motor kimlik doğrulaması hazır değil.")]
    Auth,
    #[error("Model boş yanıt döndürdü.")]
    Empty,
    #[error("Bulut isteği engellendi: mesajda hassas bilgi var (parola, anahtar, kimlik, kart, IBAN, e-posta...).")]
    SensitiveBlocked,
    #[error("Bulut anahtarı tanımlı değil ({0} ortam değişkeni).")]
    NoKey(String),
    #[error("Bulut servisi hata verdi: {0}")]
    Cloud(String),
    #[error("Bu uç noktaya izin yok.")]
    EndpointNotAllowed,
}

pub trait ChatModel: Send + Sync {
    /// Streams the answer piece by piece through `on_delta`, returns the full text.
    fn chat(&self, messages: &[Message], on_delta: &mut dyn FnMut(&str)) -> Result<String, LlmError>;
    fn label(&self) -> &'static str;
}

fn openai_messages(messages: &[Message]) -> Vec<Value> {
    messages
        .iter()
        .map(|m| match &m.content {
            Content::Text(t) => json!({ "role": m.role, "content": t }),
            Content::Parts(parts) => json!({
                "role": m.role,
                "content": parts.iter().map(|p| match p {
                    Part::Text(t) => json!({ "type": "text", "text": t }),
                    Part::Image { mime, base64 } => json!({ "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{base64}") } }),
                }).collect::<Vec<_>>()
            }),
        })
        .collect()
}

/// Reads an OpenAI-style server-sent-event stream.
fn read_openai_stream(reader: impl std::io::Read, on_delta: &mut dyn FnMut(&str)) -> Result<String, LlmError> {
    let mut full = String::new();
    for line in BufReader::new(reader).lines() {
        let line = line.map_err(|_| LlmError::Unavailable)?;
        let Some(data) = line.strip_prefix("data:") else { continue };
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        if let Ok(v) = serde_json::from_str::<Value>(data) {
            if let Some(piece) = v["choices"][0]["delta"]["content"].as_str() {
                full.push_str(piece);
                on_delta(piece);
            }
        }
    }
    Ok(full)
}

/// Removes a Qwen-style `<think>...</think>` block from the visible answer.
pub fn strip_thinking(text: &str) -> String {
    let mut out = text.to_string();
    while let Some(start) = out.find("<think>") {
        match out[start..].find("</think>") {
            Some(end) => out.replace_range(start..start + end + "</think>".len(), ""),
            None => out.truncate(start),
        }
    }
    out.trim().to_string()
}

pub struct Local {
    url: String,
    model: String,
    max_tokens: u32,
    token: String,
}

pub const LOCAL_ENDPOINT: &str = "http://127.0.0.1:49321";

impl Local {
    pub fn new(cfg: &LocalModel, root: &Path) -> Result<Self, LlmError> {
        let url = cfg.server_url.trim_end_matches('/').to_string();
        if url != LOCAL_ENDPOINT {
            return Err(LlmError::EndpointNotAllowed);
        }
        let token = std::fs::read_to_string(root.join(&cfg.token_file)).map_err(|_| LlmError::Auth)?.trim().to_string();
        if token.len() < 32 {
            return Err(LlmError::Auth);
        }
        Ok(Self { url, model: cfg.model_alias.clone(), max_tokens: cfg.max_output_tokens, token })
    }
}

impl ChatModel for Local {
    fn chat(&self, messages: &[Message], on_delta: &mut dyn FnMut(&str)) -> Result<String, LlmError> {
        let body = json!({
            "model": self.model,
            "messages": openai_messages(messages),
            "stream": true,
            "max_tokens": self.max_tokens,
            "temperature": TEMPERATURE,
        });
        let resp = ureq::post(&format!("{}/v1/chat/completions", self.url))
            .timeout(Duration::from_secs(180))
            .set("Authorization", &format!("Bearer {}", self.token))
            .send_json(body)
            .map_err(|_| LlmError::Unavailable)?;
        let full = read_openai_stream(resp.into_reader(), on_delta)?;
        let clean = strip_thinking(&full);
        if clean.is_empty() { Err(LlmError::Empty) } else { Ok(clean) }
    }
    fn label(&self) -> &'static str {
        "yerel"
    }
}

pub struct Cloud {
    cfg: OnlineModel,
    key: String,
}

impl Cloud {
    pub fn new(cfg: &OnlineModel) -> Result<Self, LlmError> {
        if !cfg.base_url.starts_with("https://") {
            return Err(LlmError::EndpointNotAllowed);
        }
        let key = std::env::var(&cfg.api_key_env).map_err(|_| LlmError::NoKey(cfg.api_key_env.clone()))?;
        Ok(Self { cfg: cfg.clone(), key })
    }
}

/// Every message bound for the cloud is checked; one hit blocks the request.
pub fn guard_egress(messages: &[Message]) -> Result<(), LlmError> {
    if messages.iter().any(|m| contains_sensitive(&m.text())) {
        Err(LlmError::SensitiveBlocked)
    } else {
        Ok(())
    }
}

impl ChatModel for Cloud {
    fn chat(&self, messages: &[Message], on_delta: &mut dyn FnMut(&str)) -> Result<String, LlmError> {
        guard_egress(messages)?;
        let base = self.cfg.base_url.trim_end_matches('/');
        match self.cfg.provider {
            Provider::OpenaiCompatible => {
                let body = json!({ "model": self.cfg.model, "messages": openai_messages(messages), "stream": true });
                let resp = ureq::post(&format!("{base}/chat/completions"))
                    .timeout(Duration::from_secs(120))
                    .set("Authorization", &format!("Bearer {}", self.key))
                    .send_json(body)
                    .map_err(|e| LlmError::Cloud(e.to_string()))?;
                let full = read_openai_stream(resp.into_reader(), on_delta)?;
                if full.trim().is_empty() { Err(LlmError::Empty) } else { Ok(full.trim().to_string()) }
            }
            Provider::Anthropic => {
                let system: String = messages.iter().filter(|m| m.role == "system").map(|m| m.text()).collect::<Vec<_>>().join("\n");
                let rest: Vec<Value> = messages
                    .iter()
                    .filter(|m| m.role != "system")
                    .map(|m| match &m.content {
                        Content::Text(t) => json!({ "role": m.role, "content": t }),
                        Content::Parts(parts) => json!({ "role": m.role, "content": parts.iter().map(|p| match p {
                            Part::Text(t) => json!({ "type": "text", "text": t }),
                            Part::Image { mime, base64 } => json!({ "type": "image", "source": { "type": "base64", "media_type": mime, "data": base64 } }),
                        }).collect::<Vec<_>>() }),
                    })
                    .collect();
                let body = json!({ "model": self.cfg.model, "max_tokens": 1024, "system": system, "messages": rest });
                let resp: Value = ureq::post(&format!("{base}/messages"))
                    .timeout(Duration::from_secs(120))
                    .set("x-api-key", &self.key)
                    .set("anthropic-version", "2023-06-01")
                    .send_json(body)
                    .map_err(|e| LlmError::Cloud(e.to_string()))?
                    .into_json()
                    .map_err(|e| LlmError::Cloud(e.to_string()))?;
                let text: String = resp["content"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect();
                if text.trim().is_empty() {
                    return Err(LlmError::Empty);
                }
                on_delta(&text);
                Ok(text.trim().to_string())
            }
        }
    }
    fn label(&self) -> &'static str {
        "bulut"
    }
}

/// Instant-answer web lookup for online mode (DuckDuckGo, no account needed).
pub fn web_search(query: &str) -> Result<String, LlmError> {
    if contains_sensitive(query) {
        return Err(LlmError::SensitiveBlocked);
    }
    let v: Value = ureq::get("https://api.duckduckgo.com/")
        .query("q", query)
        .query("format", "json")
        .query("no_html", "1")
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| LlmError::Cloud(e.to_string()))?
        .into_json()
        .map_err(|e| LlmError::Cloud(e.to_string()))?;
    let mut lines = vec![];
    if let Some(a) = v["AbstractText"].as_str().filter(|s| !s.is_empty()) {
        lines.push(format!("{a} ({})", v["AbstractURL"].as_str().unwrap_or("")));
    }
    for topic in v["RelatedTopics"].as_array().into_iter().flatten().take(5) {
        if let (Some(t), Some(u)) = (topic["Text"].as_str(), topic["FirstURL"].as_str()) {
            lines.push(format!("• {t} — {u}"));
        }
    }
    if lines.is_empty() {
        Ok(format!("\"{query}\" için hızlı sonuç bulunamadı."))
    } else {
        Ok(lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sse_stream() {
        let stream = "data: {\"choices\":[{\"delta\":{\"content\":\"Mer\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"haba\"}}]}\n\ndata: [DONE]\n";
        let mut seen = String::new();
        let full = read_openai_stream(stream.as_bytes(), &mut |d| seen.push_str(d)).unwrap();
        assert_eq!(full, "Merhaba");
        assert_eq!(seen, "Merhaba");
    }

    #[test]
    fn strips_think_blocks() {
        assert_eq!(strip_thinking("<think>plan</think>\nCevap"), "Cevap");
        assert_eq!(strip_thinking("Cevap<think>yarım"), "Cevap");
    }

    #[test]
    fn egress_guard_blocks_secrets() {
        assert!(guard_egress(&[Message::user("hava nasıl")]).is_ok());
        assert!(matches!(guard_egress(&[Message::user("şifrem: Kedi1234")]), Err(LlmError::SensitiveBlocked)));
    }

    #[test]
    fn local_endpoint_is_pinned() {
        let cfg = LocalModel {
            server_url: "http://192.168.1.5:49321".into(),
            model_alias: "x".into(),
            model_file: "x".into(),
            vision_model_file: None,
            context_length: 1,
            max_output_tokens: 1,
            gpu_layers: 0,
            token_file: "t".into(),
        };
        assert!(matches!(Local::new(&cfg, Path::new(".")), Err(LlmError::EndpointNotAllowed)));
    }
}
