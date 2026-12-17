//! Daily automatic backup of the user's settings and sessions.
//!
//! One folder per day under `<config>/backups/`; the newest [`KEEP`] are kept. Cheap enough to run
//! on every start (it does nothing when today's backup already exists).

use std::path::{Path, PathBuf};

/// Files worth keeping safe.
const FILES: [&str; 4] = ["sessions.toml", "settings.toml", "snippets.toml", "known_hosts.toml"];

/// How many daily backups to keep.
pub const KEEP: usize = 7;

/// Copies the config files into `<config>/backups/<day>` unless that folder exists, then prunes old
/// ones. Returns the folder when a new backup was made.
pub fn backup_config(config: &Path, day: &str, keep: usize) -> std::io::Result<Option<PathBuf>> {
    let root = config.join("backups");
    let target = root.join(day);
    if target.exists() {
        return Ok(None);
    }
    let present: Vec<&str> = FILES.iter().copied().filter(|f| config.join(f).is_file()).collect();
    if present.is_empty() {
        return Ok(None);
    }
    let tmp = root.join(format!("{day}.tmp"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    for f in present {
        if f == "settings.toml" {
            // Never back up the agent token in plaintext; blank it while leaving the live
            // `settings.toml` untouched.
            let text = std::fs::read_to_string(config.join(f))?;
            std::fs::write(tmp.join(f), redact_agent_token(&text))?;
        } else {
            std::fs::copy(config.join(f), tmp.join(f))?;
        }
    }
    std::fs::rename(&tmp, &target)?;
    prune(&root, keep);
    Ok(Some(target))
}

/// Blanks the `agent_token` value so a backup never stores the secret in plaintext. Other
/// settings are preserved byte-for-byte (the live `settings.toml` is left untouched). A TOML
/// string value is always on a single line, so a line-based rewrite is safe.
fn redact_agent_token(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        let trimmed = content.trim_start();
        let is_agent_token = trimmed
            .strip_prefix("agent_token")
            .is_some_and(|rest| rest.trim_start().starts_with('='));
        if is_agent_token {
            let indent = &content[..content.len() - trimmed.len()];
            let ending = &line[content.len()..];
            out.push_str(indent);
            out.push_str("agent_token = \"\"");
            out.push_str(ending);
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Deletes all but the newest `keep` dated folders (names sort chronologically as `YYYY-MM-DD`).
fn prune(root: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    let mut dirs: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.ends_with(".tmp"))
        .collect();
    dirs.sort();
    while dirs.len() > keep {
        let old = dirs.remove(0);
        let _ = std::fs::remove_dir_all(root.join(old));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ams-backup-{tag}-{}", crate::storage::short_id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn makes_one_backup_per_day_and_keeps_the_newest() {
        let cfg = scratch("a");
        std::fs::write(cfg.join("sessions.toml"), "x=1").unwrap();
        std::fs::write(cfg.join("settings.toml"), "y=2").unwrap();
        let first = backup_config(&cfg, "2026-12-01", 3).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(first.join("sessions.toml")).unwrap(), "x=1");
        assert!(!first.join("snippets.toml").exists());
        // Same day again: nothing to do.
        assert!(backup_config(&cfg, "2026-12-01", 3).unwrap().is_none());
        for d in ["2026-12-02", "2026-12-03", "2026-12-04"] {
            backup_config(&cfg, d, 3).unwrap().unwrap();
        }
        let root = cfg.join("backups");
        let mut names: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["2026-12-02", "2026-12-03", "2026-12-04"]);
        let _ = std::fs::remove_dir_all(cfg);
    }

    #[test]
    fn nothing_to_back_up_on_a_fresh_install() {
        let cfg = scratch("b");
        assert!(backup_config(&cfg, "2026-12-01", 3).unwrap().is_none());
        assert!(!cfg.join("backups").exists());
        let _ = std::fs::remove_dir_all(cfg);
    }

    #[test]
    fn backup_redacts_agent_token_but_leaves_live_settings() {
        let cfg = scratch("c");
        let live = cfg.join("settings.toml");
        std::fs::write(
            &live,
            "theme = \"MonoIce\"\nagent_token = \"super-secret\"\nfont_size = 14.0\n",
        )
        .unwrap();

        let made = backup_config(&cfg, "2026-12-01", 3).unwrap().unwrap();
        let backed = std::fs::read_to_string(made.join("settings.toml")).unwrap();
        assert!(
            !backed.contains("super-secret"),
            "backup must not contain the token: {backed}"
        );
        assert!(backed.contains("agent_token"), "key should remain: {backed}");
        assert!(
            std::fs::read_to_string(&live).unwrap().contains("super-secret"),
            "live settings.toml must stay untouched"
        );
        let _ = std::fs::remove_dir_all(cfg);
    }
}
