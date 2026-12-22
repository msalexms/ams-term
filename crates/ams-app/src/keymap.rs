//! Editable keyboard shortcuts.
//!
//! Every command has a default shortcut; the user's changes are stored in
//! `AppSettings::keybindings` as overrides (`""` means "unassigned"). Saved snippets can
//! be bound too, under the id `snippet:<id>`.

use std::collections::BTreeMap;

use egui::{Key, Modifiers};

pub struct CommandDef {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub default: &'static str,
}

const fn cmd(
    id: &'static str,
    label: &'static str,
    group: &'static str,
    default: &'static str,
) -> CommandDef {
    CommandDef { id, label, group, default }
}

pub const COMMANDS: &[CommandDef] = &[
    cmd("tab.1", "Go to tab 1", "Tabs", "Alt+1"),
    cmd("tab.2", "Go to tab 2", "Tabs", "Alt+2"),
    cmd("tab.3", "Go to tab 3", "Tabs", "Alt+3"),
    cmd("tab.4", "Go to tab 4", "Tabs", "Alt+4"),
    cmd("tab.5", "Go to tab 5", "Tabs", "Alt+5"),
    cmd("tab.6", "Go to tab 6", "Tabs", "Alt+6"),
    cmd("tab.7", "Go to tab 7", "Tabs", "Alt+7"),
    cmd("tab.8", "Go to tab 8", "Tabs", "Alt+8"),
    cmd("tab.9", "Go to last tab", "Tabs", "Alt+9"),
    cmd("tab.next", "Next tab", "Tabs", "Ctrl+Tab"),
    cmd("tab.prev", "Previous tab", "Tabs", "Ctrl+Shift+Tab"),
    cmd("tab.new", "New PowerShell tab", "Tabs", "Ctrl+T"),
    cmd("tab.duplicate", "Duplicate tab", "Tabs", "Ctrl+Shift+T"),
    cmd("session.reconnect", "Reconnect SSH session", "Tabs", "Ctrl+Shift+R"),
    cmd("tab.close", "Close terminal", "Tabs", "Ctrl+W"),
    cmd("home", "Home screen", "Tabs", "Ctrl+Shift+H"),
    cmd("pane.split_h", "Split pane right", "Panes", "Ctrl+Shift+D"),
    cmd("pane.split_v", "Split pane down", "Panes", "Ctrl+Shift+E"),
    cmd("tile.focus_left", "Focus tile left", "Panes", "Ctrl+Alt+ArrowLeft"),
    cmd("tile.focus_right", "Focus tile right", "Panes", "Ctrl+Alt+ArrowRight"),
    cmd("tile.focus_up", "Focus tile up", "Panes", "Ctrl+Alt+ArrowUp"),
    cmd("tile.focus_down", "Focus tile down", "Panes", "Ctrl+Alt+ArrowDown"),
    cmd("tile.swap_left", "Swap tile left", "Panes", "Ctrl+Alt+Shift+ArrowLeft"),
    cmd("tile.swap_right", "Swap tile right", "Panes", "Ctrl+Alt+Shift+ArrowRight"),
    cmd("tile.swap_up", "Swap tile up", "Panes", "Ctrl+Alt+Shift+ArrowUp"),
    cmd("tile.swap_down", "Swap tile down", "Panes", "Ctrl+Alt+Shift+ArrowDown"),
    cmd("broadcast", "Broadcast typing to all panes", "Panes", "Ctrl+Shift+I"),
    cmd("tile.zoom", "Maximize / restore the focused tile", "Panes", "Ctrl+Shift+M"),
    cmd("pane.to_tab", "Move the terminal to a new tab", "Panes", "Ctrl+Shift+N"),
    cmd("dock.cycle", "Cycle dock position (floating, tab bar, rail, hidden)", "View", "Ctrl+Shift+J"),
    cmd("palette", "Command palette", "View", "Ctrl+K"),
    cmd("sidebar.toggle", "Show / hide sidebar", "Panels", "Ctrl+B"),
    cmd("panel.sessions", "Sessions & hosts", "Panels", "Ctrl+Shift+B"),
    cmd("panel.snippets", "Snippets & macros", "Panels", "Ctrl+Shift+S"),
    cmd("panel.tunnels", "SSH tunnels", "Panels", "Ctrl+Shift+U"),
    cmd("panel.ai", "AI Hub & MCP", "Panels", "Ctrl+Shift+A"),
    cmd("sftp.toggle", "Files panel (server files)", "Panels", "F8"),
    cmd("find.terminal", "Find in terminal", "View", "Ctrl+F"),
    cmd("settings", "Open settings", "View", "Ctrl+,"),
    cmd("file.open", "Open a local file in the editor", "Editor", "Ctrl+O"),
    cmd("editor.toggle", "Switch editor ↔ terminal", "Editor", "F6"),
    cmd("editor.split", "Terminal and editor side by side", "Editor", "F7"),
    cmd("editor.side", "Open file to the side / back to the main editor", "Editor", "F9"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

impl Combo {
    /// Parses text like `Ctrl+Shift+Tab` or `Alt+1`.
    pub fn parse(s: &str) -> Option<Combo> {
        if s.trim().is_empty() {
            return None;
        }
        let mut c = Combo { ctrl: false, alt: false, shift: false, key: Key::A };
        let mut key = None;
        for part in s.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmd" | "command" => c.ctrl = true,
                "alt" | "option" => c.alt = true,
                "shift" => c.shift = true,
                "" => {
                    // "Ctrl++" style: the key itself is '+'
                    key = Key::from_name("Plus");
                }
                _ => key = Key::from_name(part),
            }
        }
        c.key = key?;
        Some(c)
    }

    pub fn display(&self) -> String {
        let mut out = String::new();
        if self.ctrl {
            out.push_str("Ctrl+");
        }
        if self.alt {
            out.push_str("Alt+");
        }
        if self.shift {
            out.push_str("Shift+");
        }
        out.push_str(self.key.symbol_or_name());
        out
    }

    /// Exact modifier match with what is currently held.
    fn modifiers_match(&self, m: &Modifiers) -> bool {
        (m.ctrl || m.command) == self.ctrl && m.alt == self.alt && m.shift == self.shift
    }

    /// True when it was pressed this frame; nothing else gets it then.
    pub fn consume(&self, ctx: &egui::Context) -> bool {
        ctx.input_mut(|i| self.modifiers_match(&i.modifiers) && i.consume_key(self.pattern(), self.key))
    }

    fn pattern(&self) -> Modifiers {
        Modifiers {
            ctrl: self.ctrl,
            command: self.ctrl,
            alt: self.alt,
            shift: self.shift,
            mac_cmd: false,
        }
    }
}

