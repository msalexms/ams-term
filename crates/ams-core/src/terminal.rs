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
pub type WakeupHook = Arc<dyn Fn() + Send + Sync>;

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
}

impl TermEventProxy {
    fn trigger_wakeup(&self) {
        self.dirty_gen.fetch_add(1, Ordering::Relaxed);
        if !self.wakeup_pending.swap(true, Ordering::AcqRel)
            && let Some(cb) = self.wakeup.read().as_ref()
        {
            cb();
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

        let proxy = TermEventProxy {
            title,
            pty_writer,
            clipboard_out,
            dirty_gen,
            wakeup,
            wakeup_pending,
        };

        let mut cfg = Config::default();
        cfg.scrolling_history = scrollback_lines;
        let size = TermSize::new(cols.max(2) as usize, rows.max(2) as usize);
        let term = Term::new(cfg, &size, proxy.clone());

        Self {
            term: Arc::new(Mutex::new(term)),
            processor: Mutex::new(Processor::new()),
            proxy,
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

    pub fn dirty_generation(&self) -> u64 {
        self.proxy.dirty_gen.load(Ordering::Acquire)
    }

    pub fn bump_dirty(&self) {
        self.proxy.trigger_wakeup();
    }

    pub fn title(&self) -> String {
        self.proxy.title.read().clone()
    }

    pub fn dimensions(&self) -> (u16, u16) {
        (
            self.cols.load(Ordering::Relaxed) as u16,
            self.rows.load(Ordering::Relaxed) as u16,
        )
    }

    pub fn feed_bytes(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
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

        for (idx, line_i32) in (topmost..=bottommost).enumerate() {
            let text = extract_line_trimmed(grid, Line(line_i32), cols);
            let hay = if case_sensitive {
                text.clone()
            } else {
                text.to_lowercase()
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

#[cfg(test)]
mod tests {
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
}
