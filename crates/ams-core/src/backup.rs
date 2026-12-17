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
        std::fs::copy(config.join(f), tmp.join(f))?;
    }
    std::fs::rename(&tmp, &target)?;
    prune(&root, keep);
    Ok(Some(target))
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
}
