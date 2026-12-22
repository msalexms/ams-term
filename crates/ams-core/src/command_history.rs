//! Commands the user typed, to suggest them again. A text file next to the settings, one
//! `place<TAB>command` per line, oldest first.

use std::io::Write;
use std::path::PathBuf;

use crate::session::{SessionKind, ShellType};

const MAX_ENTRIES: usize = 5000;

#[derive(Default)]
pub struct CommandHistory {
    /// `(place, command)`, the last used at the end and none repeated.
    entries: Vec<(String, String)>,
    path: Option<PathBuf>,
}

/// Where a command was typed: the kind of shell and the machine, as `family:name`. A command
/// from another place is only suggested within the family, whose shells speak the same language.
pub fn place_of(kind: &SessionKind) -> String {
    match kind {
        SessionKind::Ssh { host, username, .. } => format!("posix:{username}@{host}"),
        SessionKind::Local { shell: ShellType::PowerShell | ShellType::Pwsh, .. } => "powershell:local".into(),
        SessionKind::Local { shell: ShellType::Cmd, .. } => "cmd:local".into(),
        SessionKind::Local { shell, .. } => format!("posix:{shell:?}"),
    }
}

/// Commands that may carry a password or a key. The shells leave out much the same.
fn may_hold_a_secret(command: &str) -> bool {
    let c = command.to_ascii_lowercase();
    const WORDS: [&str; 13] = [
        "passw", "asplaintext", "token", "secret", "apikey", "api_key", "api-key", "bearer", "sshpass", "credential", "_key=", "authorization", "private",
    ];
    let user_info = c.split_once("://").is_some_and(|(_, rest)| {
        let host = rest.split('/').next().unwrap_or_default();
        host.split_once('@').is_some_and(|(user, _)| user.contains(':'))
    });
    let short_flag = c.split_whitespace().any(|w| w.starts_with("-p") && w.len() > 2 && !w.contains('=')) && (c.contains("mysql") || c.contains("mariadb"));
    WORDS.iter().any(|w| c.contains(w)) || user_info || short_flag
}

impl CommandHistory {
    pub fn load_default() -> Self {
        crate::storage::config_dir().map(|d| Self::load(d.join("command_history.txt"))).unwrap_or_default()
    }

    pub fn load(path: PathBuf) -> Self {
        let text = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        let lines = text.lines().count();
        let mut entries: Vec<(String, String)> = text
            .lines()
            .rev()
            .filter_map(|l| l.split_once('\t'))
            .filter(|e| seen.insert(*e))
            .take(MAX_ENTRIES)
            .map(|(p, c)| (p.to_owned(), c.to_owned()))
            .collect();
        entries.reverse();
        // Only appended to while running, so it is tidied up here.
        if lines > entries.len() + 1000 {
            let tidy: String = entries.iter().map(|(p, c)| format!("{p}\t{c}\n")).collect();
            let tmp = crate::storage::unique_temp_path(&path);
            if std::fs::write(&tmp, tidy).and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        Self { entries, path: Some(path) }
    }

    /// Remembers a command. Not the ones that start with a space, as in the shells, nor those
    /// that may hold a secret.
    pub fn record(&mut self, place: &str, command: &str) {
        let command = command.trim_end();
        if command.starts_with(' ') || !(2..=1000).contains(&command.len()) || command.contains(char::is_control) || may_hold_a_secret(command) {
            return;
        }
        if self.entries.last().is_some_and(|(p, c)| p == place && c == command) {
            return;
        }
        self.entries.retain(|(p, c)| p != place || c != command);
        if self.entries.len() >= MAX_ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push((place.to_owned(), command.to_owned()));
        if let Some(path) = &self.path
            && let Err(e) = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| f.write_all(format!("{place}\t{command}\n").as_bytes()))
        {
            eprintln!("could not save the command history: {e}");
        }
    }

    /// The last command that goes on from `typed`: from this place, or else from one like it.
    pub fn suggest(&self, place: &str, typed: &str) -> Option<&str> {
        if typed.trim().is_empty() {
            return None;
        }
        let family = place.split(':').next();
        let mut other = None;
        for (p, c) in self.entries.iter().rev() {
            if c.len() > typed.len() && c.starts_with(typed) {
                if p == place {
                    return Some(c);
                }
                if other.is_none() && p.split(':').next() == family {
                    other = Some(c.as_str());
                }
            }
        }
        other
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Forgets everything, the file too.
    pub fn clear(&mut self) -> std::io::Result<()> {
        self.entries.clear();
        match self.path.as_ref().map(std::fs::remove_file) {
            Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_the_last_one_used_here_before_other_places() {
        let mut h = CommandHistory::default();
        h.record("posix:a@one", "git status");
        h.record("posix:a@one", "git stash");
        h.record("posix:a@two", "git stage .");
        h.record("powershell:local", "git stop");
        assert_eq!(h.suggest("posix:a@one", "git st"), Some("git stash"));
        h.record("posix:a@one", "git status");
        assert_eq!(h.suggest("posix:a@one", "git st"), Some("git status"));
        assert_eq!(h.len(), 4);
        assert_eq!(h.suggest("posix:b@three", "git st"), Some("git status"));
        assert_eq!(h.suggest("cmd:local", "git st"), None);
        assert_eq!(h.suggest("posix:a@one", "git status"), None);
        assert_eq!(h.suggest("posix:a@one", " "), None);
    }

    #[test]
    fn leaves_out_secrets_and_what_starts_with_a_space() {
        let mut h = CommandHistory::default();
        for c in ["export API_KEY=abc", "mysql -uroot -phunter2", "curl https://me:pw@host/x", "sshpass -p x ssh a", " ls -la", "x", "a\u{1b}b", "$env:TOKEN = 1"] {
            h.record("posix:a@one", c);
        }
        assert!(h.is_empty());
        h.record("posix:a@one", "curl https://host/a@b:c");
        h.record("posix:a@one", "mkdir -p a/b");
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn comes_back_from_the_file_and_can_be_forgotten() {
        let path = std::env::temp_dir().join(format!("ams-history-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut h = CommandHistory::load(path.clone());
        for c in ["ls -la", "cd /tmp", "ls -la"] {
            h.record("posix:a@one", c);
        }
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"a broken line\n\xff\xfe\n").unwrap();
        let mut h = CommandHistory::load(path.clone());
        assert_eq!(h.len(), 2);
        assert_eq!(h.suggest("posix:a@one", "l"), Some("ls -la"));
        h.clear().unwrap();
        assert!(h.is_empty() && !path.exists());
        h.clear().unwrap();
    }
}
