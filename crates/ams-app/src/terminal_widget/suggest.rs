//! Suggests commands typed before, like zsh-autosuggestions: the rest of the command in grey
//! after the cursor. What is being typed is read off the screen, so it works in any shell and
//! what isn't echoed (a password) is never seen.

use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use egui::{Event, Key, Modifiers};

/// The line the cursor is on, joined if it wraps.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ScreenLine {
    before: String,
    after: String,
    /// What follows the cursor is the shell's own suggestion (PSReadLine, fish, zsh).
    shell_suggests: bool,
}

#[derive(Default)]
pub(super) struct TypedLine {
    /// Text of the prompt, noted when typing starts, for those that can't be told by their shape.
    prompt: Option<String>,
    /// What was typed since the last Enter; the screen may be behind on a slow connection.
    sent: String,
    /// Some key changed the line in a way only the screen shows (arrows, the shell's Tab…).
    unsure: bool,
    last_key: Option<Instant>,
}

pub(super) fn read_line<T>(term: &Term<T>) -> ScreenLine {
    let grid = term.grid();
    let cursor = grid.cursor.point;
    let last = Column(term.columns() - 1);
    let mut first = cursor.line;
    while first > term.topmost_line() && cursor.line - first < 10 && grid[Line(first.0 - 1)][last].flags.contains(Flags::WRAPLINE) {
        first -= 1;
    }
    let text = |cell: &Cell, out: &mut String| {
        if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            out.push(if cell.c == '\0' { ' ' } else { cell.c });
            out.extend(cell.zerowidth().into_iter().flatten());
        }
    };
    let grey = |cell: &Cell| cell.flags.contains(Flags::DIM) || matches!(cell.fg, Color::Named(NamedColor::BrightBlack) | Color::Indexed(8 | 238..=246));
    let (mut before, mut after, mut shell_suggests) = (String::new(), String::new(), true);
    let mut line = first;
    loop {
        let row = &grid[line];
        for c in 0..term.columns() {
            let cell = &row[Column(c)];
            if line < cursor.line || (line == cursor.line && c < cursor.column.0) {
                text(cell, &mut before);
            } else {
                shell_suggests &= cell.c == ' ' || grey(cell);
                text(cell, &mut after);
            }
        }
        if line >= term.bottommost_line() || (line >= cursor.line && !row[last].flags.contains(Flags::WRAPLINE)) || line - first > 20 {
            break;
        }
        line += 1;
    }
    after.truncate(after.trim_end().len());
    // Text on the far side is a right-hand prompt, not part of the command.
    let far = after.starts_with("  ");
    ScreenLine { shell_suggests: shell_suggests && !after.is_empty() && !far, after, before }
}

/// Where the command starts in a line with a prompt of a usual shape.
fn after_prompt(line: &str) -> Option<&str> {
    line.char_indices().filter(|(_, c)| matches!(c, '$' | '#' | '%' | '>' | '\u{276f}')).find_map(|(i, c)| {
        let (prompt, rest) = line.split_at(i + c.len_utf8());
        let rest = match rest.strip_prefix(' ') {
            Some(r) => r,
            None if c == '>' => rest,
            None => return None,
        };
        // `[user@host src]#` names only the last folder.
        let bracketed = prompt.trim_start().starts_with('[') && prompt.contains('@') && prompt[..i].ends_with(']');
        (bracketed || ams_core::terminal::is_prompt_line(prompt)).then_some(rest)
    })
}

/// Whether the line, up to the cursor, may be just a prompt.
fn is_bare_prompt(line: &str) -> bool {
    let t = line.trim();
    !matches!(t, "" | ">" | ">>") && (t.ends_with(['$', '#', '%', '>', '\u{276f}', '\u{279c}', '\u{3bb}', '\u{bb}', '\u{2717}']) || t.starts_with('\u{279c}'))
}

