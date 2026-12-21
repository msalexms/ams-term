use std::path::PathBuf;

use chrono::Utc;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::storage::unique_temp_path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeInfo {
    pub pid: u32,
    pub port: u16,
    pub token: Option<String>,
    pub started_at: String,
    pub version: String,
}

impl RuntimeInfo {
    pub fn new(port: u16, token: Option<String>) -> Self {
        Self {
            pid: std::process::id(),
            port,
            token,
            started_at: Utc::now().to_rfc3339(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}

pub fn runtime_file_path() -> Option<PathBuf> {
    if let Some(dir) = crate::storage::config_dir_override() {
        return Some(dir.join("runtime.json"));
    }
    ProjectDirs::from("com", "amstech", "ams-term")
        .map(|d| d.data_local_dir().join("runtime.json"))
}

pub fn write_runtime_info(info: &RuntimeInfo) -> anyhow::Result<PathBuf> {
    let Some(path) = runtime_file_path() else {
        anyhow::bail!("Could not resolve local app data directory");
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(info)?;
    let tmp = unique_temp_path(&path);
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

pub fn read_runtime_info() -> Option<RuntimeInfo> {
    let path = runtime_file_path()?;
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn remove_runtime_info() {
    if let Some(path) = runtime_file_path() {
        let _ = std::fs::remove_file(path);
    }
}
