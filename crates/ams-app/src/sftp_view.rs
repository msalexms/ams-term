//! Pure helpers behind the remote-files panel: sorting, folder history and permission bits.

use ams_core::SftpEntry;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
}

/// Folders first (`..` always on top), then by `key`; `desc` reverses the order inside each group.
pub fn sort_entries(v: &mut [SftpEntry], key: SortKey, desc: bool) {
    v.sort_by(|a, b| {
        use std::cmp::Ordering;
        let rank = |e: &SftpEntry| if e.name == ".." { 0 } else if e.is_dir { 1 } else { 2 };
        rank(a).cmp(&rank(b)).then_with(|| {
            let by_name = cmp_ascii_case_insensitive(&a.name, &b.name).then_with(|| a.name.cmp(&b.name));
            let o = match key {
                SortKey::Name => by_name,
                SortKey::Size => a.size.cmp(&b.size).then(by_name),
                SortKey::Modified => a.modified_unix.cmp(&b.modified_unix).then(by_name),
            };
            if desc && rank(a) != 0 { o.reverse() } else { o }
        }).then(Ordering::Equal)
    });
}

/// Case-insensitive ASCII ordering that allocates nothing (unlike `str::to_lowercase`).
fn cmp_ascii_case_insensitive(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut ai = a.bytes();
    let mut bi = b.bytes();
    loop {
        match (ai.next(), bi.next()) {
            (Some(ca), Some(cb)) => {
                let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

/// Back / forward through the folders visited, like a browser.
#[derive(Debug, Default, Clone)]
pub struct PathHistory {
    items: Vec<String>,
    pos: usize,
    /// Set while moving through history, so that the move itself isn't recorded.
    moving: bool,
}

impl PathHistory {
    /// Records a visited folder (ignored when it is the current one or a back/forward move).
    pub fn visit(&mut self, path: &str) {
        if self.moving {
            self.moving = false;
            return;
        }
        if self.items.get(self.pos).map(String::as_str) == Some(path) {
            return;
        }
        if !self.items.is_empty() {
            self.items.truncate(self.pos + 1);
        }
        self.items.push(path.to_string());
        self.pos = self.items.len() - 1;
        if self.items.len() > 100 {
            self.items.remove(0);
            self.pos -= 1;
        }
    }
    pub fn can_back(&self) -> bool {
        self.pos > 0
    }
    pub fn can_forward(&self) -> bool {
        self.pos + 1 < self.items.len()
    }
    pub fn back(&mut self) -> Option<String> {
        if !self.can_back() {
            return None;
        }
        self.pos -= 1;
        self.moving = true;
        Some(self.items[self.pos].clone())
    }
    pub fn forward(&mut self) -> Option<String> {
        if !self.can_forward() {
            return None;
        }
        self.pos += 1;
        self.moving = true;
        Some(self.items[self.pos].clone())
    }
    /// Most recent distinct folders, newest first, without the current one.
    pub fn recent(&self, n: usize) -> Vec<String> {
        let cur = self.items.get(self.pos);
        let mut out: Vec<String> = Vec::new();
        for p in self.items.iter().rev() {
            if Some(p) != cur && !out.contains(p) {
                out.push(p.clone());
            }
            if out.len() == n {
                break;
            }
        }
        out
    }
}

/// Nine `rwx` bits, as a grid the permissions dialog edits.
pub fn toggle_bit(mode: u32, bit: u32) -> u32 {
    mode ^ (1 << bit)
}

/// Octal text → permission bits (`644`, `0755`); `None` when it isn't octal.
pub fn parse_octal(s: &str) -> Option<u32> {
    let t = s.trim();
    if t.is_empty() || t.len() > 4 {
        return None;
    }
    u32::from_str_radix(t, 8).ok()
}

/// Whether the entry is a dot-file.
pub fn is_hidden(e: &SftpEntry) -> bool {
    e.name.starts_with('.') && e.name != ".."
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64, m: Option<u64>) -> SftpEntry {
        SftpEntry { name: name.into(), path: format!("/{name}"), is_dir: dir, is_symlink: false, size, modified_unix: m, permissions: None, owner: None }
    }
    fn names(v: &[SftpEntry]) -> Vec<&str> {
        v.iter().map(|x| x.name.as_str()).collect()
    }

    #[test]
    fn sorts_folders_first_then_by_key() {
        let mut v = vec![e("b.txt", false, 5, Some(30)), e("A", true, 0, None), e("..", true, 0, None), e("a.log", false, 9, Some(10)), e("Z", true, 0, None)];
        sort_entries(&mut v, SortKey::Name, false);
        assert_eq!(names(&v), ["..", "A", "Z", "a.log", "b.txt"]);
        sort_entries(&mut v, SortKey::Name, true);
        assert_eq!(names(&v), ["..", "Z", "A", "b.txt", "a.log"]);
        sort_entries(&mut v, SortKey::Size, true);
        assert_eq!(names(&v)[3..], ["a.log", "b.txt"]);
        sort_entries(&mut v, SortKey::Modified, false);
        assert_eq!(names(&v)[3..], ["a.log", "b.txt"]);
        sort_entries(&mut v, SortKey::Modified, true);
        assert_eq!(names(&v)[3..], ["b.txt", "a.log"]);
    }

    #[test]
    fn sorts_case_insensitively_without_allocation() {
        // Same letters, different case, should compare equal then fall back to exact bytes.
        assert_eq!(cmp_ascii_case_insensitive("apple", "Banana"), std::cmp::Ordering::Less);
        assert_eq!(cmp_ascii_case_insensitive("Banana", "apple"), std::cmp::Ordering::Greater);
        assert_eq!(cmp_ascii_case_insensitive("apple", "APPLE"), std::cmp::Ordering::Equal);
        assert_eq!(cmp_ascii_case_insensitive("a", "a.log"), std::cmp::Ordering::Less);

        // Byte order would put `B.txt` before `a.log`; case-insensitive ordering flips that.
        let mut v = vec![
            e("a.log", false, 9, Some(10)),
            e("B.txt", false, 5, Some(30)),
            e("..", true, 0, None),
        ];
        sort_entries(&mut v, SortKey::Name, false);
        assert_eq!(names(&v), ["..", "a.log", "B.txt"]);
    }

    #[test]
    fn history_goes_back_and_forward() {
        let mut h = PathHistory::default();
        for p in ["/", "/var", "/var/log"] {
            h.visit(p);
        }
        assert!(h.can_back() && !h.can_forward());
        assert_eq!(h.back().as_deref(), Some("/var"));
        h.visit("/var"); // the listing that the move itself triggers
        assert_eq!(h.back().as_deref(), Some("/"));
        h.visit("/");
        assert_eq!(h.forward().as_deref(), Some("/var"));
        h.visit("/var");
        // Going somewhere new drops the forward part.
        h.visit("/etc");
        assert!(!h.can_forward());
        assert_eq!(h.back().as_deref(), Some("/var"));
        assert_eq!(h.recent(5), ["/etc", "/"]);
    }

    #[test]
    fn history_ignores_repeats_and_is_bounded() {
        let mut h = PathHistory::default();
        h.visit("/a");
        h.visit("/a");
        assert!(!h.can_back());
        for i in 0..150 {
            h.visit(&format!("/d{i}"));
        }
        assert!(h.items.len() <= 100);
        assert_eq!(h.recent(3).len(), 3);
    }

    #[test]
    fn permission_helpers() {
        assert_eq!(parse_octal("644"), Some(0o644));
        assert_eq!(parse_octal("0755"), Some(0o755));
        assert_eq!(parse_octal("789"), None);
        assert_eq!(parse_octal(""), None);
        assert_eq!(toggle_bit(0o644, 0), 0o645);
        assert_eq!(toggle_bit(0o645, 0), 0o644);
        assert!(is_hidden(&e(".env", false, 0, None)) && !is_hidden(&e("..", true, 0, None)));
    }
}