impl TypedLine {
    /// What is typed on the line, as the screen shows it.
    fn on_screen<'a>(&self, line: &'a ScreenLine) -> Option<&'a str> {
        after_prompt(&line.before).or_else(|| line.before.strip_prefix(self.prompt.as_deref()?))
    }

    /// The line as the shell will have it: ahead of the screen while the echo is on its way.
    fn current<'a>(&'a self, line: &'a ScreenLine) -> Option<&'a str> {
        let screen = self.on_screen(line)?;
        Some(if !self.unsure && self.sent.starts_with(screen) { &self.sent } else { screen })
    }

    /// The text to look for in the history, if a suggestion fits after the cursor, and the cells
    /// it can take there.
    pub(super) fn lookup<'a>(&self, line: &'a ScreenLine) -> Option<(&'a str, usize)> {
        let typed = self.on_screen(line).filter(|t| !t.trim().is_empty())?;
        match line.after.len() - line.after.trim_start().len() {
            0 if line.after.is_empty() => Some((typed, usize::MAX)),
            0 | 1 => None,
            gap => Some((typed, gap - 2)),
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Follows the keys on their way to the shell. The Tab or → that takes the suggestion is
    /// replaced with the text it stands for. Returns the command entered with Enter, if any.
    pub(super) fn keys(&mut self, line: &ScreenLine, suggestion: Option<&str>, tab_accepts: bool, selected: bool, events: &mut [Event]) -> Option<String> {
        // After a pause the screen has caught up and knows best.
        if self.last_key.is_none_or(|t| t.elapsed() > Duration::from_millis(500))
            && let Some(screen) = self.on_screen(line)
        {
            self.sent = screen.to_owned();
            self.unsure = false;
        }
        let mut entered = None;
        for ev in events {
            let typed = match ev {
                Event::Text(t) | Event::Paste(t) | Event::Ime(egui::ImeEvent::Commit(t)) => !t.is_empty(),
                Event::Key { pressed, .. } => *pressed,
                Event::Copy | Event::Cut => true,
                _ => false,
            };
            if !typed {
                continue;
            }
            self.last_key = Some(Instant::now());
            if self.prompt.is_none() && is_bare_prompt(&line.before) {
                self.prompt = Some(line.before.clone());
            }
            match ev {
                Event::Text(t) | Event::Ime(egui::ImeEvent::Commit(t)) => self.sent.push_str(t),
                Event::Paste(t) if t.contains(['\n', '\r']) => self.reset(),
                Event::Paste(t) => self.sent.push_str(t),
                // Without a selection it is Ctrl+C.
                Event::Copy if !selected => self.reset(),
                Event::Cut => self.unsure = true,
                Event::Key { key, modifiers, .. } => {
                    let (key, plain) = (*key, modifiers.is_none());
                    let accepts = plain && (key == Key::ArrowRight || (key == Key::Tab && tab_accepts));
                    if accepts && line.shell_suggests && key == Key::Tab {
                        *ev = Event::Key { key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
                        self.unsure = true;
                    } else if accepts
                        && let Some(rest) = suggestion.and_then(|s| s.strip_prefix(self.current(line)?)).filter(|r| !r.is_empty()).map(str::to_owned)
                    {
                        self.sent = suggestion.unwrap_or_default().to_owned();
                        self.unsure = false;
                        *ev = Event::Text(rest);
                    } else if key == Key::Enter {
                        let screen = self.on_screen(line).filter(|s| !s.trim().is_empty());
                        // Without anything on the screen it may be a password.
                        if let Some(screen) = screen.filter(|_| plain) {
                            let ahead = !self.unsure && self.sent.starts_with(screen);
                            let tail = if ahead || line.shell_suggests || line.after.starts_with("  ") { "" } else { &line.after };
                            entered = Some(if ahead { self.sent.clone() } else { format!("{screen}{tail}") });
                        }
                        self.reset();
                    } else if modifiers.ctrl && !modifiers.alt && matches!(key, Key::C | Key::U) && !(key == Key::C && selected) {
                        self.reset();
                    } else if key == Key::Backspace && plain && !selected {
                        self.sent.pop();
                    } else if modifiers.ctrl
                        || modifiers.alt
                        || matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::Delete | Key::Backspace | Key::Tab | Key::Escape | Key::PageUp | Key::PageDown)
                    {
                        self.unsure = true;
                    }
                }
                _ => {}
            }
        }
        entered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(bytes: &str) -> ScreenLine {
        let state = ams_core::TerminalState::new(40, 10, 100);
        state.feed_bytes(bytes.as_bytes());
        read_line(&state.term.lock())
    }

    fn key(key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
    }

    fn text(t: &str) -> Event {
        Event::Text(t.into())
    }

    #[test]
    fn reads_the_command_after_any_prompt() {
        for (bytes, want) in [
            ("me@host:~/src$ git st", "git st"),
            ("[me@host src]# echo '$ x' ", "echo '$ x' "),
            ("PS C:\\Users\\me> dir > a", "dir > a"),
            ("C:\\Users\\me>dir", "dir"),
            ("\u{276f} ls", "ls"),
            // It wraps at column 40.
            ("me@host:~/src$ cat a-file-with-a-rather-long-name.txt", "cat a-file-with-a-rather-long-name.txt"),
        ] {
            assert_eq!(TypedLine::default().on_screen(&screen(bytes)), Some(want), "{bytes}");
        }
        assert_eq!(TypedLine::default().on_screen(&screen("Name: bob")), None);

        // Other prompts are learnt when typing starts.
        for prompt in ["\u{279c}  src git:(main) \u{2717} ", "$ ", "[14:02] src \u{276f} "] {
            let mut t = TypedLine::default();
            t.keys(&screen(prompt), None, true, false, &mut [text("l")]);
            assert_eq!(t.on_screen(&screen(&format!("{prompt}ls -l"))), Some("ls -l"), "{prompt}");
        }
    }

    #[test]
    fn tab_and_right_take_the_suggestion() {
        let line = screen("me@host:~$ git st");
        for k in [Key::Tab, Key::ArrowRight] {
            let mut t = TypedLine::default();
            assert_eq!(t.lookup(&line), Some(("git st", usize::MAX)));
            let mut ev = [key(k)];
            t.keys(&line, Some("git status"), true, false, &mut ev);
            assert_eq!(ev, [text("atus")]);
            // Enter right after, before the echo arrives.
            assert_eq!(t.keys(&line, None, true, false, &mut [key(Key::Enter)]).as_deref(), Some("git status"));
        }
        // Without a suggestion, or with Tab left to the shell, the key goes through.
        for (s, tab) in [(None, true), (Some("git status"), false)] {
            let mut ev = [key(Key::Tab)];
            TypedLine::default().keys(&line, s, tab, false, &mut ev);
            assert_eq!(ev, [key(Key::Tab)]);
        }
        // Typed faster than the echo: only what is missing is sent.
        let mut t = TypedLine::default();
        let mut ev = [text("a"), key(Key::Tab)];
        t.keys(&line, Some("git status"), true, false, &mut ev);
        assert_eq!(ev[1], text("tus"));
        let mut ev = [text("x"), key(Key::Tab)];
        TypedLine::default().keys(&line, Some("git status"), true, false, &mut ev);
        assert_ne!(ev[1], text("atus"), "it no longer fits");
    }

    #[test]
    fn tab_also_takes_the_suggestion_of_the_shell() {
        let line = screen("PS C:\\> git st\x1b[97;2;3matus\x1b[0m\x1b[4D");
        assert!(line.shell_suggests);
        let mut t = TypedLine::default();
        assert_eq!(t.lookup(&line), None, "one suggestion is enough");
        let mut ev = [key(Key::Tab)];
        t.keys(&line, None, true, false, &mut ev);
        assert_eq!(ev, [key(Key::ArrowRight)]);
        assert_eq!(TypedLine::default().keys(&line, None, true, false, &mut [key(Key::Enter)]).as_deref(), Some("git st"));
    }

    #[test]
    fn only_what_the_screen_shows_is_remembered() {
        let mut t = TypedLine::default();
        let enter = |t: &mut TypedLine, s: &str| t.keys(&screen(s), None, true, false, &mut [key(Key::Enter)]);
        // A password isn't echoed, at a prompt of its own or at one like the shell's.
        for prompt in ["[sudo] password for me: ", "me@host:~$ "] {
            t.keys(&screen(prompt), None, true, false, &mut [text("hunter2")]);
            assert_eq!(enter(&mut t, prompt), None);
        }
        // Brought back with the arrows and changed in the middle.
        t.keys(&screen("me@host:~$ "), None, true, false, &mut [key(Key::ArrowUp)]);
        assert_eq!(enter(&mut t, "me@host:~$ git status\x1b[3D").as_deref(), Some("git status"));
        // A prompt on the right side isn't part of it.
        assert_eq!(enter(&mut t, "me@host:~$ ls            14:02:11\x1b[20D").as_deref(), Some("ls"));
        // Nor are several pasted lines.
        t.keys(&screen("me@host:~$ "), None, true, false, &mut [Event::Paste("a\nb\n".into())]);
        assert!(t.sent.is_empty());
    }
}
