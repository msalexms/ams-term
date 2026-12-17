//! Persistent command snippets / macros store backed by `snippets.toml`.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::storage::{snippets_file_path, unique_temp_path};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSnippet {
    pub id: String,
    pub name: String,
    pub category: String,
    pub command: String,
    pub send_enter: bool,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SnippetStore {
    #[serde(default)]
    pub snippets: Vec<SavedSnippet>,
}

impl SnippetStore {
    /// Ten practical default snippets across `System`, `Docker`, `Network`, and `Git`.
    pub fn default_seeded() -> Self {
        let snippet = |id: &str,
                       name: &str,
                       category: &str,
                       command: &str,
                       send_enter: bool,
                       description: &str| SavedSnippet {
            id: id.to_string(),
            name: name.to_string(),
            category: category.to_string(),
            command: command.to_string(),
            send_enter,
            description: description.to_string(),
        };

        Self {
            snippets: vec![
                snippet(
                    "default-system-info",
                    "System Info",
                    "System",
                    "uname -a && uptime",
                    true,
                    "Show kernel, hostname, and how long the server has been up.",
                ),
                snippet(
                    "default-disk-usage",
                    "Disk Usage",
                    "System",
                    "df -h",
                    true,
                    "Show mounted filesystems and free disk space.",
                ),
                snippet(
                    "default-top-processes",
                    "Top Processes",
                    "System",
                    "ps aux --sort=-%cpu | head -n 15",
                    true,
                    "List the top 15 processes by CPU usage.",
                ),
                snippet(
                    "default-listening-ports",
                    "Listening Ports",
                    "Network",
                    "ss -tulpn || netstat -tulpn",
                    true,
                    "Show TCP/UDP sockets listening with owning processes.",
                ),
                snippet(
                    "default-ip-addresses",
                    "Public & Local IP",
                    "Network",
                    "ip -brief a",
                    true,
                    "Show local network interfaces and their addresses.",
                ),
                snippet(
                    "default-docker-ps",
                    "Docker PS",
                    "Docker",
                    "docker ps --format \"table {{.Names}}\\t{{.Status}}\\t{{.Ports}}\"",
                    true,
                    "List running containers with status and published ports.",
                ),
                snippet(
                    "default-docker-logs-tail",
                    "Docker Logs Tail",
                    "Docker",
                    "docker logs --tail 100 -f ",
                    false,
                    "Follow the last 100 log lines of a container (type the name first).",
                ),
                snippet(
                    "default-git-status-log",
                    "Git Status & Log",
                    "Git",
                    "git status -sb && git log -n 5 --oneline",
                    true,
                    "Show short branch status and the five most recent commits.",
                ),
                snippet(
                    "default-tail-syslog",
                    "Tail Syslog",
                    "System",
                    "sudo tail -n 50 -f /var/log/syslog || journalctl -n 50 -f",
                    true,
                    "Follow the last 50 system log lines.",
                ),
                snippet(
                    "default-large-files",
                    "Large Files",
                    "System",
                    "du -xh --max-depth=2 . | sort -hr | head -n 20",
                    true,
                    "Find the largest directories under the current path.",
                ),
            ],
        }
    }

    pub fn load_default() -> Self {
        let Some(path) = snippets_file_path() else {
            return Self::default_seeded();
        };
        Self::load_from_path(&path).unwrap_or_else(|_| Self::default_seeded())
    }

    pub fn save_default(&self) -> anyhow::Result<()> {
        let Some(path) = snippets_file_path() else {
            anyhow::bail!("Could not resolve configuration directory");
        };
        self.save_to_path(&path)
    }

    /// Loads a snippet store from `path`. Returns the seeded defaults when the file does not
    /// exist yet.
    pub fn load_from_path(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            return Ok(Self::default_seeded());
        }
        let text = std::fs::read_to_string(path)?;
        let store = toml::from_str(&text)?;
        Ok(store)
    }

    pub fn save_to_path(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = unique_temp_path(path);
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn upsert(&mut self, snippet: SavedSnippet) {
        if let Some(existing) = self.snippets.iter_mut().find(|s| s.id == snippet.id) {
            *existing = snippet;
        } else {
            self.snippets.push(snippet);
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.snippets.len();
        self.snippets.retain(|s| s.id != id);
        self.snippets.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn default_seeded_has_expected_snippets() {
        let store = SnippetStore::default_seeded();
        assert_eq!(store.snippets.len(), 10);

        let categories: HashSet<&str> = store
            .snippets
            .iter()
            .map(|s| s.category.as_str())
            .collect();
        for expected in ["System", "Docker", "Network", "Git"] {
            assert!(categories.contains(expected), "missing category {expected}");
        }

        let ids: HashSet<&str> = store.snippets.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids.len(), store.snippets.len(), "ids must be unique");

        let docker_logs = store
            .snippets
            .iter()
            .find(|s| s.name == "Docker Logs Tail")
            .expect("Docker Logs Tail snippet");
        assert_eq!(docker_logs.command, "docker logs --tail 100 -f ");
        assert!(!docker_logs.send_enter);

        let sysinfo = store
            .snippets
            .iter()
            .find(|s| s.name == "System Info")
            .expect("System Info snippet");
        assert_eq!(sysinfo.command, "uname -a && uptime");
        assert!(sysinfo.send_enter);
    }

    #[test]
    fn load_from_missing_path_returns_seeded_defaults() {
        let dir = std::env::temp_dir().join(format!(
            "ams_core_snippets_missing_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let path = dir.join("snippets.toml");
        let loaded = SnippetStore::load_from_path(&path).unwrap();
        assert_eq!(loaded.snippets.len(), 10);
        assert_eq!(loaded.snippets[0].name, "System Info");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn snippet_store_toml_roundtrip_and_mutations() {
        let dir = std::env::temp_dir().join(format!(
            "ams_core_snippets_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let path = dir.join("snippets.toml");

        let mut store = SnippetStore::default_seeded();
        let custom = SavedSnippet {
            id: "custom-1".to_string(),
            name: "Restart Nginx".to_string(),
            category: "System".to_string(),
            command: "sudo systemctl restart nginx".to_string(),
            send_enter: true,
            description: "Restarts the nginx service.".to_string(),
        };
        store.upsert(custom.clone());
        assert_eq!(store.snippets.len(), 11);

        // Upserting an existing id replaces rather than appends.
        let mut updated = custom.clone();
        updated.command = "sudo systemctl reload nginx".to_string();
        store.upsert(updated);
        assert_eq!(store.snippets.len(), 11);

        store.save_to_path(&path).unwrap();
        let loaded = SnippetStore::load_from_path(&path).unwrap();
        assert_eq!(loaded.snippets.len(), 11);
        let found = loaded
            .snippets
            .iter()
            .find(|s| s.id == "custom-1")
            .expect("custom snippet");
        assert_eq!(found.command, "sudo systemctl reload nginx");
        assert_eq!(found.description, "Restarts the nginx service.");
        assert!(found.send_enter);

        let mut loaded = loaded;
        assert!(loaded.remove("default-disk-usage"));
        assert!(!loaded.remove("does-not-exist"));
        assert_eq!(loaded.snippets.len(), 10);

        let _ = std::fs::remove_dir_all(dir);
    }
}