/// Effective shortcut text of `id` (override, else default). `""` = unassigned.
pub fn shortcut_text(overrides: &BTreeMap<String, String>, id: &str) -> String {
    if let Some(v) = overrides.get(id) {
        return v.clone();
    }
    COMMANDS
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.default.to_string())
        .unwrap_or_default()
}

pub fn default_text(id: &str) -> &'static str {
    COMMANDS.iter().find(|c| c.id == id).map(|c| c.default).unwrap_or("")
}

/// All active bindings: built-in commands plus any bound snippets.
pub fn bindings(overrides: &BTreeMap<String, String>) -> Vec<(String, Combo)> {
    let mut out: Vec<(String, Combo)> = COMMANDS
        .iter()
        .filter_map(|c| {
            Combo::parse(&shortcut_text(overrides, c.id)).map(|combo| (c.id.to_string(), combo))
        })
        .collect();
    for (id, text) in overrides {
        if id.starts_with("snippet:")
            && let Some(combo) = Combo::parse(text)
        {
            out.push((id.clone(), combo));
        }
    }
    out
}

/// Another command already using `combo`, if any.
pub fn conflict(
    overrides: &BTreeMap<String, String>,
    combo: &Combo,
    except_id: &str,
) -> Option<String> {
    bindings(overrides)
        .into_iter()
        .find(|(id, c)| id != except_id && c == combo)
        .map(|(id, _)| id)
}

/// Computes the sorted bindings for `overrides`. Sorting puts more specific shortcuts
/// (those with more modifiers) first so e.g. `Ctrl+Shift+R` wins over a bare `R`.
fn compute_sorted_bindings(overrides: &BTreeMap<String, String>) -> Vec<(String, Combo)> {
    let mut list = bindings(overrides);
    list.sort_by_key(|(_, c)| std::cmp::Reverse(c.ctrl as u8 + c.alt as u8 + c.shift as u8));
    list
}

