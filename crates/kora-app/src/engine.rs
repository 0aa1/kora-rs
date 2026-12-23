//! Starts and stops the local llama.cpp server.
//!
//! Loopback only, a fresh random token for every start, the web UI and tool
//! endpoints off, and an environment scrubbed of secrets.

use kora_core::config::LocalModel;
use kora_core::policy::Policy;
use rand::RngCore;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub struct Engine {
    child: Option<Child>,
    token_path: PathBuf,
}

impl Engine {
    pub fn new(root: &Path, cfg: &LocalModel) -> Self {
        Self { child: None, token_path: root.join(&cfg.token_file) }
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.as_mut().map(|c| c.try_wait()), Some(Ok(None)))
    }

    /// Starts `bin/llama-server(.exe)` with `models/<model_file>`, both under `assets`.
    pub fn start(&mut self, assets: &Path, cfg: &LocalModel, policy: &Policy) -> Result<(), String> {
        if self.running() {
            return Ok(());
        }
        if policy.emergency_stopped() {
            return Err("Acil durdurma etkin; motor başlatılamaz.".into());
        }
        let exe = assets.join("bin").join(if cfg!(windows) { "llama-server.exe" } else { "llama-server" });
        let model = assets.join("models").join(&cfg.model_file);
        if !exe.exists() {
            return Err(format!("llama-server bulunamadı: {}", exe.display()));
        }
        if !model.exists() {
            return Err(format!("Model dosyası bulunamadı: {}", model.display()));
        }
        let mut bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut bytes);
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        if let Some(dir) = self.token_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&self.token_path, &token).map_err(|e| e.to_string())?;
        let port = cfg.server_url.rsplit(':').next().unwrap_or("49321").to_string();
        let mut cmd = Command::new(exe);
        cmd.env_clear()
            .envs(policy.sanitized_env(std::env::vars()))
            .args(["--host", "127.0.0.1", "--port", &port])
            .args(["--api-key", &token, "--alias", &cfg.model_alias, "--no-webui"])
            .args(["-m", &model.to_string_lossy()])
            .args(["-c", &cfg.context_length.to_string(), "-ngl", &cfg.gpu_layers.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        self.child = Some(cmd.spawn().map_err(|e| format!("Motor başlatılamadı: {e}"))?);
        Ok(())
    }

    /// Stops the engine and deletes the token, so nothing can talk to a stale server.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_file(&self.token_path);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}
