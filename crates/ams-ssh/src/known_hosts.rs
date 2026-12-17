//! Trust-on-first-use host key verification backed by `known_hosts.toml`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ams_core::storage::known_hosts_file_path;
use russh::keys::{HashAlg, PublicKey};

/// Stores trusted SSH host keys as a TOML map of `"host:port"` to an OpenSSH
/// public key string (or its SHA-256 fingerprint).
#[derive(Debug, Clone)]
pub struct KnownHostsStore {
    path: Option<PathBuf>,
    entries: BTreeMap<String, String>,
}

impl KnownHostsStore {
    /// Loads the store from the application's default `known_hosts.toml` path.
    pub fn load_default() -> Self {
        match known_hosts_file_path() {
            Some(path) => Self::load_from_path(path),
            None => {
                tracing::warn!(
                    "Could not resolve known_hosts.toml path; SSH host keys will not be persisted"
                );
                Self::in_memory()
            }
        }
    }

    /// Loads the store from an explicit TOML file path. Missing files are
    /// treated as an empty store.
    pub fn load_from_path(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let entries = match Self::read_entries(&path) {
            Ok(entries) => entries,
            Err(err) => {
                tracing::warn!("Failed to read known hosts file {}: {err}", path.display());
                BTreeMap::new()
            }
        };
        Self {
            path: Some(path),
            entries,
        }
    }