thread_local! {
    /// Last-seen overrides and their parsed, sorted bindings. Steady frames skip the
    /// ~60 command parses and the sort; the cache is invalidated whenever `overrides` changes.
    static BINDING_CACHE: std::cell::RefCell<Option<(BTreeMap<String, String>, Vec<(String, Combo)>)>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `f` on the already-parsed, already-sorted bindings for `overrides`, recomputing
/// them only when `overrides` has changed since the previous frame.
fn with_bindings<R>(
    overrides: &BTreeMap<String, String>,
    f: impl FnOnce(&[(String, Combo)]) -> R,
) -> R {
    BINDING_CACHE.with(|cell| {
        let mut c = cell.borrow_mut();
        if c.as_ref().map_or(true, |(k, _)| k != overrides) {
            *c = Some((overrides.clone(), compute_sorted_bindings(overrides)));
        }
        f(&c.as_ref().unwrap().1)
    })
}

/// Finds which bound commands fired this frame and consumes their keys so the terminal or a
/// text field doesn't also receive them.
pub fn poll(ctx: &egui::Context, overrides: &BTreeMap<String, String>) -> Vec<String> {
    with_bindings(overrides, |list| {
        ctx.input_mut(|i| {
            let mut hits = Vec::new();
            for (id, combo) in list {
                if combo.modifiers_match(&i.modifiers) && i.consume_key(combo.pattern(), combo.key) {
                    hits.push(id.clone());
                }
            }
            if !hits.is_empty() {
                // `Alt+1` can also arrive as the text "1"; don't type it into anything.
                i.events.retain(|e| !matches!(e, egui::Event::Text(_)));
            }
            hits
        })
    })
}

pub enum Captured {
    Cancel,
    Combo(Combo),
}

/// While the settings window is waiting for a new shortcut: reads (and swallows) the next chord.
pub fn capture(ctx: &egui::Context) -> Option<Captured> {
    ctx.input_mut(|i| {
        let found = i.events.iter().find_map(|e| match e {
            egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => {
                Some((*key, *modifiers))
            }
            _ => None,
        });
        let (key, m) = found?;
        i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
        let plain = !(m.ctrl || m.command || m.alt || m.shift);
        if key == Key::Escape && plain {
            return Some(Captured::Cancel);
        }
        let is_fkey = matches!(
            key,
            Key::F1 | Key::F2 | Key::F3 | Key::F4 | Key::F5 | Key::F6 | Key::F7 | Key::F8
                | Key::F9 | Key::F10 | Key::F11 | Key::F12
        );
        // A bare letter would steal typing; require Ctrl or Alt (or an F-key).
        if !(m.ctrl || m.command || m.alt || is_fkey) {
            return None;
        }
        Some(Captured::Combo(Combo {
            ctrl: m.ctrl || m.command,
            alt: m.alt,
            shift: m.shift,
            key,
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints_round_trip() {
        for s in ["Ctrl+T", "Alt+1", "Ctrl+Shift+Tab", "Ctrl+,", "Alt+Shift+E", "F5"] {
            let c = Combo::parse(s).unwrap_or_else(|| panic!("parse {s}"));
            assert_eq!(Combo::parse(&c.display()), Some(c), "{s} -> {}", c.display());
        }
        assert!(Combo::parse("").is_none());
        assert!(Combo::parse("  ").is_none());
    }

    #[test]
    fn every_default_is_valid_and_unique() {
        let mut seen: Vec<(Combo, &str)> = Vec::new();
        for c in COMMANDS {
            if c.default.is_empty() {
                continue;
            }
            let combo = Combo::parse(c.default).unwrap_or_else(|| panic!("bad default {}", c.id));
            if let Some((_, other)) = seen.iter().find(|(x, _)| *x == combo) {
                panic!("{} and {} share {}", c.id, other, c.default);
            }
            seen.push((combo, c.id));
        }
    }

    #[test]
    fn overrides_win_and_empty_unbinds() {
        let mut o = BTreeMap::new();
        assert_eq!(shortcut_text(&o, "tab.1"), "Alt+1");
        o.insert("tab.1".into(), "Ctrl+Alt+1".into());
        assert_eq!(shortcut_text(&o, "tab.1"), "Ctrl+Alt+1");
        o.insert("tab.2".into(), String::new());
        assert!(bindings(&o).iter().all(|(id, _)| id != "tab.2"));
        o.insert("snippet:abc".into(), "Ctrl+Alt+K".into());
        assert!(bindings(&o).iter().any(|(id, _)| id == "snippet:abc"));
    }

    #[test]
    fn conflicts_are_detected() {
        let o = BTreeMap::new();
        let c = Combo::parse("Ctrl+T").unwrap();
        assert_eq!(conflict(&o, &c, "tab.close").as_deref(), Some("tab.new"));
        assert_eq!(conflict(&o, &c, "tab.new"), None);
    }

    #[test]
    fn binding_cache_invalidates_when_overrides_change() {
        let snapshot = |ov: &BTreeMap<String, String>| with_bindings(ov, |list| list.to_vec());
        let combo_of = |list: &[(String, Combo)], id: &str| {
            list.iter().find(|(i, _)| i == id).map(|(_, c)| *c)
        };

        let mut rebound = BTreeMap::new();
        rebound.insert("tab.1".to_string(), "Ctrl+Alt+1".to_string());

        let base = snapshot(&BTreeMap::new());
        let changed = snapshot(&rebound);
        assert_eq!(combo_of(&base, "tab.1"), Combo::parse("Alt+1"));
        assert_eq!(combo_of(&changed, "tab.1"), Combo::parse("Ctrl+Alt+1"));

        // Querying the same overrides again keeps the new binding (no stale cache).
        let again = snapshot(&rebound);
        assert_eq!(combo_of(&again, "tab.1"), Combo::parse("Ctrl+Alt+1"));
    }
}
