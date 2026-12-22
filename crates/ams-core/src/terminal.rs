use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, TermMode, test::TermSize};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};

pub type PtyWriteHook = Arc<dyn Fn(&[u8]) + Send + Sync>;
pub type WakeupHook = Arc<dyn Fn(Wake) + Send + Sync>;

/// Why the UI should repaint, so it can tell how soon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// App state changed.
    State,
    /// A terminal on screen printed something.
    Output,
    /// A terminal nobody is looking at printed something: only its tab's activity mark changes.
    HiddenOutput,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CursorSnapshot {
    pub col: usize,
    pub row: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenSnapshot {
    pub title: String,
    pub cols: usize,
    pub rows: usize,
    pub display_offset: usize,
    pub alt_screen: bool,
    pub cursor: CursorSnapshot,
    pub lines: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scrollback_tail: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMatch {
    pub line_offset_from_top: usize,
    pub grid_line: i32,
    pub col_start: usize,
    pub col_end: usize,
    pub line_text: String,
}

#[derive(Clone)]
pub struct TermEventProxy {
    title: Arc<RwLock<String>>,
    pty_writer: Arc<RwLock<Option<PtyWriteHook>>>,
    clipboard_out: Arc<Mutex<Vec<String>>>,
    dirty_gen: Arc<AtomicU64>,
    wakeup: Arc<RwLock<Option<WakeupHook>>>,
    wakeup_pending: Arc<AtomicBool>,
    hidden: Arc<AtomicBool>,
}

impl TermEventProxy {
    fn trigger_wakeup(&self) {
        self.dirty_gen.fetch_add(1, Ordering::Relaxed);
        if !self.wakeup_pending.swap(true, Ordering::AcqRel)
            && let Some(cb) = self.wakeup.read().as_ref()
        {
            cb(if self.hidden.load(Ordering::Relaxed) { Wake::HiddenOutput } else { Wake::Output });
        }
    }
}

impl EventListener for TermEventProxy {
    fn send_event(&self, event: Event) {
        match event {
            Event::Title(t) => {
                *self.title.write() = t;
                self.trigger_wakeup();
            }
            Event::ResetTitle => {
                self.title.write().clear();
                self.trigger_wakeup();
            }
            Event::PtyWrite(text) => {
                if let Some(writer) = self.pty_writer.read().as_ref() {
                    writer(text.as_bytes());
                }
            }
            Event::ClipboardStore(_, text) => {
                self.clipboard_out.lock().push(text);
            }
            Event::Wakeup => {
                self.trigger_wakeup();
            }
            _ => {}
        }
    }
}

pub struct TerminalState {
    pub term: Arc<Mutex<Term<TermEventProxy>>>,
    processor: Mutex<Processor<StdSyncHandler>>,
    proxy: TermEventProxy,
    osc7_scanner: Mutex<Osc7Scanner>,
    osc7_cwd: Arc<RwLock<Option<String>>>,
    cols: AtomicU64,
    rows: AtomicU64,
}

impl TerminalState {
    pub fn new(cols: u16, rows: u16, scrollback_lines: usize) -> Self {
        let title = Arc::new(RwLock::new(String::new()));
        let pty_writer = Arc::new(RwLock::new(None));
        let clipboard_out = Arc::new(Mutex::new(Vec::new()));
        let dirty_gen = Arc::new(AtomicU64::new(1));
        let wakeup = Arc::new(RwLock::new(None));
        let wakeup_pending = Arc::new(AtomicBool::new(false));
        let osc7_cwd = Arc::new(RwLock::new(None));

        let proxy = TermEventProxy {
            title,
            pty_writer,
            clipboard_out,
            dirty_gen,
            wakeup,
            wakeup_pending,
            hidden: Arc::new(AtomicBool::new(false)),
        };

        let mut cfg = Config::default();
        cfg.scrolling_history = scrollback_lines;
        let size = TermSize::new(cols.max(2) as usize, rows.max(2) as usize);
        let term = Term::new(cfg, &size, proxy.clone());

        Self {
            term: Arc::new(Mutex::new(term)),
            processor: Mutex::new(Processor::new()),
            proxy,
            osc7_scanner: Mutex::new(Osc7Scanner::default()),
            osc7_cwd,
            cols: AtomicU64::new(cols.max(2) as u64),
            rows: AtomicU64::new(rows.max(2) as u64),
        }
    }

    pub fn set_pty_writer(&self, writer: Option<PtyWriteHook>) {
        *self.proxy.pty_writer.write() = writer;
    }

    pub fn set_wakeup_hook(&self, hook: Option<WakeupHook>) {
        *self.proxy.wakeup.write() = hook;
    }

    pub fn clear_wakeup_pending(&self) {
        self.proxy.wakeup_pending.store(false, Ordering::Release);
    }

    /// Whether the terminal is off screen (another tab, a minimized window).
    pub fn set_hidden(&self, hidden: bool) {
        self.proxy.hidden.store(hidden, Ordering::Relaxed);
    }

    pub fn dirty_generation(&self) -> u64 {
        self.proxy.dirty_gen.load(Ordering::Acquire)
    }

    pub fn bump_dirty(&self) {
        self.proxy.trigger_wakeup();
    }

    pub fn title(&self) -> String {
        self.proxy.title.read().clone()
    }

    pub fn detected_cwd(&self) -> Option<String> {
        if let Some(osc7) = self.osc7_cwd.read().clone() {
            return Some(osc7);
        }
        let title = self.title();
        if let Some(from_title) = extract_cwd_from_title(&title) {
            return Some(from_title);
        }
        let term = self.term.lock();
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        extract_cwd_from_prompt(&term)
    }

    pub fn dimensions(&self) -> (u16, u16) {
        (
            self.cols.load(Ordering::Relaxed) as u16,
            self.rows.load(Ordering::Relaxed) as u16,
        )
    }

    /// Cheap check for alternate-screen mode (e.g. `vim`/`top`) without building a full
    /// [`ScreenSnapshot`]. Hot path: the PTY reader calls this on every read chunk.
    pub fn is_alt_screen(&self) -> bool {
        let term = self.term.lock();
        term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Viewport cursor position `(row, col)` for the plain-text output normalizer, without
    /// allocating a full snapshot. Mirrors the cursor math in [`Self::snapshot_text`].
    pub fn cursor_position(&self) -> (usize, usize) {
        let term = self.term.lock();
        let grid = term.grid();
        let display_offset = grid.display_offset();
        let cursor_point = grid.cursor.point;
        let row = (cursor_point.line.0 + display_offset as i32).max(0) as usize;
        (row, cursor_point.column.0)
    }

    pub fn feed_bytes(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.osc7_scanner.lock().feed(bytes, &self.osc7_cwd);
        let mut proc_guard = self.processor.lock();
        let mut term = self.term.lock();
        proc_guard.advance(&mut *term, bytes);
        drop(term);
        drop(proc_guard);
        self.proxy.trigger_wakeup();
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let cols = cols.max(2);
        let rows = rows.max(2);
        let prev_c = self.cols.load(Ordering::Relaxed) as u16;
        let prev_r = self.rows.load(Ordering::Relaxed) as u16;
        if prev_c == cols && prev_r == rows {
            return;
        }
        self.cols.store(cols as u64, Ordering::Relaxed);
        self.rows.store(rows as u64, Ordering::Relaxed);
        let mut term = self.term.lock();
        term.resize(TermSize::new(cols as usize, rows as usize));
        drop(term);
        self.proxy.trigger_wakeup();
    }

    pub fn scroll_display(&self, scroll: Scroll) {
        let mut term = self.term.lock();
        term.scroll_display(scroll);
        drop(term);
        self.proxy.trigger_wakeup();
    }

    pub fn take_clipboard_requests(&self) -> Vec<String> {
        let mut lock = self.proxy.clipboard_out.lock();
        std::mem::take(&mut *lock)
    }

    pub fn snapshot_text(&self, tail_scrollback: usize) -> ScreenSnapshot {
        let term = self.term.lock();
        let grid = term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let display_offset = grid.display_offset();
        let alt_screen = term.mode().contains(TermMode::ALT_SCREEN);
        let cursor_point = grid.cursor.point;

        let start_line = -(display_offset as i32);
        let mut lines = Vec::with_capacity(rows);
        for offset in 0..rows {
            let line = Line(start_line + offset as i32);
            lines.push(extract_line_trimmed(grid, line, cols));
        }

        let scrollback_tail = if tail_scrollback > 0 {
            let topmost = grid.topmost_line().0;
            if topmost < 0 {
                let first_hist = (topmost).max(-(tail_scrollback as i32));
                let mut tail = Vec::new();
                for l in first_hist..0 {
                    tail.push(extract_line_trimmed(grid, Line(l), cols));
                }
                Some(tail)
            } else {
                Some(Vec::new())
            }
        } else {
            None
        };

        let viewport_cursor_row = (cursor_point.line.0 + display_offset as i32).max(0) as usize;

        ScreenSnapshot {
            title: self.title(),
            cols,
            rows,
            display_offset,
            alt_screen,
            cursor: CursorSnapshot {
                col: cursor_point.column.0,
                row: viewport_cursor_row,
            },
            lines,
            scrollback_tail,
        }
    }

    pub fn search_scrollback(&self, query: &str, case_sensitive: bool) -> Vec<SearchMatch> {
        if query.is_empty() {
            return Vec::new();
        }
        let needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };

        let term = self.term.lock();
        let grid = term.grid();
        let cols = grid.columns();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let mut matches = Vec::new();
        let mut scratch = String::with_capacity(cols);

        for (idx, line_i32) in (topmost..=bottommost).enumerate() {
            let text = extract_line_trimmed(grid, Line(line_i32), cols);
            let hay: &str = if case_sensitive {
                &text
            } else {
                // Reuse a scratch buffer instead of allocating a fresh lowercased copy per line.
                scratch.clear();
                for c in text.chars() {
                    scratch.extend(c.to_lowercase());
                }
                &scratch
            };
            let mut search_start = 0;
            while let Some(pos) = hay[search_start..].find(&needle) {
                let byte_start = search_start + pos;
                let char_start = hay[..byte_start].chars().count();
                let char_len = needle.chars().count();
                matches.push(SearchMatch {
                    line_offset_from_top: idx,
                    grid_line: line_i32,
                    col_start: char_start,
                    col_end: char_start + char_len,
                    line_text: text.clone(),
                });
                search_start = byte_start + needle.len().max(1);
                if matches.len() >= 1000 {
                    return matches;
                }
            }
        }
        matches
    }
}

fn extract_line_trimmed(
    grid: &alacritty_terminal::Grid<alacritty_terminal::term::cell::Cell>,
    line: Line,
    cols: usize,
) -> String {
    let row = &grid[line];
    let mut s = String::with_capacity(cols);
    for c in 0..cols {
        let cell = &row[Column(c)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        s.push(cell.c);
        if let Some(extra) = cell.zerowidth() {
            for &zw in extra {
                s.push(zw);
            }
        }
    }
    while s.ends_with(' ') {
        s.pop();
    }
    s
}

const MAX_OSC7_PAYLOAD: usize = 4096;

#[derive(Default)]
enum Osc7State {
    #[default]
    Idle,
    Esc,
    OscHeader {
        code: u32,
        has_digit: bool,
    },
    Collect {
        buf: Vec<u8>,
        saw_esc: bool,
    },
}

/// Streaming byte scanner for OSC 7 current-working-directory notifications (`ESC ] 7 ; ...`).
#[derive(Default)]
struct Osc7Scanner {
    state: Osc7State,
}

impl Osc7Scanner {
    fn feed(&mut self, bytes: &[u8], out_cwd: &Arc<RwLock<Option<String>>>) {
        let mut rest = bytes;
        loop {
            // Plain output, nearly all of it: jump to the next escape.
            if matches!(self.state, Osc7State::Idle) {
                let Some(esc) = rest.iter().position(|&b| b == 0x1B) else { return };
                rest = &rest[esc..];
            }
            let Some((&b, tail)) = rest.split_first() else { return };
            rest = tail;
            let state = std::mem::take(&mut self.state);
            self.state = match state {
                Osc7State::Idle => {
                    if b == 0x1B {
                        Osc7State::Esc
                    } else {
                        Osc7State::Idle
                    }
                }
                Osc7State::Esc => match b {
                    b']' => Osc7State::OscHeader {
                        code: 0,
                        has_digit: false,
                    },
                    0x1B => Osc7State::Esc,
                    _ => Osc7State::Idle,
                },
                Osc7State::OscHeader { code, has_digit } => {
                    if b.is_ascii_digit() && code < 1000 {
                        Osc7State::OscHeader {
                            code: code * 10 + u32::from(b - b'0'),
                            has_digit: true,
                        }
                    } else if b == b';' && has_digit && code == 7 {
                        Osc7State::Collect {
                            buf: Vec::with_capacity(128),
                            saw_esc: false,
                        }
                    } else if b == 0x1B {
                        Osc7State::Esc
                    } else {
                        Osc7State::Idle
                    }
                }
                Osc7State::Collect { mut buf, saw_esc } => {
                    if saw_esc {
                        if b == b'\\' {
                            if let Some(path) = parse_osc7_payload(&buf) {
                                *out_cwd.write() = Some(path);
                            }
                            Osc7State::Idle
                        } else if b == b']' {
                            Osc7State::OscHeader {
                                code: 0,
                                has_digit: false,
                            }
                        } else if b == 0x1B {
                            Osc7State::Esc
                        } else {
                            Osc7State::Idle
                        }
                    } else if b == 0x07 {
                        if let Some(path) = parse_osc7_payload(&buf) {
                            *out_cwd.write() = Some(path);
                        }
                        Osc7State::Idle
                    } else if b == 0x1B {
                        Osc7State::Collect { buf, saw_esc: true }
                    } else if buf.len() < MAX_OSC7_PAYLOAD {
                        buf.push(b);
                        Osc7State::Collect {
                            buf,
                            saw_esc: false,
                        }
                    } else {
                        Osc7State::Idle
                    }
                }
            };
        }
    }
}

fn parse_osc7_payload(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw).ok()?.trim();
    if text.is_empty() {
        return None;
    }
    let raw_path = if let Some(after_scheme) = text.strip_prefix("file://") {
        let slash_idx = after_scheme.find('/')?;
        &after_scheme[slash_idx..]
    } else if text.starts_with('/') {
        text
    } else {
        return None;
    };
    let decoded = percent_decode_utf8(raw_path)?;
    normalize_posix_cwd(&decoded, false)
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn normalize_posix_cwd(candidate: &str, allow_tilde: bool) -> Option<String> {
    let c = candidate.trim();
    if c.is_empty() || c.chars().any(char::is_control) {
        return None;
    }
    if allow_tilde {
        if c == "~" || c == "~/" {
            return Some("~".to_string());
        }
        if let Some(rest) = c.strip_prefix("~/") {
            let trimmed = rest.trim_end_matches('/');
            return Some(if trimmed.is_empty() {
                "~".to_string()
            } else {
                format!("~/{trimmed}")
            });
        }
    }
    if !c.starts_with('/') {
        return None;
    }
    let mut normalized = c.to_string();
    while normalized.len() > 1 && normalized.ends_with('/') {
        normalized.pop();
    }
    Some(normalized)
}

fn is_valid_user_at_host(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((user, host)) = trimmed.split_once('@') else {
        return false;
    };
    !user.is_empty() && !host.is_empty()
}

fn extract_cwd_from_title(raw_title: &str) -> Option<String> {
    let s = raw_title.trim();
    if s.is_empty() || s.chars().any(char::is_control) {
        return None;
    }
    if s.starts_with('[') && s.ends_with(']') && s.len() > 2 {
        let inner = s[1..s.len() - 1].trim();
        if let Some((prefix, rest)) = inner.split_once(char::is_whitespace)
            && is_valid_user_at_host(prefix)
        {
            return normalize_posix_cwd(rest, true);
        }
        if let Some((prefix, rest)) = inner.split_once(':')
            && is_valid_user_at_host(prefix)
        {
            return normalize_posix_cwd(rest, true);
        }
    }
    if let Some((left, right)) = s.split_once(':')
        && is_valid_user_at_host(left)
    {
        return normalize_posix_cwd(right, true);
    }
    if s == "~" || s.starts_with("~/") || s.starts_with('/') {
        return normalize_posix_cwd(s, true);
    }
    // Git Bash titles its window `MINGW64:/c/Users/me` (MSYS2: `UCRT64:`, `MSYS:`, …).
    if let Some((env, path)) = s.split_once(':')
        && matches!(env, "MINGW64" | "MINGW32" | "UCRT64" | "CLANG64" | "CLANGARM64" | "MSYS")
        && path.starts_with('/')
    {
        return normalize_posix_cwd(path, true);
    }
    None
}

fn extract_cwd_from_prompt(term: &Term<TermEventProxy>) -> Option<String> {
    let grid = term.grid();
    cwd_from_prompt(&extract_line_trimmed(grid, grid.cursor.point.line, grid.columns()))
}

/// Whether a line starts with a shell prompt of the usual kinds: `user@host:~$`,
/// `[user@host ~]#`, `PS C:\>`, `C:\>`, or the arrow of starship and similar.
pub fn is_prompt_line(line: &str) -> bool {
    let line = line.trim_start();
    // Before the prompt, a Python or conda environment: `(venv) `.
    let line = line.strip_prefix('(').and_then(|l| l.split_once(") ")).map_or(line, |(_, rest)| rest);
    ["\u{276f} ", "\u{279c} ", "\u{3bb} "].iter().any(|p| line.starts_with(p)) || matches!(line, "\u{276f}" | "\u{279c}") || cwd_from_prompt(line).is_some()
}

fn cwd_from_prompt(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(after_bracket) = trimmed.strip_prefix('[')
        && let Some(close_idx) = after_bracket.find(']')
    {
        let inside = after_bracket[..close_idx].trim();
        let after_close = &after_bracket[close_idx + 1..];
        let mut chars = after_close.chars();
        if matches!(chars.next(), Some('$' | '#' | '%'))
            && chars.next().is_none_or(char::is_whitespace)
            && let Some((prefix, path)) = inside.split_once(char::is_whitespace)
            && is_valid_user_at_host(prefix)
        {
            return normalize_posix_cwd(path, true);
        }
    }

    if let Some(colon_idx) = trimmed.find(':') {
        let prefix = &trimmed[..colon_idx];
        if is_valid_user_at_host(prefix) {
            let after_colon = trimmed[colon_idx + 1..].trim_start();
            if after_colon.starts_with('/') || after_colon.starts_with('~') {
                for (byte_idx, ch) in after_colon.char_indices() {
                    if matches!(ch, '$' | '#' | '%') {
                        let tail = &after_colon[byte_idx + ch.len_utf8()..];
                        if tail.is_empty() || tail.starts_with(char::is_whitespace) {
                            return normalize_posix_cwd(&after_colon[..byte_idx], true);
                        }
                    }
                }
            }
        }
    }

    // PowerShell (`PS C:\Users\me>`) and cmd (`C:\Users\me>`), local or over SSH.
    let win = trimmed.strip_prefix("PS ").unwrap_or(trimmed);
    if let Some(end) = win.find('>') {
        let path = &win[..end];
        let b = path.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' && !path.contains(['<', '|', '"', '*', '?']) {
            return Some(path.to_string());
        }
    }

    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn git_bash_titles_give_the_current_folder() {
        let state = super::TerminalState::new(80, 24, 100);
        state.feed_bytes(b"\x1b]0;MINGW64:/c/Users/me/src\x07\r\n$ ");
        assert_eq!(state.detected_cwd().as_deref(), Some("/c/Users/me/src"));
    }

    #[test]
    fn windows_prompts_give_the_current_folder() {
        for (prompt, want) in [("PS C:\\Users\\me> ", Some("C:\\Users\\me")), ("D:\\src\\app>dir", Some("D:\\src\\app")), ("PS C:\\> ", Some("C:\\")), ("> C:\\x", None)] {
            let state = super::TerminalState::new(80, 24, 100);
            state.feed_bytes(prompt.as_bytes());
            assert_eq!(state.detected_cwd().as_deref(), want, "{prompt}");
        }
    }

    /// Throughput of the emulator under `cat hugefile`-style output. Run with
    /// `cargo test -p ams-core --release terminal_throughput -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn terminal_throughput() {
        let t = TerminalState::new(120, 36, 10_000);
        let line = "2026-01-01 12:00:00 INFO  \x1b[32mrequest\x1b[0m handled path=/api/v1/items/42 status=200 took=13ms\r\n";
        let chunk: Vec<u8> = line.repeat(500).into_bytes(); // ~50 KB
        let total_mb = 100usize;
        let n = total_mb * 1024 * 1024 / chunk.len();
        let start = std::time::Instant::now();
        for _ in 0..n {
            t.feed_bytes(&chunk);
        }
        let secs = start.elapsed().as_secs_f64();
        println!("TERM_BENCH {total_mb} MB in {secs:.2}s = {:.0} MB/s", total_mb as f64 / secs);
        let snap = t.snapshot_text(10_000);
        println!("TERM_BENCH scrollback lines kept: {}", snap.scrollback_tail.as_ref().map(|v| v.len()).unwrap_or(0));
    }

    use super::is_prompt_line;
    use super::TerminalState;

    #[test]
    fn feeds_ansi_and_takes_snapshot() {
        let state = TerminalState::new(80, 24, 1000);
        state.feed_bytes(b"\x1b]0;DemoTitle\x07\x1b[36mHello\x1b[0m World\r\nLine 2");
        let snap = state.snapshot_text(0);
        assert_eq!(snap.title, "DemoTitle");
        assert_eq!(snap.lines[0], "Hello World");
        assert_eq!(snap.lines[1], "Line 2");
        assert_eq!(snap.cursor.row, 1);
        assert_eq!(snap.cursor.col, 6);
    }

    #[test]
    fn searches_scrollback_case_insensitive() {
        let state = TerminalState::new(40, 10, 1000);
        state.feed_bytes(b"Alpha beta\r\nGamma DELTA\r\nalpha omega\r\n");
        let hits = state.search_scrollback("alpha", false);
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn searches_scrollback_case_sensitive() {
        let state = TerminalState::new(40, 10, 1000);
        state.feed_bytes(b"Alpha beta\r\nGamma DELTA\r\nalpha omega\r\n");
        let hits = state.search_scrollback("alpha", true);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line_text, "alpha omega");
    }

    #[test]
    fn is_alt_screen_tracks_alt_screen_mode() {
        let state = TerminalState::new(80, 24, 1000);
        assert!(!state.is_alt_screen());
        state.feed_bytes(b"\x1b[?1049h");
        assert!(state.is_alt_screen());
        state.feed_bytes(b"\x1b[?1049l");
        assert!(!state.is_alt_screen());
    }

    #[test]
    fn detects_cwd_from_osc7_including_st_percent_encoding_and_split_chunks() {
        let state = TerminalState::new(80, 24, 1000);
        assert_eq!(state.detected_cwd(), None);

        state.feed_bytes(b"\x1b]7;file://devbox/home/dev/backups\x07");
        assert_eq!(
            state.detected_cwd().as_deref(),
            Some("/home/dev/backups")
        );

        state.feed_bytes(b"\x1b]7;file:///var/log/my%20app/\x1b\\");
        assert_eq!(state.detected_cwd().as_deref(), Some("/var/log/my app"));

        // Split OSC 7 across multiple chunks
        state.feed_bytes(b"\x1b]7;fi");
        state.feed_bytes(b"le://host/etc/net");
        state.feed_bytes(b"plan\x1b");
        state.feed_bytes(b"\\");
        assert_eq!(state.detected_cwd().as_deref(), Some("/etc/netplan"));
    }

    #[test]
    fn detects_cwd_from_title_patterns_and_rejects_commands() {
        for (title, expected) in [
            ("dev@devbox: ~", Some("~")),
            ("dev@devbox: ~/cfg", Some("~/cfg")),
            ("dev@devbox: /etc/netplan/", Some("/etc/netplan")),
            ("user@host:/var/log", Some("/var/log")),
            ("[root@srv /etc]", Some("/etc")),
            ("/tmp", Some("/tmp")),
            ("vim /etc/hosts", None),
            ("htop", None),
            ("Windows PowerShell", None),
        ] {
            let state = TerminalState::new(80, 24, 1000);
            state.feed_bytes(format!("\x1b]0;{title}\x07").as_bytes());
            assert_eq!(state.detected_cwd().as_deref(), expected, "title={title}");
        }
    }

    #[test]
    fn prompts_are_told_from_output() {
        for p in ["root@srv:~# ls", "me@host:/var/log$", "[me@host ~]$ df -h", "(venv) me@host:~$ python", "PS C:\\Users\\me> dir", "C:\\>", "\u{276f} git status", "\u{276f}"] {
            assert!(is_prompt_line(p), "{p}");
        }
        for p in ["", "total 12", "drwxr-xr-x 2 me me 4096 .", "C:\\Users\\me\\a.txt", "error: a > b", "user@host.com: hello", "(1) first"] {
            assert!(!is_prompt_line(p), "{p}");
        }
    }

    #[test]
    fn detects_cwd_from_prompt_fallback_and_ignores_alt_screen() {
        for (prompt, expected) in [
            ("dev@devbox:/var/log$ ", Some("/var/log")),
            ("dev@devbox:~/backups$ ls", Some("~/backups")),
            ("dev@devbox:~/my dir$ echo $HOME", Some("~/my dir")),
            ("[root@srv /etc/ssh]# ", Some("/etc/ssh")),
        ] {
            let state = TerminalState::new(80, 24, 1000);
            state.feed_bytes(prompt.as_bytes());
            assert_eq!(
                state.detected_cwd().as_deref(),
                expected,
                "prompt={prompt}"
            );
        }

        // Entering ALT_SCREEN (e.g. vim/top) suppresses prompt fallback when no OSC 7/title path exists.
        let state = TerminalState::new(80, 24, 1000);
        state.feed_bytes(b"dev@devbox:/var/log$ ");
        assert_eq!(state.detected_cwd().as_deref(), Some("/var/log"));
        state.feed_bytes(b"\x1b[?1049hdev@devbox:/tmp$ ");
        assert_eq!(state.detected_cwd(), None);
    }
}