    /// Creates a store that is not persisted to disk.
    pub fn in_memory() -> Self {
        Self {
            path: None,
            entries: BTreeMap::new(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn entries(&self) -> &BTreeMap<String, String> {
        &self.entries
    }

    /// Trusted servers for display: `("host:port", "ssh-ed25519", "SHA256:…")`.
    pub fn list(&self) -> Vec<(String, String, String)> {
        self.entries
            .iter()
            .map(|(id, stored)| match PublicKey::from_openssh(stored.trim()) {
                Ok(key) => (id.clone(), key.algorithm().to_string(), key.fingerprint(HashAlg::Sha256).to_string()),
                Err(_) => (id.clone(), String::new(), stored.trim().to_string()),
            })
            .collect()
    }

    /// Forgets a trusted server: the next connection trusts whatever key it then presents.
    pub fn forget(&mut self, id: &str) -> anyhow::Result<bool> {
        self.reload();
        let had = self.entries.remove(id).is_some();
        if had {
            self.save()?;
        }
        Ok(had)
    }

    /// Verifies `key` against the stored key for `host:port`.
    ///
    /// - Unknown hosts are accepted and persisted (TOFU).
    /// - Matching keys are accepted.
    /// - Mismatched keys are rejected with an error unless `strict` is `false`,
    ///   in which case the mismatch is logged as a warning and allowed.
    pub fn verify_host_key(
        &mut self,
        host: &str,
        port: u16,
        key: &PublicKey,
        strict: bool,
    ) -> anyhow::Result<()> {
        self.reload();

        let key_id = host_key_id(host, port);
        let presented = format_public_key_line(key);
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();

        match self.entries.get(&key_id).cloned() {
            None => {
                tracing::info!(
                    "Accepting new SSH host key for {key_id} ({fingerprint}) [trust on first use]"
                );
                self.entries.insert(key_id.clone(), presented);
                if let Err(err) = self.save() {
                    tracing::warn!("Failed to persist SSH host key for {key_id}: {err}");
                }
                Ok(())
            }
            Some(existing) => {
                if stored_key_matches(&existing, &presented, &fingerprint) {
                    Ok(())
                } else if strict {
                    let stored_desc = describe_stored_key(&existing);
                    let location = self
                        .path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "known_hosts.toml".to_string());
                    anyhow::bail!(
                        "Host key verification failed for {key_id}: server key mismatch \
                         (possible man-in-the-middle attack). Expected {stored_desc}, but the \
                         server presented {presented} ({fingerprint}). If the host key changed \
                         legitimately, remove the \"{key_id}\" entry from {location} and \
                         reconnect, or disable strict host key checking."
                    )
                } else {
                    tracing::warn!(
                        "SSH host key mismatch for {key_id}: expected {}, server presented \
                         {presented} ({fingerprint}). Allowing the connection because \
                         strict_host_key is disabled.",
                        describe_stored_key(&existing)
                    );
                    Ok(())
                }
            }
        }
    }

    fn reload(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        match Self::read_entries(path) {
            Ok(entries) => self.entries = entries,
            Err(err) => {
                tracing::warn!(
                    "Failed to reload known hosts file {}: {err}",
                    path.display()
                );
            }
        }
    }

    fn read_entries(path: &Path) -> anyhow::Result<BTreeMap<String, String>> {
        if !path.exists() {
            return Ok(BTreeMap::new());
        }
        let text = std::fs::read_to_string(path)?;
        if text.trim().is_empty() {
            return Ok(BTreeMap::new());
        }
        let entries = toml::from_str(&text)?;
        Ok(entries)
    }

    fn save(&self) -> anyhow::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(&self.entries)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

fn host_key_id(host: &str, port: u16) -> String {
    format!("{}:{port}", host.trim().to_ascii_lowercase())
}

fn normalize_key_line(raw: &str) -> String {
    let mut parts = raw.split_whitespace();
    match (parts.next(), parts.next()) {
        (Some(algorithm), Some(base64)) => format!("{algorithm} {base64}"),
        _ => raw.trim().to_string(),
    }
}

fn format_public_key_line(key: &PublicKey) -> String {
    match key.to_openssh() {
        Ok(open_ssh) => normalize_key_line(&open_ssh),
        Err(err) => {
            tracing::debug!("Falling back to fingerprint for host key encoding: {err}");
            key.fingerprint(HashAlg::Sha256).to_string()
        }
    }
}

fn stored_key_matches(stored: &str, presented: &str, fingerprint: &str) -> bool {
    let stored = stored.trim();
    stored == presented || stored == fingerprint || normalize_key_line(stored) == presented
}

fn describe_stored_key(stored: &str) -> String {
    let stored = stored.trim();
    match PublicKey::from_openssh(stored) {
        Ok(key) => format!(
            "{} ({})",
            key.fingerprint(HashAlg::Sha256),
            normalize_key_line(stored)
        ),
        Err(_) => stored.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir =
            std::env::temp_dir().join(format!("ams_ssh_{tag}_{}_{}", std::process::id(), nanos));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn trusted_servers_can_be_listed_and_forgotten() {
        let dir = unique_temp_dir("known_hosts_forget");
        let path = dir.join("known_hosts.toml");
        let key = PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILagOJFgwaMNhBWQINinKOXmqS4Gh5NgxgriXwdOoINJ",
        )
        .expect("parse key");
        let mut store = KnownHostsStore::load_from_path(&path);
        store.verify_host_key("a.example", 22, &key, true).unwrap();
        store.verify_host_key("b.example", 2222, &key, true).unwrap();
        let list = store.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].0, "a.example:22");
        assert!(list[0].2.starts_with("SHA256:"), "{:?}", list[0]);
        assert!(store.forget("a.example:22").unwrap());
        assert!(!store.forget("a.example:22").unwrap(), "second time there is nothing to forget");
        let again = KnownHostsStore::load_from_path(&path);
        assert_eq!(again.list().len(), 1, "the removal is on disk");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn known_hosts_tofu_accepts_new_and_rejects_mismatch() {
        let dir = unique_temp_dir("known_hosts");
        let path = dir.join("known_hosts.toml");

        let key_a = PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILagOJFgwaMNhBWQINinKOXmqS4Gh5NgxgriXwdOoINJ",
        )
        .expect("parse first ed25519 key");
        let key_b = PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK2pr+Bfus1hvPof4Wb/plZCzSbqadHH0u+/f4ODtKnE",
        )
        .expect("parse second ed25519 key");
        assert_ne!(
            format_public_key_line(&key_a),
            format_public_key_line(&key_b)
        );

        let mut store = KnownHostsStore::load_from_path(&path);
        assert!(!path.exists());

        // Unknown host is accepted and persisted (TOFU).
        store
            .verify_host_key("example.com", 2222, &key_a, true)
            .expect("accept unknown host");
        assert!(path.exists(), "known_hosts.toml should be created");
        let persisted = std::fs::read_to_string(&path).expect("read known_hosts.toml");
        assert!(persisted.contains("example.com:2222"), "file: {persisted}");
        assert!(persisted.contains("ssh-ed25519"), "file: {persisted}");

        // Matching key is accepted after reloading from disk.
        let mut reloaded = KnownHostsStore::load_from_path(&path);
        assert_eq!(
            reloaded.entries().get("example.com:2222"),
            Some(&format_public_key_line(&key_a))
        );
        reloaded
            .verify_host_key("example.com", 2222, &key_a, true)
            .expect("accept matching key");

        // A different key for the same host:port is rejected with a clear message.
        let err = reloaded
            .verify_host_key("example.com", 2222, &key_b, true)
            .expect_err("mismatch must be rejected");
        let err_text = err.to_string();
        assert!(
            err_text.contains("Host key verification failed"),
            "error: {err_text}"
        );
        assert!(err_text.contains("example.com:2222"), "error: {err_text}");
        assert!(
            err_text.to_lowercase().contains("mismatch"),
            "error: {err_text}"
        );
        assert!(err_text.contains("man-in-the-middle"), "error: {err_text}");

        // Same key on a different host/port is a new TOFU entry.
        reloaded
            .verify_host_key("other.example.com", 22, &key_b, true)
            .expect("accept unknown host key");
        assert!(reloaded.entries().contains_key("other.example.com:22"));
        assert!(reloaded.entries().contains_key("example.com:2222"));

        // Non-strict mode allows the mismatch without overwriting the stored key.
        reloaded
            .verify_host_key("example.com", 2222, &key_b, false)
            .expect("non-strict accepts mismatch");
        assert_eq!(
            reloaded.entries().get("example.com:2222"),
            Some(&format_public_key_line(&key_a))
        );
        // Strict mode still rejects afterwards.
        assert!(
            reloaded
                .verify_host_key("example.com", 2222, &key_b, true)
                .is_err()
        );

        // Hostnames are normalized case-insensitively.
        reloaded
            .verify_host_key("EXAMPLE.COM", 2222, &key_a, true)
            .expect("case-insensitive host lookup");

        let _ = std::fs::remove_dir_all(dir);
    }
}
