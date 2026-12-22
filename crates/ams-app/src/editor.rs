//! Built-in code editor: tabs, syntax highlighting, find/replace, per-extension settings.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use ams_core::{AppSettings, EditorRule};
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{
    Align, Color32, CornerRadius, CursorIcon, FontId, Id, Key, Modifiers, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::actions::{AppAction, WindowMove};
use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::syntax::{self, LANGS, Lang, Palette};
use crate::text_encoding::{self, TextEncoding};
use crate::theme::AppTheme;

pub const MAX_EDIT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_CACHED_CHUNKS: usize = 64;
const HIGHLIGHT_LIMIT: usize = 1_500_000;
const HEADER_H: f32 = 46.0;
const STATUS_H: f32 = 28.0;
const FIND_H: f32 = 40.0;

pub fn is_image_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "tif", "tiff"]
        .iter()
        .any(|ext| lower.rsplit_once('.').is_some_and(|(_, e)| e == *ext))
}

fn is_json_filename(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".json")
}

fn delimited_sep(name: &str) -> Option<char> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".csv") {
        Some(',')
    } else if lower.ends_with(".tsv") {
        Some('\t')
    } else {
        None
    }
}

/// Decoded RGBA image attached to an editor tab for Quick Look preview.
pub struct ImagePreview {
    pub texture: Option<egui::TextureHandle>,
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub zoom: f32,
    pub fit: bool,
}

/// Quote-aware CSV/TSV parser supporting `"quoted, ""escaped"" fields"` and CRLF.
pub fn parse_delimited_rows(text: &str, sep: char, max_rows: usize) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.is_empty() {
            in_quotes = true;
        } else if c == sep {
            row.push(std::mem::take(&mut cell));
        } else if c == '\r' || c == '\n' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
            if rows.len() >= max_rows {
                return rows;
            }
        } else {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// Paints a soft horizontal fade toward `bg` along the right edge of an overflowing tab strip.
pub fn paint_right_edge_fade(painter: &egui::Painter, rect: Rect, bg: Color32) {
    let w = 24.0_f32.min(rect.width() * 0.4);
    if w <= 1.0 {
        return;
    }
    let fade_rect = Rect::from_min_max(
        Pos2::new(rect.right() - w, rect.top()),
        Pos2::new(rect.right(), rect.bottom()),
    );
    let clear = Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 0);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(fade_rect.left_top(), clear);
    mesh.colored_vertex(fade_rect.right_top(), bg);
    mesh.colored_vertex(fade_rect.right_bottom(), bg);
    mesh.colored_vertex(fade_rect.left_bottom(), clear);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

#[derive(Clone)]
pub struct CachedChunk {
    pub win_start: u64,
    pub bytes: Vec<u8>,
    pub stamp: Option<(u64, u64)>,
    pub tail_of: u64,
    pub last_used: u64,
}

struct HlCache {
    key: u64,
    /// The laid-out result for this job at one display scale and font texture (see
    /// `fonts::atlas_generation`), so unchanged frames skip layout.
    galley: Option<((u32, u64), Arc<egui::Galley>)>,
}

pub struct EditorDoc {
    pub id: u64,
    pub session_id: String,
    /// Where the file lives, as the user knows it (session name, or "This PC").
    pub origin: String,
    /// `user@host:port` for remote files, empty for local ones.
    pub origin_detail: String,
    pub path: String,
    pub name: String,
    pub content: String,
    saved_hash: u64,
    /// Cached hash of `content`, recomputed only when the document actually changes.
    content_key: u64,
    /// Byte length of `content` when `content_key` was last computed (cheap change detection).
    content_len: usize,
    /// Bounded undo/redo stacks of `(content snapshot, cursor byte offset)`.
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    /// Last "committed" content, so a run of typing coalesces into a single undo entry.
    last_committed: Option<String>,
    /// True while a continuous typing burst is in progress.
    typing: bool,
    pub dirty: bool,
    pub saving: bool,
    pub read_only: bool,
    pub crlf: bool,
    pub size_bytes: usize,
    /// (mtime, size) of the file as last read/written — used to notice outside changes.
    pub stamp: Option<(u64, u64)>,
    /// Set when the file changed behind our back; shown as a banner with choices.
    pub conflict: Option<String>,
    /// Keep reloading while the file grows (tail -f for logs).
    pub follow: bool,
    /// Set when only the last part of a very large file is loaded (total size in bytes).
    pub tail_of: Option<u64>,
    /// Where the loaded window starts inside a huge file.
    pub win_start: u64,
    /// Number of the first line of the loaded window within the whole file (1-based).
    pub line_base: u64,
    /// `false` while `line_base` is only an estimate; the exact count is being worked out.
    pub line_exact: bool,
    /// Known `(byte offset, line number)` pairs at line starts, to count from instead of from 0.
    pub line_marks: Vec<(u64, u64)>,
    /// LRU cache of previously fetched big-file chunks so navigating back skips re-downloading.
    pub chunk_cache: Vec<CachedChunk>,
    chunk_cache_tick: u64,
    pub poll_inflight: bool,
    pub last_poll: Option<std::time::Instant>,
    hl: Option<HlCache>,
    /// (content hash, cursor char index) → (line, col); (content hash) → line count.
    cur_cache: Option<(u64, usize, (usize, usize))>,
    lines_cache: Option<(u64, usize)>,
    syn: Option<syntax::SyntectCache>,
    pending_sel: Option<(usize, usize)>,
    scroll_to_sel: bool,
    pub want_focus: bool,
    /// Scroll position the big map asked for; applied to the scroll area next frame.
    pub pending_scroll_y: Option<f32>,
    /// Scroll offset seen last frame, remembered when the file is closed.
    pub last_scroll_y: f32,
    /// Frame this document was last drawn, to notice it coming back on screen (F6, tab switch).
    last_drawn_frame: u64,
    /// Miniature of the loaded text for the big map: (content hash, rows, per-row width/flag).
    mini: Option<(u64, usize, Vec<(f32, u8)>)>,
    /// Quick Look image preview payload (when non-`None`, renders image viewer instead of text).
    pub image: Option<ImagePreview>,
    /// A PDF, audio/video or binary file shown instead of text.
    pub viewer: Option<crate::viewers::Viewer>,
    /// How the text maps to the file's bytes, kept when saving.
    pub encoding: TextEncoding,
    /// Table view toggle for `.csv` / `.tsv` files.
    pub csv_table_mode: bool,
    csv_cache: Option<(u64, Vec<Vec<String>>)>,
    /// Markdown shown rendered or as text; `None` until chosen, to follow the setting.
    pub md_preview: Option<bool>,
    md: Option<Box<crate::viewers::markdown::MdView>>,
    /// Byte of the text at the top of the rendered view.
    md_top: usize,
    /// Optional transient notice shown in the status bar (`(msg, is_error)`).
    pub status_note: Option<(String, bool)>,
    /// Editor group the tab lives in: 0 = main editor, 1 = the editor opened to the side.
    pub group: u8,
    /// Bookmarked lines (absolute 1-based line numbers, as shown in the gutter).
    pub bookmarks: std::collections::BTreeSet<usize>,
    /// A live read-only view of another tab (same file shown in both editors).
    pub mirror_of: Option<u64>,
    /// `content_key` of the source last copied into this view.
    mirror_key: u64,
}

/// The origin of files on this machine, whichever terminal they were opened from.
pub const THIS_PC: &str = "This PC";

impl EditorDoc {
    pub fn on_this_pc(&self) -> bool {
        self.session_id.is_empty() || self.origin == THIS_PC
    }

    fn is_markdown(&self) -> bool {
        self.viewer.is_none() && self.image.is_none() && self.tail_of.is_none() && crate::viewers::markdown::is_markdown(&self.path)
    }

    fn renders_markdown(&self, settings: &AppSettings) -> bool {
        self.is_markdown() && self.md_preview.unwrap_or(settings.editor_markdown_preview)
    }

    /// Ticks or clears the box of a task list at byte `at`.
    fn toggle_task(&mut self, at: usize) {
        let new = match self.content.get(at..at + 3) {
            Some("[ ]") => "x",
            Some("[x]" | "[X]") => " ",
            _ => return,
        };
        if self.read_only {
            self.status_note = Some(("This view is read-only".into(), false));
            return;
        }
        self.push_undo(at);
        self.content.replace_range(at + 1..at + 2, new);
        self.refresh_key();
        self.commit();
        self.dirty = self.content_key != self.saved_hash;
        self.hl = None;
        self.syn = None;
        self.cur_cache = None;
        self.lines_cache = None;
        self.mini = None;
    }

    pub fn markdown_image(&mut self, ctx: &egui::Context, src: &str, result: Result<egui::ColorImage, String>) {
        if let Some(md) = &mut self.md {
            md.picture_loaded(ctx, src, result);
        }
    }

    /// The folder of the file, written as its system does.
    fn folder(&self) -> String {
        let cut = self.path.rfind(['/', '\\']).unwrap_or(0);
        let dir = &self.path[..cut];
        match dir.strip_prefix('/') {
            Some(win) if self.on_this_pc() => win.replace('/', "\\"),
            _ if dir.is_empty() => "/".to_string(),
            _ => dir.to_string(),
        }
    }

    /// What tells the file apart in a list: its server, unless it is this PC, and its folder.
    fn place(&self) -> String {
        if self.path.starts_with("filter://") {
            "Filtered view".to_string()
        } else if self.mirror_of.is_some() {
            "View of another tab".to_string()
        } else if self.on_this_pc() {
            self.folder()
        } else {
            format!("{}  \u{b7}  {}", self.origin, self.folder())
        }
    }

    fn newlines(&self) -> u64 {
        self.content.bytes().filter(|b| *b == b'\n').count() as u64
    }

    /// Works out the first line number of the window that was just loaded. `old` is the window it
    /// replaced: `(start, end, first line, newlines, exact)`. Windows tile the file exactly, so
    /// moving to the next/previous one keeps the count exact without reading anything.
    fn rebase(&mut self, old: Option<(u64, u64, u64, u64, bool)>) {
        let nl = self.newlines();
        let (start, end) = (self.win_start, self.win_start + self.size_bytes as u64);
        let known = if start == 0 {
            Some(1)
        } else if let Some((os, oe, ob, onl, true)) = old {
            if start == os {
                Some(ob)
            } else if start == oe {
                Some(ob + onl)
            } else if end == os {
                ob.checked_sub(nl).filter(|b| *b >= 1)
            } else {
                None
            }
        } else {
            None
        }
        .or_else(|| self.line_marks.iter().find(|(o, _)| *o == start).map(|(_, l)| *l));
        match known {
            Some(b) => {
                self.line_base = b;
                self.line_exact = true;
                self.line_marks.retain(|(o, _)| *o != start && *o != end);
                self.line_marks.push((start, b));
                self.line_marks.push((end, b + nl));
                if self.line_marks.len() > 96 {
                    self.line_marks.remove(1);
                }
            }
            None => {
                // Estimate from the average line length so the gutter is roughly right at once.
                let avg = (self.size_bytes as u64 / (nl + 1)).max(1);
                self.line_base = 1 + start / avg;
                self.line_exact = false;
            }
        }
    }

    /// Nearest known `(offset, line)` at or before `start`, to count newlines forward from.
    pub fn nearest_mark(&self, start: u64) -> (u64, u64) {
        self.line_marks.iter().filter(|(o, _)| *o <= start).max_by_key(|(o, _)| *o).copied().unwrap_or((0, 1))
    }

    const UNDO_LIMIT: usize = 100;

    /// Recomputes the cached content hash after the document changed.
    fn refresh_key(&mut self) {
        self.content_key = hash_str(&self.content);
        self.content_len = self.content.len();
    }

    pub fn cache_window(
        &mut self,
        win_start: u64,
        bytes: Vec<u8>,
        stamp: Option<(u64, u64)>,
        tail_of: u64,
    ) {
        if bytes.is_empty() {
            return;
        }
        self.chunk_cache_tick = self.chunk_cache_tick.wrapping_add(1);
        let tick = self.chunk_cache_tick;
        if let Some(entry) = self
            .chunk_cache
            .iter_mut()
            .find(|c| c.win_start == win_start)
        {
            entry.bytes = bytes;
            entry.stamp = stamp;
            entry.tail_of = tail_of;
            entry.last_used = tick;
            return;
        }
        if self.chunk_cache.len() >= MAX_CACHED_CHUNKS
            && let Some((oldest_idx, _)) = self
                .chunk_cache
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| c.last_used)
        {
            self.chunk_cache.remove(oldest_idx);
        }
        self.chunk_cache.push(CachedChunk {
            win_start,
            bytes,
            stamp,
            tail_of,
            last_used: tick,
        });
    }

    pub fn cache_current_window(&mut self) {
        let Some(total) = self.tail_of else { return };
        if self.chunk_cache.iter().any(|c| c.win_start == self.win_start) {
            self.chunk_cache_tick = self.chunk_cache_tick.wrapping_add(1);
            let tick = self.chunk_cache_tick;
            if let Some(c) = self.chunk_cache.iter_mut().find(|c| c.win_start == self.win_start) {
                c.last_used = tick;
            }
            return;
        }
        if !self.read_only && !self.content.is_empty() {
            let text = if self.crlf { self.content.replace('\n', "\r\n") } else { self.content.clone() };
            let raw = text_encoding::encode(&text, self.encoding, self.win_start == 0).unwrap_or_else(|_| text.into_bytes());
            self.cache_window(self.win_start, raw, self.stamp, total);
        }
    }

    pub fn find_cached_chunk(&mut self, mv: WindowMove, step: u64) -> Option<CachedChunk> {
        let _total = self.tail_of?;
        let cur = self.win_start;
        let idx = match mv {
            WindowMove::End => return None,
            WindowMove::Start => self.chunk_cache.iter().position(|c| c.win_start == 0),
            WindowMove::Later => {
                let want = cur + self.size_bytes as u64;
                self.chunk_cache
                    .iter()
                    .position(|c| c.win_start == want)
                    .or_else(|| {
                        self.chunk_cache.iter().position(|c| {
                            c.win_start <= want && want < c.win_start + c.bytes.len() as u64
                        })
                    })
            }
            WindowMove::Earlier => {
                if cur == 0 {
                    None
                } else {
                    // Prefer the adjacent cached chunk whose end lines up cleanly with `cur`.
                    let adj = self
                        .chunk_cache
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| {
                            let end = c.win_start + c.bytes.len() as u64;
                            c.win_start < cur
                                && end >= cur.saturating_sub(4096)
                                && end <= cur + 4096
                        })
                        .min_by_key(|(_, c)| {
                            let end = c.win_start + c.bytes.len() as u64;
                            end.abs_diff(cur)
                        })
                        .map(|(i, _)| i);
                    adj.or_else(|| {
                        let target = cur.saturating_sub(step);
                        self.chunk_cache.iter().position(|c| {
                            c.win_start < cur
                                && c.win_start <= target
                                && target < c.win_start + c.bytes.len() as u64
                        })
                    })
                }
            }
            WindowMove::Seek(at) => self.chunk_cache.iter().position(|c| {
                c.win_start <= at && at < c.win_start + c.bytes.len() as u64
            }),
        }?;
        self.chunk_cache_tick = self.chunk_cache_tick.wrapping_add(1);
        let tick = self.chunk_cache_tick;
        let entry = &mut self.chunk_cache[idx];
        entry.last_used = tick;
        Some(entry.clone())
    }

    pub fn clear_chunk_cache(&mut self) {
        self.chunk_cache.clear();
    }

    /// Records the current state (before a mutation) so it can be undone.
    fn push_undo(&mut self, cursor: usize) {
        self.undo.push((self.content.clone(), cursor));
        if self.undo.len() > Self::UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.typing = false;
    }

    /// Commits the current content as the base for the next typing-burst undo entry.
    fn commit(&mut self) {
        self.last_committed = Some(self.content.clone());
    }

    fn restore(&mut self, content: String, cursor: usize) {
        self.content = content;
        let mut c = cursor.min(self.content.len());
        while c > 0 && !self.content.is_char_boundary(c) {
            c -= 1;
        }
        self.pending_sel = Some((c, c));
        self.scroll_to_sel = true;
        self.want_focus = true;
        self.last_committed = Some(self.content.clone());
        self.typing = false;
        self.refresh_key();
        self.dirty = self.content_key != self.saved_hash;
        self.hl = None;
        self.syn = None;
        self.cur_cache = None;
        self.lines_cache = None;
        self.mini = None;
    }

    fn undo(&mut self, cursor: usize) -> bool {
        if let Some((content, saved_cursor)) = self.undo.pop() {
            self.redo.push((self.content.clone(), cursor));
            if self.redo.len() > Self::UNDO_LIMIT {
                self.redo.remove(0);
            }
            self.restore(content, saved_cursor);
            true
        } else {
            false
        }
    }

    fn redo(&mut self, cursor: usize) -> bool {
        if let Some((content, saved_cursor)) = self.redo.pop() {
            self.undo.push((self.content.clone(), cursor));
            if self.undo.len() > Self::UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.restore(content, saved_cursor);
            true
        } else {
            false
        }
    }
}

#[derive(Default)]
pub struct FindState {
    pub open: bool,
    pub replace_open: bool,
    pub query: String,
    pub replace: String,
    pub case_sensitive: bool,
    pub focus: bool,
    pub goto_open: bool,
    pub goto: String,
    pub message: Option<String>,
    /// `(content hash, query, case, count)` so the match count isn't recomputed every frame.
    pub count: Option<(u64, String, bool, usize)>,
}

#[derive(Default)]
pub struct EditorState {
    pub docs: Vec<EditorDoc>,
    pub active: usize,
    pub visible: bool,
    pub find: FindState,
    pub confirm_close: Option<u64>,
    /// Set by the app each frame: editor is shown next to the terminal / a terminal exists.
    pub split: bool,
    pub can_split: bool,
    /// Set when the user starts dragging the editor by its grip: the app picks the column up.
    pub grab: bool,
    /// Large file map (miniature of the loaded part + black not-loaded areas) instead of the slim strip.
    pub map_big: bool,
    pub tab_scroll_x: f32,
    pub tab_scroll_max: f32,
    last_active_tab_id: u64,
    tab_sb_drag: Option<f32>,
    next_id: u64,
    /// Group (0 main, 1 side) that receives newly opened files and the keyboard.
    pub focus_group: u8,
    /// A tab dragged out of the tab strip: the app turns it into a tile drag
    /// so it can be docked anywhere as its own editor.
    pub tear_out: Option<u64>,
    /// Both editors follow each other's cursor by log timestamp.
    pub sync_time: bool,
    /// Timestamp last synced from (doc id, time), so moving within the same second doesn't re-seek.
    pub sync_last: Option<(u64, chrono::NaiveDateTime)>,
    /// Caret (doc, char index) last looked at by the time sync, so the line is only re-read on a move.
    sync_cursor: Option<(u64, usize)>,
    /// Active document id of each group.
    group_active: [u64; 2],
    /// The media tab in front of each group, paused when another tab comes to the front.
    media_front: [Option<u64>; 2],
    /// Tab-strip / find state of the group not currently being drawn.
    side_ui: GroupUi,
}

/// Per-group UI state swapped in while that group is drawn.
#[derive(Default)]
struct GroupUi {
    find: FindState,
    tab_scroll_x: f32,
    tab_scroll_max: f32,
    last_active_tab_id: u64,
    tab_sb_drag: Option<f32>,
}

/// Fast non-cryptographic hash (8 bytes per step) — about 10× quicker than SipHash on big text,
/// which matters because the editor fingerprints the whole document every frame.
fn hash_str(s: &str) -> u64 {
    let b = s.as_bytes();
    let mut h: u64 = 0x9E37_79B9_7F4A_7C15 ^ (b.len() as u64);
    let mut chunks = b.chunks_exact(8);
    for c in &mut chunks {
        let v = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        h = (h ^ v).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        h ^= h >> 32;
    }
    for &x in chunks.remainder() {
        h = (h ^ x as u64).wrapping_mul(0x0100_0000_01B3);
    }
    h ^ (h >> 29)
}

/// 1-based line and column of the character at `char_idx`.
fn line_col(content: &str, char_idx: usize) -> (usize, usize) {
    let (mut ln, mut col) = (1usize, 1usize);
    for ch in content.chars().take(char_idx) {
        if ch == '\n' {
            ln += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (ln, col)
}

impl EditorState {
    pub fn is_active(&self) -> bool {
        self.visible && !self.docs.is_empty()
    }

    /// The side editor exists while at least one tab lives in it.
    pub fn has_side(&self) -> bool {
        self.docs.iter().any(|d| d.group == 1)
    }

    /// Keeps groups coherent: the main group is never empty while the side one
    /// has tabs (they fold back), and `active` names the focused group's tab.
    pub fn normalize_groups(&mut self) {
        self.sync_mirrors();
        if self.docs.is_empty() {
            self.focus_group = 0;
            return;
        }
        if !self.docs.iter().any(|d| d.group == 0) {
            for d in &mut self.docs {
                d.group = 0;
            }
        }
        if !self.has_side() {
            self.focus_group = 0;
        }
        self.active = self.active.min(self.docs.len() - 1);
        // `active` is the authority for its own group (opening / focusing a file sets it).
        let d = &self.docs[self.active];
        self.group_active[d.group as usize] = d.id;
        self.focus_group = d.group;
    }

    /// Makes `group` the focused editor (clicked into, or reached by keyboard).
    pub fn focus_group_tab(&mut self, group: u8) {
        if group == 1 && !self.has_side() {
            return;
        }
        let id = self.group_active[group as usize];
        let idx = self
            .docs
            .iter()
            .position(|d| d.id == id)
            .or_else(|| self.docs.iter().rposition(|d| d.group == group));
        if let Some(i) = idx {
            self.active = i;
            self.focus_group = group;
        }
    }

    /// Shows `id` in the other editor as well, as a live read-only view.
    pub fn mirror_to_other_group(&mut self, id: u64) -> bool {
        let Some(src) = self.docs.iter().find(|d| d.id == id) else { return false };
        let src_id = src.mirror_of.unwrap_or(src.id);
        let Some(src) = self.docs.iter().find(|d| d.id == src_id) else { return false };
        let to = 1 - src.group;
        if let Some(existing) = self.docs.iter().position(|d| d.mirror_of == Some(src_id) && d.group == to) {
            self.active = existing;
            self.focus_group = to;
            self.group_active[to as usize] = self.docs[existing].id;
            return true;
        }
        let (name, origin, detail, sid, path, bytes) = (
            src.name.clone(),
            src.origin.clone(),
            src.origin_detail.clone(),
            src.session_id.clone(),
            src.path.clone(),
            src.content.clone().into_bytes(),
        );
        let prev_focus = self.focus_group;
        self.focus_group = to;
        self.open_remote(sid, (origin, detail), format!("view://{src_id}/{path}"), format!("{name} · view"), bytes, None);
        self.focus_group = prev_focus;
        if let Some(d) = self.docs.last_mut() {
            d.read_only = true;
            d.mirror_of = Some(src_id);
            d.group = to;
            // Markdown: the text here and how it looks there, as it is typed.
            d.md_preview = Some(true);
        }
        if let Some(d) = self.doc_mut(src_id) {
            d.md_preview = Some(false);
        }
        self.active = self.docs.len() - 1;
        self.focus_group = to;
        self.visible = true;
        self.group_active[to as usize] = self.docs[self.active].id;
        self.sync_mirrors();
        true
    }

    /// Copies each source's latest text into its views; drops views whose source closed.
    pub fn sync_mirrors(&mut self) {
        if !self.docs.iter().any(|d| d.mirror_of.is_some()) {
            return;
        }
        let active_id = self.docs.get(self.active).map(|d| d.id);
        let sources: Vec<(u64, u64)> = self.docs.iter().map(|d| (d.id, d.content_key)).collect();
        let mut gone = Vec::new();
        for i in 0..self.docs.len() {
            let Some(src_id) = self.docs[i].mirror_of else { continue };
            let Some(&(_, key)) = sources.iter().find(|(id, _)| *id == src_id) else {
                gone.push(self.docs[i].id);
                continue;
            };
            if self.docs[i].mirror_key == key {
                continue;
            }
            let j = self.docs.iter().position(|d| d.id == src_id).unwrap_or(i);
            let (content, base, exact) = (self.docs[j].content.clone(), self.docs[j].line_base, self.docs[j].line_exact);
            let d = &mut self.docs[i];
            d.content = content;
            d.line_base = base;
            d.line_exact = exact;
            d.size_bytes = d.content.len();
            d.refresh_key();
            d.mirror_key = key;
        }
        if !gone.is_empty() {
            self.docs.retain(|d| !gone.contains(&d.id));
            self.active = active_id
                .and_then(|id| self.docs.iter().position(|d| d.id == id))
                .unwrap_or(0)
                .min(self.docs.len().saturating_sub(1));
            if self.docs.is_empty() {
                self.visible = false;
            }
        }
    }

    /// 1-based line (relative to the loaded text) where the caret of `id` sits.
    pub fn cursor_line(&self, ctx: &egui::Context, id: u64) -> Option<usize> {
        let d = self.docs.iter().find(|d| d.id == id)?;
        let ci = TextEditState::load(ctx, key_id(d.id))?.cursor.char_range()?.primary.index.0;
        let bi = byte_of(&d.content, ci.min(d.content.chars().count()));
        Some(memchr::memchr_iter(b'\n', &d.content.as_bytes()[..bi]).count() + 1)
    }

    /// Time sync: when the caret of the focused editor lands on a line with a new
    /// timestamp, the other editor's active tab scrolls to the same moment.
    pub fn time_sync_tick(&mut self, ctx: &egui::Context) {
        if !self.sync_time || !self.has_side() || self.docs.is_empty() {
            return;
        }
        let lead = &self.docs[self.active.min(self.docs.len() - 1)];
        let lead_id = lead.id;
        let Some(ci) = TextEditState::load(ctx, key_id(lead_id))
            .and_then(|st| st.cursor.char_range())
            .map(|r| r.primary.index.0)
        else {
            return;
        };
        if self.sync_cursor == Some((lead_id, ci)) {
            return;
        }
        self.sync_cursor = Some((lead_id, ci));
        let Some(line) = self.cursor_line_text(ctx, lead_id) else { return };
        let Some(t) = crate::logtime::parse_log_time(line.as_bytes()) else { return };
        if self.sync_last == Some((lead_id, t)) {
            return;
        }
        self.sync_last = Some((lead_id, t));
        let other_group = 1 - self.focus_group.min(1);
        let follow = self.group_active[other_group as usize];
        if follow != lead_id && self.docs.iter().any(|d| d.id == follow && d.group == other_group) {
            self.goto_time_ex(follow, t, false);
        }
    }

    /// Text of the line under the caret (for time sync).
    pub fn cursor_line_text(&self, ctx: &egui::Context, id: u64) -> Option<String> {
        let ln = self.cursor_line(ctx, id)?;
        let d = self.docs.iter().find(|d| d.id == id)?;
        d.content.split('\n').nth(ln - 1).map(str::to_string)
    }

    /// Toggles a bookmark on the caret's line.
    pub fn toggle_bookmark_at_cursor(&mut self, ctx: &egui::Context, id: u64) {
        let Some(ln) = self.cursor_line(ctx, id) else { return };
        if let Some(d) = self.doc_mut(id) {
            let abs = ln + (d.line_base.max(1) - 1) as usize;
            if !d.bookmarks.remove(&abs) {
                d.bookmarks.insert(abs);
            }
        }
    }

    /// Jumps to the next (or previous) bookmark after the caret, wrapping around.
    pub fn jump_bookmark(&mut self, ctx: &egui::Context, id: u64, forward: bool) -> bool {
        let cur = self.cursor_line(ctx, id).unwrap_or(0);
        let Some(d) = self.docs.iter().find(|d| d.id == id) else { return false };
        let off = (d.line_base.max(1) - 1) as usize;
        let total = d.content.split('\n').count();
        // Only bookmarks inside the loaded part of a big file can be reached directly.
        let marks: Vec<usize> = d.bookmarks.iter().copied().filter(|l| *l > off && *l <= off + total).collect();
        let abs = cur + off;
        let target = if forward {
            marks.iter().copied().find(|l| *l > abs).or_else(|| marks.first().copied())
        } else {
            marks.iter().rev().copied().find(|l| *l < abs).or_else(|| marks.last().copied())
        };
        match target {
            Some(t) => {
                self.goto_line(id, t);
                true
            }
            None => false,
        }
    }

    /// Moves a tab to the other editor group and focuses it there.
    pub fn move_to_other_group(&mut self, id: u64) {
        let Some(i) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        let from = self.docs[i].group;
        let to = 1 - from;
        // Moving the only tab of the main editor would just swap sides: no-op.
        if from == 0 && !self.docs.iter().any(|d| d.group == 0 && d.id != id) && !self.has_side() {
            return;
        }
        self.docs[i].group = to;
        self.docs[i].want_focus = true;
        // The group it left shows its next tab.
        if self.group_active[from as usize] == id
            && let Some(j) = self.docs.iter().rposition(|d| d.group == from)
        {
            self.group_active[from as usize] = self.docs[j].id;
        }
        self.group_active[to as usize] = id;
        self.active = i;
        self.focus_group = to;
        self.visible = true;
        self.normalize_groups();
    }

    pub fn doc_mut(&mut self, id: u64) -> Option<&mut EditorDoc> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    /// Opens (or focuses) a remote file. Returns a user-facing note for read-only / odd files.
    /// After an SSH reconnect the files keep working: point them at the new session.
    pub fn remap_session(&mut self, old: &str, new: &str) {
        for d in &mut self.docs {
            if d.session_id == old {
                d.session_id = new.to_owned();
            }
        }
    }

    pub fn open_remote(
        &mut self,
        session_id: String,
        origin: (String, String),
        path: String,
        name: String,
        bytes: Vec<u8>,
        stamp: Option<(u64, u64)>,
    ) -> Option<String> {
        if let Some(idx) = self
            .docs
            .iter()
            .position(|d| d.session_id == session_id && d.path == path)
        {
            self.active = idx;
            self.visible = true;
            return None;
        }
        let size_bytes = bytes.len();
        let encoding = text_encoding::detect(&bytes);
        let (mut text, bad) = text_encoding::decode(&bytes, encoding);
        let (read_only, note) = if bad {
            (true, Some(format!("{name} has bytes that aren't {} — opened read-only; pick its encoding in the status bar", encoding.label())))
        } else if matches!(encoding, TextEncoding::Legacy(_)) {
            (false, Some(format!("{name} isn't UTF-8 — opened as {}", encoding.label())))
        } else {
            (false, None)
        };
        let crlf = text.contains("\r\n");
        if crlf {
            text = text.replace("\r\n", "\n");
        }
        self.next_id += 1;
        let content_len = text.len();
        let content_hash = hash_str(&text);
        let mut doc = EditorDoc {
            id: self.next_id,
            session_id,
            origin: origin.0,
            origin_detail: origin.1,
            path,
            name,
            saved_hash: content_hash,
            content: text,
            content_key: content_hash,
            content_len,
            undo: Vec::new(),
            redo: Vec::new(),
            last_committed: None,
            typing: false,
            dirty: false,
            saving: false,
            read_only,
            crlf,
            size_bytes,
            stamp,
            conflict: None,
            follow: false,
            tail_of: None,
            win_start: 0,
            line_base: 1,
            line_exact: true,
            line_marks: vec![(0, 1)],
            chunk_cache: Vec::new(),
            chunk_cache_tick: 0,
            poll_inflight: false,
            last_poll: None,
            hl: None,
            cur_cache: None,
            lines_cache: None,
            syn: None,
            pending_sel: None,
            scroll_to_sel: false,
            want_focus: true,
            pending_scroll_y: None,
            last_scroll_y: 0.0,
            last_drawn_frame: 0,
            mini: None,
            image: None,
            csv_table_mode: false,
            csv_cache: None,
            md_preview: None,
            md: None,
            md_top: 0,
            status_note: None,
            group: self.focus_group,
            bookmarks: Default::default(),
            mirror_of: None,
            mirror_key: 0,
            viewer: None,
            encoding,
        };
        doc.last_committed = Some(doc.content.clone());
        self.docs.push(doc);
        self.active = self.docs.len() - 1;
        self.visible = true;
        note
    }

    /// Opens (or focuses) an image tab for Quick Look preview.
    #[allow(clippy::too_many_arguments)]
    pub fn open_image(
        &mut self,
        session_id: String,
        origin: (String, String),
        path: String,
        name: String,
        size_bytes: usize,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    ) {
        if let Some(idx) = self
            .docs
            .iter()
            .position(|d| d.session_id == session_id && d.path == path)
        {
            self.active = idx;
            self.visible = true;
            return;
        }
        let mut doc = self.preview_doc(session_id, origin, path, name, size_bytes);
        doc.image = Some(ImagePreview { texture: None, rgba, width, height, zoom: 1.0, fit: true });
        self.docs.push(doc);
        self.active = self.docs.len() - 1;
        self.visible = true;
    }

    /// Opens a PDF, audio/video or binary tab, or focuses the file's tab. With `replace`, a
    /// text tab of the same file turns into the viewer (Show bytes).
    #[allow(clippy::too_many_arguments)]
    pub fn open_viewer(
        &mut self,
        session_id: String,
        origin: (String, String),
        path: String,
        name: String,
        size_bytes: usize,
        viewer: crate::viewers::Viewer,
        replace: bool,
    ) {
        if let Some(idx) = self.docs.iter().position(|d| d.session_id == session_id && d.path == path) {
            self.active = idx;
            self.visible = true;
            if replace {
                let mut doc = self.preview_doc(session_id, origin, path, name, size_bytes);
                let old = &mut self.docs[idx];
                (doc.id, doc.group, doc.last_scroll_y) = (old.id, old.group, 0.0);
                doc.viewer = Some(viewer);
                *old = doc;
            }
            return;
        }
        let mut doc = self.preview_doc(session_id, origin, path, name, size_bytes);
        doc.viewer = Some(viewer);
        self.docs.push(doc);
        self.active = self.docs.len() - 1;
        self.visible = true;
    }

    /// A read-only tab with no text, for the image and file viewers.
    fn preview_doc(&mut self, session_id: String, origin: (String, String), path: String, name: String, size_bytes: usize) -> EditorDoc {
        self.next_id += 1;
        EditorDoc {
            id: self.next_id,
            session_id,
            origin: origin.0,
            origin_detail: origin.1,
            path,
            name,
            content: String::new(),
            saved_hash: 0,
            content_key: 0,
            content_len: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            last_committed: None,
            typing: false,
            dirty: false,
            saving: false,
            read_only: true,
            crlf: false,
            size_bytes,
            stamp: None,
            conflict: None,
            follow: false,
            tail_of: None,
            win_start: 0,
            line_base: 1,
            line_exact: true,
            line_marks: vec![(0, 1)],
            chunk_cache: Vec::new(),
            chunk_cache_tick: 0,
            poll_inflight: false,
            last_poll: None,
            hl: None,
            cur_cache: None,
            lines_cache: None,
            syn: None,
            pending_sel: None,
            scroll_to_sel: false,
            want_focus: false,
            pending_scroll_y: None,
            last_scroll_y: 0.0,
            last_drawn_frame: 0,
            mini: None,
            image: None,
            csv_table_mode: false,
            csv_cache: None,
            md_preview: None,
            md: None,
            md_top: 0,
            status_note: None,
            group: self.focus_group,
            bookmarks: Default::default(),
            mirror_of: None,
            mirror_key: 0,
            viewer: None,
            encoding: TextEncoding::default(),
        }
    }

    /// Shows a binary tab's bytes as text instead (read-only when they aren't text).
    pub fn hex_to_text(&mut self, id: u64) -> Result<(), String> {
        let Some(d) = self.doc_mut(id) else { return Ok(()) };
        let Some(crate::viewers::Viewer::Hex(h)) = &d.viewer else { return Ok(()) };
        if h.truncated() {
            return Err("Too big to show as text".into());
        }
        let bytes = h.bytes().to_vec();
        let encoding = text_encoding::detect(&bytes);
        let (mut text, bad) = text_encoding::decode(&bytes, encoding);
        d.crlf = text.contains("\r\n");
        if d.crlf {
            text = text.replace("\r\n", "\n");
        }
        let hash = hash_str(&text);
        d.viewer = None;
        d.encoding = encoding;
        d.read_only = bad || text_encoding::looks_binary(&bytes);
        d.size_bytes = bytes.len();
        d.saved_hash = hash;
        d.content_key = hash;
        d.content_len = text.len();
        d.last_committed = Some(text.clone());
        d.content = text;
        d.dirty = false;
        Ok(())
    }

    /// Jumps to a 1-based line number in document `id` and scrolls it into view.
    pub fn goto_line(&mut self, id: u64, line: usize) {
        let Some(d) = self.doc_mut(id) else { return };
        let rel = line.saturating_sub((d.line_base.max(1) - 1) as usize).max(1);
        let mut off = 0usize;
        for (i, l) in d.content.split_inclusive('\n').enumerate() {
            if i + 1 >= rel {
                break;
            }
            off += l.len();
        }
        let off = off.min(d.content.len());
        d.md_preview = Some(false);
        d.pending_sel = Some((off, off));
        d.scroll_to_sel = true;
        d.want_focus = true;
    }

    /// Selects the first line at or after `target` in a document held whole in memory.
    pub fn goto_time(&mut self, id: u64, target: chrono::NaiveDateTime) -> bool {
        self.goto_time_ex(id, target, true)
    }

    /// Like `goto_time`; with `focus = false` the other editor keeps the keyboard (time sync).
    pub fn goto_time_ex(&mut self, id: u64, target: chrono::NaiveDateTime, focus: bool) -> bool {
        let Some(d) = self.doc_mut(id) else { return false };
        let mut off = 0usize;
        for l in d.content.split_inclusive('\n') {
            if crate::logtime::parse_log_time(l.as_bytes()).is_some_and(|t| t >= target) {
                d.pending_sel = Some((off, off));
                d.scroll_to_sel = true;
                d.want_focus = focus;
                return true;
            }
            off += l.len();
        }
        false
    }

    /// A read-only tab holding the result of a filter (not a file on disk or on a server).
    pub fn open_filtered(&mut self, name: String, text: String) {
        let path = format!("filter://{name}");
        if let Some(idx) = self.docs.iter().position(|d| d.path == path) {
            self.docs.remove(idx);
        }
        let n = text.len();
        self.open_remote(String::new(), ("Filter".into(), String::new()), path, name, text.into_bytes(), None);
        if let Some(d) = self.docs.last_mut() {
            d.read_only = true;
            d.size_bytes = n;
        }
    }

    /// Key under which a file's last position is remembered; `None` for files that aren't real ones.
    pub fn position_key(d: &EditorDoc) -> Option<String> {
        (!d.path.starts_with("filter://")).then(|| format!("{}|{}", d.origin_detail, d.path))
    }

    pub fn close_doc(&mut self, id: u64) {
        if let Some(idx) = self.docs.iter().position(|d| d.id == id) {
            self.docs.remove(idx);
            if self.active >= self.docs.len() {
                self.active = self.docs.len().saturating_sub(1);
            } else if idx < self.active {
                self.active -= 1;
            }
        }
        if self.docs.is_empty() {
            self.visible = false;
        }
        self.confirm_close = None;
    }

    /// Replaces a document's text with freshly read bytes (reload / follow).
    /// Marks a freshly opened document as the tail of a huge file: read-only, parked at the end.
    pub fn mark_tail(&mut self, session_id: &str, path: &str, total: u64, win_start: u64) {
        if let Some(d) = self
            .docs
            .iter_mut()
            .find(|d| d.session_id == session_id && d.path == path)
        {
            d.tail_of = Some(total);
            d.win_start = win_start;
            d.rebase(None);
            // Editable unless the window holds bytes that are not text (saving would damage them).
            d.read_only = d.content.contains('\u{FFFD}');
            d.cache_current_window();
            let end = d.content.len();
            d.pending_sel = Some((end, end));
            d.scroll_to_sel = true;
        }
    }

    pub fn reload(
        &mut self,
        id: u64,
        bytes: Vec<u8>,
        stamp: Option<(u64, u64)>,
        tail_of: Option<u64>,
        win_start: u64,
        to_end: bool,
    ) {
        let Some(d) = self.doc_mut(id) else { return };
        let moved = tail_of.is_some() && d.win_start != win_start;
        let old = (d.win_start, d.win_start + d.size_bytes as u64, d.line_base, d.newlines(), d.line_exact);
        d.tail_of = tail_of;
        d.win_start = win_start;
        let (mut text, bad) = text_encoding::decode(&bytes, d.encoding);
        if tail_of.is_some() {
            d.read_only = bad;
        } else if d.tail_of.is_some() {
            d.read_only = false;
        } else if bad {
            // Bytes the chosen encoding can't read would be lost on save.
            d.read_only = true;
        }
        d.crlf = text.contains("\r\n");
        if d.crlf {
            text = text.replace("\r\n", "\n");
        }
        d.size_bytes = bytes.len();
        if let Some(total) = tail_of {
            d.cache_window(win_start, bytes.clone(), stamp, total);
        }
        let content_hash = hash_str(&text);
        d.saved_hash = content_hash;
        d.content = text;
        d.content_key = content_hash;
        d.content_len = d.content.len();
        d.undo.clear();
        d.redo.clear();
        d.last_committed = Some(d.content.clone());
        d.typing = false;
        d.dirty = false;
        d.conflict = None;
        d.stamp = stamp;
        d.hl = None;
        d.syn = None;
        d.cur_cache = None;
        d.lines_cache = None;
        d.mini = None;
        if tail_of.is_some() {
            d.rebase(Some(old));
        } else {
            d.line_base = 1;
            d.line_exact = true;
        }
        if to_end {
            let end = d.content.len();
            d.pending_sel = Some((end, end));
            d.scroll_to_sel = true;
        } else if moved {
            d.pending_sel = Some((0, 0));
            d.scroll_to_sel = true;
        }
    }

    /// Selects `[from, to)` of the raw window bytes (as read from the file) in document `id`.
    pub fn select_bytes(&mut self, id: u64, bytes: &[u8], from: usize, to: usize) {
        let Some(d) = self.doc_mut(id) else { return };
        if to > bytes.len() || from > to {
            return;
        }
        // The text had CRLF folded to LF, so offsets shrink by the CRs before them.
        let fold = |upto: usize| {
            if d.crlf {
                bytes[..upto].windows(2).filter(|w| w == b"\r\n").count()
            } else {
                0
            }
        };
        let (a, b) = (from - fold(from), to - fold(to));
        if b <= d.content.len() {
            d.pending_sel = Some((a, b));
            d.scroll_to_sel = true;
            d.want_focus = true;
        }
    }

    /// The background count finished: line `base` starts at byte `at`.
    pub fn set_line_base(&mut self, id: u64, at: u64, base: u64) {
        let Some(d) = self.doc_mut(id) else { return };
        d.line_marks.retain(|(o, _)| *o != at);
        d.line_marks.push((at, base));
        if d.win_start == at && d.tail_of.is_some() {
            d.line_base = base;
            d.line_exact = true;
        }
    }

    pub fn mark_saved(
        &mut self,
        id: u64,
        saved_content_hash: u64,
        stamp: Option<(u64, u64)>,
        window: Option<(u64, u64)>,
    ) {
        if let Some(d) = self.doc_mut(id) {
            d.clear_chunk_cache();
            if let Some((len, total)) = window {
                d.size_bytes = len as usize;
                d.tail_of = Some(total);
                // Lines may have been added or removed: marks past this window are stale.
                let start = d.win_start;
                d.line_marks.retain(|(o, _)| *o <= start);
                if d.line_exact {
                    let (b, nl) = (d.line_base, d.newlines());
                    d.line_marks.push((start + len, b + nl));
                }
            }
            if stamp.is_some() {
                d.stamp = stamp;
            }
            d.conflict = None;
            d.saving = false;
            d.saved_hash = saved_content_hash;
            d.dirty = d.content_key != d.saved_hash;
        }
    }
}

/// Applies the extension's save-time rules and returns `(bytes_to_write, content_hash)`.
/// The bytes are in the doc's encoding; errs when that encoding can't hold the text.
pub fn prepare_save(doc: &mut EditorDoc, rule: &EditorRule) -> Result<(Vec<u8>, u64), String> {
    if rule.trim_trailing_ws {
        let trimmed: Vec<&str> = doc.content.split('\n').map(|l| l.trim_end_matches([' ', '\t'])).collect();
        let joined = trimmed.join("\n");
        if joined != doc.content {
            doc.content = joined;
        }
    }
    if rule.final_newline && !doc.content.is_empty() && !doc.content.ends_with('\n') {
        doc.content.push('\n');
    }
    doc.refresh_key();
    doc.last_committed = Some(doc.content.clone());
    doc.typing = false;
    let hash = doc.content_key;
    let out = if doc.crlf {
        doc.content.replace('\n', "\r\n")
    } else {
        doc.content.clone()
    };
    // A window in the middle of a big file has no byte order mark to write.
    let bytes = text_encoding::encode(&out, doc.encoding, doc.tail_of.is_none() || doc.win_start == 0)?;
    Ok((bytes, hash))
}

pub fn rule_key(file_name: &str) -> String {
    let lower = file_name.to_lowercase();
    match lower.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_string(),
        _ => lower.trim_start_matches('.').to_string(),
    }
}

// ───────────────────────── text helpers (byte offsets) ─────────────────────────

fn byte_of(s: &str, ci: usize) -> usize {
    s.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(s.len())
}
fn char_of(s: &str, bi: usize) -> usize {
    s[..bi.min(s.len())].chars().count()
}

/// Current cursor byte offset in `content`, read from the egui text-edit state.
fn cursor_byte(ctx: &egui::Context, te_id: Id, content: &str) -> usize {
    TextEditState::load(ctx, te_id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| byte_of(content, r.primary.index.0))
        .unwrap_or(0)
}
fn line_start(s: &str, bi: usize) -> usize {
    s[..bi].rfind('\n').map(|p| p + 1).unwrap_or(0)
}
fn line_end(s: &str, bi: usize) -> usize {
    s[bi..].find('\n').map(|p| bi + p).unwrap_or(s.len())
}

/// Byte range covering every line touched by the selection `[a, b]`.
fn block_of(s: &str, a: usize, b: usize) -> (usize, usize) {
    let end_ref = if b > a && s[..b].ends_with('\n') { b - 1 } else { b };
    (line_start(s, a), line_end(s, end_ref))
}

#[derive(Clone, Copy)]
enum Op {
    Indent,
    Outdent,
    Newline,
    ToggleComment,
    Duplicate,
    DeleteLine,
    MoveUp,
    MoveDown,
}

fn apply_op(
    content: &mut String,
    op: Op,
    sel: (usize, usize),
    rule: &EditorRule,
    comment: Option<&str>,
) -> Option<(usize, usize)> {
    let (a, b) = (sel.0.min(sel.1), sel.0.max(sel.1));
    let tw = rule.tab_width.clamp(1, 16) as usize;
    let unit = if rule.use_spaces { " ".repeat(tw) } else { "\t".to_string() };
    match op {
        Op::Indent => {
            if a == b {
                let col = char_of(content, a) - char_of(content, line_start(content, a));
                let ins = if rule.use_spaces { " ".repeat(tw - col % tw) } else { "\t".to_string() };
                content.insert_str(a, &ins);
                Some((a + ins.len(), a + ins.len()))
            } else {
                let (bs, be) = block_of(content, a, b);
                let new: String = content[bs..be]
                    .split('\n')
                    .map(|l| if l.is_empty() { String::new() } else { format!("{unit}{l}") })
                    .collect::<Vec<_>>()
                    .join("\n");
                let len = new.len();
                content.replace_range(bs..be, &new);
                Some((bs, bs + len))
            }
        }
        Op::Outdent => {
            let (bs, be) = block_of(content, a, b);
            let new: String = content[bs..be]
                .split('\n')
                .map(|l| {
                    if let Some(r) = l.strip_prefix('\t') {
                        r.to_string()
                    } else {
                        let n = l.chars().take(tw).take_while(|c| *c == ' ').count();
                        l[n..].to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let len = new.len();
            content.replace_range(bs..be, &new);
            if a == b {
                let p = (bs + len).min(content.len());
                let ls = line_start(content, p.min(a));
                let _ = ls;
                Some((p.min(line_end(content, bs)), p.min(line_end(content, bs))))
            } else {
                Some((bs, bs + len))
            }
        }
        Op::Newline => {
            let ls = line_start(content, a);
            let indent: String = if rule.auto_indent {
                content[ls..a].chars().take_while(|c| *c == ' ' || *c == '\t').collect()
            } else {
                String::new()
            };
            let before = content[..a].chars().next_back();
            let after = content[b..].chars().next();
            let opens = rule.auto_indent && matches!(before, Some('{') | Some('[') | Some('(') | Some(':'));
            let mut ins = String::from("\n");
            ins.push_str(&indent);
            let mut caret = 0;
            if opens {
                ins.push_str(&unit);
                caret = ins.len();
                if matches!((before, after), (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')'))) {
                    ins.push('\n');
                    ins.push_str(&indent);
                }
            } else {
                caret = caret.max(ins.len());
            }
            content.replace_range(a..b, &ins);
            Some((a + caret, a + caret))
        }
        Op::ToggleComment => {
            let prefix = comment?;
            let (bs, be) = block_of(content, a, b);
            let lines: Vec<&str> = content[bs..be].split('\n').collect();
            let all = lines
                .iter()
                .filter(|l| !l.trim().is_empty())
                .all(|l| l.trim_start().starts_with(prefix));
            let min_indent = lines
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.len() - l.trim_start().len())
                .min()
                .unwrap_or(0);
            let new: String = lines
                .iter()
                .map(|l| {
                    if l.trim().is_empty() {
                        l.to_string()
                    } else if all {
                        let ind = l.len() - l.trim_start().len();
                        let rest = &l[ind..][prefix.len()..];
                        let rest = rest.strip_prefix(' ').unwrap_or(rest);
                        format!("{}{}", &l[..ind], rest)
                    } else {
                        format!("{}{} {}", &l[..min_indent], prefix, &l[min_indent..])
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let len = new.len();
            content.replace_range(bs..be, &new);
            Some((bs, bs + len))
        }
        Op::Duplicate => {
            let (bs, be) = block_of(content, a, b);
            let block = content[bs..be].to_string();
            content.insert_str(be, &format!("\n{block}"));
            Some((a + block.len() + 1, b + block.len() + 1))
        }
        Op::DeleteLine => {
            let (bs, be) = block_of(content, a, b);
            if be < content.len() {
                content.replace_range(bs..be + 1, "");
                Some((bs, bs))
            } else if bs > 0 {
                content.replace_range(bs - 1..be, "");
                Some((bs - 1, bs - 1))
            } else {
                content.clear();
                Some((0, 0))
            }
        }
        Op::MoveUp => {
            let (bs, be) = block_of(content, a, b);
            if bs == 0 {
                return None;
            }
            let ps = line_start(content, bs - 1);
            let prev = content[ps..bs - 1].to_string();
            let block = content[bs..be].to_string();
            content.replace_range(ps..be, &format!("{block}\n{prev}"));
            let shift = prev.len() + 1;
            Some((a - shift, b - shift))
        }
        Op::MoveDown => {
            let (bs, be) = block_of(content, a, b);
            if be >= content.len() {
                return None;
            }
            let ne = line_end(content, be + 1);
            let next = content[be + 1..ne].to_string();
            let block = content[bs..be].to_string();
            content.replace_range(bs..ne, &format!("{next}\n{block}"));
            let shift = next.len() + 1;
            Some((a + shift, b + shift))
        }
    }
}

#[cfg(test)]
fn find_in(content: &str, query: &str, from: usize, case: bool, forward: bool) -> Option<(usize, usize)> {
    find_in_wrap(content, query, from, case, forward, true)
}

/// ASCII case-insensitive byte equality (only A-Z/a-z fold; other bytes match exactly, matching
/// the previous `to_ascii_lowercase()` semantics without cloning the whole document).
#[inline]
fn ascii_ci_eq(a: u8, b: u8) -> bool {
    a == b || (a.is_ascii_alphabetic() && b.is_ascii_alphabetic() && (a | 0x20) == (b | 0x20))
}

/// Finds `needle` in `hay[from..]` case-insensitively (ASCII), returning the byte index.
fn find_ci(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let n = needle.len();
    if n == 0 || hay.len() < n {
        return None;
    }
    let first = needle[0];
    let (lo, hi) = if first.is_ascii_uppercase() {
        (first.to_ascii_lowercase(), first)
    } else if first.is_ascii_lowercase() {
        (first, first.to_ascii_uppercase())
    } else {
        (first, first)
    };
    let limit = hay.len() - n + 1;
    let mut from = from;
    while from < limit {
        let pos = from + memchr::memchr2(lo, hi, &hay[from..limit])?;
        if needle.iter().enumerate().all(|(i, &b)| ascii_ci_eq(hay[pos + i], b)) {
            return Some(pos);
        }
        from = pos + 1;
    }
    None
}

/// Finds `needle` in `hay[..end]` case-insensitively (ASCII), returning the rightmost byte index.
fn rfind_ci(hay: &[u8], needle: &[u8], end: usize) -> Option<usize> {
    let n = needle.len();
    let end = end.min(hay.len());
    if n == 0 || end < n {
        return None;
    }
    let first = needle[0];
    let (lo, hi) = if first.is_ascii_uppercase() {
        (first.to_ascii_lowercase(), first)
    } else if first.is_ascii_lowercase() {
        (first, first.to_ascii_uppercase())
    } else {
        (first, first)
    };
    let mut cursor = end - n + 1;
    while cursor > 0 {
        let pos = memchr::memrchr2(lo, hi, &hay[..cursor])?;
        if needle.iter().enumerate().all(|(i, &b)| ascii_ci_eq(hay[pos + i], b)) {
            return Some(pos);
        }
        cursor = pos;
    }
    None
}

/// Like `find_in`; with `wrap=false` it stops at the start/end of `content`.
fn find_in_wrap(
    content: &str,
    query: &str,
    from: usize,
    case: bool,
    forward: bool,
    wrap: bool,
) -> Option<(usize, usize)> {
    if query.is_empty() {
        return None;
    }
    let hay = content.as_bytes();
    let needle = query.as_bytes();
    let from = from.min(content.len());
    let hit = if forward {
        let from = (from..=content.len()).find(|i| content.is_char_boundary(*i)).unwrap_or(content.len());
        if case {
            content[from..]
                .find(query)
                .map(|p| p + from)
                .or_else(|| if wrap { content.find(query) } else { None })
        } else {
            find_ci(hay, needle, from).or_else(|| if wrap { find_ci(hay, needle, 0) } else { None })
        }
    } else {
        let to = (0..=from).rev().find(|i| content.is_char_boundary(*i)).unwrap_or(0);
        if case {
            content[..to]
                .rfind(query)
                .or_else(|| if wrap { content.rfind(query) } else { None })
        } else {
            rfind_ci(hay, needle, to)
                .or_else(|| if wrap { rfind_ci(hay, needle, content.len()) } else { None })
        }
    };
    hit.map(|p| (p, p + query.len()))
}

fn count_matches(content: &str, query: &str, case: bool) -> usize {
    if query.is_empty() {
        return 0;
    }
    if case {
        content.matches(query).count()
    } else {
        let hay = content.as_bytes();
        let needle = query.as_bytes();
        let mut count = 0;
        let mut from = 0;
        while let Some(p) = find_ci(hay, needle, from) {
            count += 1;
            from = p + needle.len();
        }
        count
    }
}

fn replace_all(content: &str, query: &str, with: &str, case: bool) -> (String, usize) {
    if query.is_empty() {
        return (content.to_string(), 0);
    }
    let hay = content.as_bytes();
    let needle = query.as_bytes();
    let mut out = String::with_capacity(content.len());
    let mut last = 0;
    let mut n = 0;
    let mut from = 0;
    loop {
        let p = if case {
            content[from..].find(query).map(|p| from + p)
        } else {
            find_ci(hay, needle, from)
        };
        match p {
            Some(s) => {
                out.push_str(&content[last..s]);
                out.push_str(with);
                last = s + query.len();
                from = last;
                n += 1;
            }
            None => break,
        }
    }
    out.push_str(&content[last..]);
    (out, n)
}

// ───────────────────────────────── UI ─────────────────────────────────

/// Colour of a file's origin: the owning SSH session's colour, muted for local files.
fn origin_color(theme: &AppTheme, d: &EditorDoc) -> Color32 {
    if d.on_this_pc() {
        theme.fg_muted
    } else {
        theme.session_color(&d.session_id)
    }
}

fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (255.0 * a.clamp(0.0, 1.0)) as u8)
}

fn text_button(ui: &mut Ui, label: &str, primary: bool, enabled: bool, theme: &AppTheme) -> bool {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(12.0),
        theme.fg_primary,
    );
    let size = Vec2::new(galley.size().x + 22.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(
        size,
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hovered = resp.hovered() && enabled;
    let (fill, ink) = if primary && enabled {
        (
            if hovered { theme.accent.gamma_multiply(0.9) } else { theme.accent },
            theme.on_accent(),
        )
    } else {
        (
            if hovered { alpha(theme.fg_primary, 0.10) } else { alpha(theme.fg_primary, 0.05) },
            if enabled { theme.fg_primary } else { theme.fg_muted.gamma_multiply(0.6) },
        )
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    ui.painter().galley_with_override_text_color(
        Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    resp.on_hover_cursor(if enabled { CursorIcon::PointingHand } else { CursorIcon::Default })
        .clicked()
        && enabled
}

fn chip(ui: &mut Ui, label: &str, theme: &AppTheme) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(11.0), theme.fg_muted);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 16.0, 20.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), alpha(theme.fg_primary, 0.08));
    }
    let col = if resp.hovered() { theme.fg_primary } else { theme.fg_muted };
    ui.painter().galley_with_override_text_color(
        Pos2::new(rect.left() + 8.0, rect.center().y - galley.size().y * 0.5),
        galley,
        col,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn header_icon_btn(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    tooltip: &str,
    active: bool,
    enabled: bool,
    theme: &AppTheme,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(28.0, 26.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hovered = resp.hovered() && enabled;
    let fill = if active {
        alpha(theme.accent, 0.16)
    } else if hovered {
        alpha(theme.fg_primary, 0.10)
    } else {
        alpha(theme.fg_primary, 0.045)
    };
    let ink = if !enabled {
        theme.fg_muted.gamma_multiply(0.45)
    } else if active {
        theme.accent
    } else if hovered {
        theme.fg_primary
    } else {
        theme.fg_muted
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(7), fill);
    if active {
        p.rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(1.0, alpha(theme.accent, 0.55)),
            StrokeKind::Inside,
        );
    }
    atlas.paint_colored(
        p,
        icon,
        Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
        ink,
    );
    resp.on_hover_cursor(if enabled { CursorIcon::PointingHand } else { CursorIcon::Default })
        .on_hover_text(tooltip)
}

fn header_dots_btn(ui: &mut Ui, tooltip: &str, live_dot: bool, theme: &AppTheme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 26.0), Sense::click());
    let hovered = resp.hovered();
    let open = egui::Popup::is_id_open(ui.ctx(), resp.id);
    let p = ui.painter();
    let fill = if open || hovered {
        alpha(theme.fg_primary, 0.10)
    } else {
        alpha(theme.fg_primary, 0.045)
    };
    let ink = if open || hovered { theme.fg_primary } else { theme.fg_muted };
    p.rect_filled(rect, CornerRadius::same(7), fill);
    for dx in [-4.5_f32, 0.0, 4.5] {
        p.circle_filled(rect.center() + Vec2::new(dx, 0.0), 1.35, ink);
    }
    if live_dot {
        p.circle_filled(
            Pos2::new(rect.right() - 4.5, rect.top() + 4.5),
            2.3,
            theme.status_ok,
        );
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn header_chevron_btn(
    ui: &mut Ui,
    forward: bool,
    enabled: bool,
    tooltip: &str,
    theme: &AppTheme,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(24.0, 26.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hovered = resp.hovered() && enabled;
    let p = ui.painter();
    p.rect_filled(
        rect,
        CornerRadius::same(7),
        if hovered {
            alpha(theme.fg_primary, 0.10)
        } else {
            alpha(theme.fg_primary, 0.045)
        },
    );
    let col = if !enabled {
        theme.fg_muted.gamma_multiply(0.38)
    } else if hovered {
        theme.fg_primary
    } else {
        theme.fg_muted
    };
    let c = rect.center();
    let dx = if forward { 2.0 } else { -2.0 };
    let pts = [
        Pos2::new(c.x - dx, c.y - 4.0),
        Pos2::new(c.x + dx, c.y),
        Pos2::new(c.x - dx, c.y + 4.0),
    ];
    p.line_segment([pts[0], pts[1]], Stroke::new(1.5, col));
    p.line_segment([pts[1], pts[2]], Stroke::new(1.5, col));
    resp.on_hover_cursor(if enabled { CursorIcon::PointingHand } else { CursorIcon::Default })
        .on_hover_text(tooltip)
}

fn header_live_pill(ui: &mut Ui, theme: &AppTheme) -> bool {
    let galley = ui
        .painter()
        .layout_no_wrap("Live".to_string(), FontId::proportional(11.5), theme.status_ok);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 22.0, 26.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    p.rect_filled(
        rect,
        CornerRadius::same(7),
        theme.status_ok.gamma_multiply(if hovered { 0.22 } else { 0.14 }),
    );
    p.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0, theme.status_ok.gamma_multiply(0.55)),
        StrokeKind::Inside,
    );
    p.circle_filled(Pos2::new(rect.left() + 9.0, rect.center().y), 2.8, theme.status_ok);
    p.galley_with_override_text_color(
        Pos2::new(rect.left() + 15.0, rect.center().y - galley.size().y * 0.5),
        galley,
        theme.status_ok,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Following live changes — click to pause")
        .clicked()
}

fn format_active_json(ctx: &egui::Context, d: &mut EditorDoc) {
    match serde_json::from_str::<serde_json::Value>(&d.content) {
        Ok(val) => {
            if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                let cursor = cursor_byte(ctx, key_id(d.id), &d.content);
                d.push_undo(cursor);
                d.content = pretty;
                d.refresh_key();
                d.commit();
                d.dirty = d.content_key != d.saved_hash;
                d.hl = None;
                d.syn = None;
                d.cur_cache = None;
                d.lines_cache = None;
                d.mini = None;
                d.status_note = Some(("Formatted JSON".to_string(), false));
            }
        }
        Err(err) => {
            d.status_note = Some((format!("Invalid JSON: {err}"), true));
        }
    }
}

/// Switches Markdown between its text and how it looks, at the same place.
fn set_md_preview(d: &mut EditorDoc, on: bool, settings: &AppSettings, ctx: &egui::Context) {
    if d.renders_markdown(settings) == on {
        return;
    }
    d.md_preview = Some(on);
    d.pending_scroll_y = Some(d.last_scroll_y);
    d.want_focus = !on;
    if on {
        ctx.memory_mut(|m| m.surrender_focus(key_id(d.id)));
    }
}

fn byte_of_line(text: &str, line: usize) -> usize {
    text.split_inclusive('\n').take(line).map(str::len).sum()
}

fn key_id(doc_id: u64) -> Id {
    Id::unique(("ams_editor_text", doc_id))
}

/// Renders the editor card filling `ui`'s available rect.
/// Draws one editor group: only its tabs are visible to `render_editor`, and
/// its own tab strip / find state is swapped in for the duration.
#[allow(clippy::too_many_arguments)]
pub fn render_editor_group(
    ui: &mut Ui,
    ed: &mut EditorState,
    group: u8,
    theme: &AppTheme,
    settings: &AppSettings,
    atlas: &PixelIconAtlas,
    allow_keys: bool,
    actions: &mut Vec<AppAction>,
) {
    ed.normalize_groups();
    if !ed.docs.iter().any(|d| d.group == group) {
        return;
    }
    if group == 0 {
        ed.time_sync_tick(ui.ctx());
    }
    let focus_id = ed.docs.get(ed.active).map(|d| d.id);
    let all = std::mem::take(&mut ed.docs);
    let (mine, others): (Vec<_>, Vec<_>) = all.into_iter().partition(|d| d.group == group);
    ed.docs = mine;
    let want = ed.group_active[group as usize];
    ed.active = ed.docs.iter().position(|d| d.id == want).unwrap_or(ed.docs.len() - 1);
    {
        let front = ed.docs[ed.active].id;
        if let Some(prev) = ed.media_front[group as usize].filter(|p| *p != front)
            && let Some(crate::viewers::Viewer::Media(m, _)) = ed.docs.iter_mut().find(|d| d.id == prev).and_then(|d| d.viewer.as_mut())
        {
            m.pause();
        }
        ed.media_front[group as usize] = matches!(ed.docs[ed.active].viewer, Some(crate::viewers::Viewer::Media(..))).then_some(front);
    }
    if group == 1 {
        swap_group_ui(ed);
    }
    let frame_rect = ui.max_rect();
    let show_focus = ed.has_side() && ed.focus_group == group;
    // A "save changes?" prompt belongs to the group holding that tab.
    let parked = ed.confirm_close.filter(|id| !ed.docs.iter().any(|d| d.id == *id));
    if parked.is_some() {
        ed.confirm_close = None;
    }
    ui.push_id(("ams_editor_group", group), |ui| {
        render_editor(ui, ed, theme, settings, atlas, allow_keys, actions);
    });
    if parked.is_some() && ed.confirm_close.is_none() {
        ed.confirm_close = parked;
    }
    if show_focus {
        // Same faint focus cue as split terminals: which editor gets typing / new files.
        ui.painter().rect_stroke(
            frame_rect.shrink(0.5),
            CornerRadius::same(16),
            Stroke::new(1.0, theme.accent.gamma_multiply(0.30)),
            StrokeKind::Inside,
        );
    }
    if group == 1 {
        swap_group_ui(ed);
    }
    let now_active = ed.docs.get(ed.active).map(|d| d.id);
    let mine = std::mem::take(&mut ed.docs);
    ed.docs = if group == 0 { mine.into_iter().chain(others).collect() } else { others.into_iter().chain(mine).collect() };
    if let Some(id) = now_active {
        ed.group_active[group as usize] = id;
    }
    // Keep `active` on the focused group's tab (it may have changed if this group is focused).
    let keep = if ed.focus_group == group { now_active } else { focus_id };
    ed.active = keep
        .and_then(|id| ed.docs.iter().position(|d| d.id == id))
        .unwrap_or(0)
        .min(ed.docs.len().saturating_sub(1));
}

fn swap_group_ui(ed: &mut EditorState) {
    let g = &mut ed.side_ui;
    std::mem::swap(&mut ed.find, &mut g.find);
    std::mem::swap(&mut ed.tab_scroll_x, &mut g.tab_scroll_x);
    std::mem::swap(&mut ed.tab_scroll_max, &mut g.tab_scroll_max);
    std::mem::swap(&mut ed.last_active_tab_id, &mut g.last_active_tab_id);
    std::mem::swap(&mut ed.tab_sb_drag, &mut g.tab_sb_drag);
}

pub fn render_editor(
    ui: &mut Ui,
    ed: &mut EditorState,
    theme: &AppTheme,
    settings: &AppSettings,
    atlas: &PixelIconAtlas,
    allow_keys: bool,
    actions: &mut Vec<AppAction>,
) {
    if ed.docs.is_empty() {
        return;
    }
    ed.active = ed.active.min(ed.docs.len() - 1);
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    let painter = ui.painter().clone();
    let radius = CornerRadius::same(16);
    painter.add(
        egui::Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(if theme.is_dark_ui { 165 } else { 52 }),
        }
        .as_shape(rect, radius),
    );
    painter.rect_filled(rect, radius, theme.bg_terminal);
    painter.line_segment(
        [
            Pos2::new(rect.left() + 18.0, rect.top() + 0.5),
            Pos2::new(rect.right() - 18.0, rect.top() + 0.5),
        ],
        Stroke::new(
            1.0,
            Color32::from_white_alpha(if theme.is_dark_ui { 24 } else { 150 }),
        ),
    );
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, theme.border),
        StrokeKind::Inside,
    );

    let ctx = ui.ctx().clone();
    // Images, PDFs, media and bytes: no text to edit.
    let is_image_doc = ed.docs[ed.active].image.is_some() || ed.docs[ed.active].viewer.is_some();
    let mut md_toggle = false;
    // Ctrl + wheel / pinch zooms the editor text or the active Quick Look image.
    if ctx.rect_contains_pointer(ui.layer_id(), rect) {
        let steps = crate::terminal_widget::zoom_steps(&ctx);
        if steps != 0 {
            if let Some(img) = ed.docs[ed.active].image.as_mut() {
                img.fit = false;
                let factor = if steps > 0 { 1.15f32 } else { 1.0 / 1.15 };
                img.zoom = (img.zoom * factor.powi(steps.abs())).clamp(0.1, 8.0);
            } else if ed.docs[ed.active].viewer.is_some() {
                // The viewer zooms itself (PDF pages).
            } else {
                actions.push(AppAction::AdjustEditorFontSize(steps as f32));
            }
        }
    }
    let active_id = ed.docs[ed.active].id;
    let te_id = key_id(active_id);
    let file_name = ed.docs[ed.active].name.clone();
    let rule = settings.editor_rule_for(&file_name);
    let lang = syntax::detect(&file_name, &rule.syntax, &ed.docs[ed.active].content);

    // ── Shortcuts (consumed before the text widget sees them) ──
    let mut do_save = false;
    let mut hide = false;
    let mut do_undo = false;
    let mut do_redo = false;
    let mut bm_toggle = false;
    let mut bm_jump: Option<bool> = None;
    if allow_keys {
    let doc_focused = !is_image_doc
        && !ed.docs[ed.active].csv_table_mode
        && !ed.docs[ed.active].renders_markdown(settings)
        && ctx.memory(|m| m.has_focus(te_id))
        && !ed.docs[ed.active].read_only;
    ctx.input_mut(|i| {
        if !is_image_doc && i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::V) {
            md_toggle = ed.docs[ed.active].is_markdown();
        }
        if !is_image_doc && i.consume_key(Modifiers::COMMAND, Key::S) {
            do_save = true;
        }
        if !is_image_doc && i.consume_key(Modifiers::COMMAND, Key::F) {
            ed.find.open = true;
            ed.find.focus = true;
        }
        if !is_image_doc && i.consume_key(Modifiers::COMMAND, Key::H) {
            ed.find.open = true;
            ed.find.replace_open = true;
            ed.find.focus = true;
        }
        if !is_image_doc && i.consume_key(Modifiers::COMMAND, Key::G) {
            ed.find.goto_open = true;
            ed.find.focus = true;
        }
        if !is_image_doc && i.consume_key(Modifiers::COMMAND, Key::F2) {
            bm_toggle = true;
        } else if !is_image_doc && i.consume_key(Modifiers::SHIFT, Key::F2) {
            bm_jump = Some(false);
        } else if !is_image_doc && i.consume_key(Modifiers::NONE, Key::F2) {
            bm_jump = Some(true);
        }
        if i.consume_key(Modifiers::COMMAND, Key::W) {
            let d = &ed.docs[ed.active];
            if d.dirty {
                ed.confirm_close = Some(d.id);
            } else {
                actions.push(AppAction::EditorClose(d.id));
            }
        }
        if i.consume_key(Modifiers::CTRL, Key::Tab) || i.consume_key(Modifiers::COMMAND, Key::PageDown) {
            ed.active = (ed.active + 1) % ed.docs.len();
        }
        if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) || i.consume_key(Modifiers::COMMAND, Key::PageUp) {
            ed.active = (ed.active + ed.docs.len() - 1) % ed.docs.len();
        }
        if i.consume_key(Modifiers::NONE, Key::Escape) {
            if ed.find.open || ed.find.goto_open {
                ed.find.open = false;
                ed.find.goto_open = false;
                ed.find.replace_open = false;
                ed.want_text_focus();
            } else {
                hide = true;
            }
        }
        // Undo/redo only while the document itself has focus (not the find bar). Redo is
        // matched before Undo because `consume_key` ignores extra Shift.
        if doc_focused {
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                || i.consume_key(Modifiers::COMMAND, Key::Y)
            {
                do_redo = true;
            } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
                do_undo = true;
            }
        }
    });
    }
    if do_save {
        actions.push(AppAction::EditorSave(active_id));
    }
    if hide {
        actions.push(AppAction::EditorHide);
    }
    if bm_toggle {
        ed.toggle_bookmark_at_cursor(&ctx, active_id);
    }
    if let Some(fwd) = bm_jump
        && !ed.jump_bookmark(&ctx, active_id, fwd)
    {
        ed.docs[ed.active].status_note = Some((
            "No bookmarks here — Ctrl+F2 or click a line number to add one".into(),
            false,
        ));
    }
    if do_undo || do_redo {
        let d = &mut ed.docs[ed.active];
        let cursor = cursor_byte(&ctx, te_id, &d.content);
        if do_undo {
            d.undo(cursor);
        } else {
            d.redo(cursor);
        }
    }

    // Searching works on the text.
    if (ed.find.open || ed.find.goto_open) && ed.docs[ed.active].renders_markdown(settings) {
        set_md_preview(&mut ed.docs[ed.active], false, settings, &ctx);
    }

    // ── Layout rects ──
    let inner = rect.shrink(1.0);
    let header = Rect::from_min_size(inner.min, Vec2::new(inner.width(), HEADER_H));
    let mut y = header.bottom();
    let has_conflict = ed.docs.get(ed.active).is_some_and(|d| d.conflict.is_some());
    let bar_h = if ed.confirm_close.is_some() || has_conflict || ed.find.open || ed.find.goto_open { FIND_H } else { 0.0 };
    let bar = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), bar_h));
    y += bar_h;
    let status = Rect::from_min_max(Pos2::new(inner.left(), inner.bottom() - STATUS_H), inner.max);
    let body = Rect::from_min_max(Pos2::new(inner.left(), y), Pos2::new(inner.right(), status.top()));

    painter.line_segment(
        [Pos2::new(inner.left(), header.bottom() - 0.5), Pos2::new(inner.right(), header.bottom() - 0.5)],
        Stroke::new(1.0, theme.border),
    );
    painter.line_segment(
        [Pos2::new(inner.left(), status.top() + 0.5), Pos2::new(inner.right(), status.top() + 0.5)],
        Stroke::new(1.0, theme.border),
    );

    // ── Header: document tabs + compact actions ──
    // Lay out the compact right-hand actions first and measure their exact width so the tab
    // strip gets the exact remaining space and can never overlap any control.
    let header_inner = header.shrink2(Vec2::new(10.0, 0.0));
    let mut picker_switch_to: Option<usize> = None;
    let right_rect = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(header_inner)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                if header_icon_btn(
                    ui,
                    atlas,
                    PixelIcon::ShellCmd,
                    "Back to terminal · Esc",
                    false,
                    true,
                    theme,
                )
                .clicked()
                {
                    actions.push(AppAction::EditorHide);
                }

                // Second editor: send this tab to the side (or back to the main editor).
                {
                    let d = &ed.docs[ed.active];
                    let side = d.group == 1;
                    if (side || ed.docs.len() > 1)
                        && header_icon_btn(
                            ui,
                            atlas,
                            PixelIcon::SplitH,
                            if side {
                                "Move this file back to the main editor · F9"
                            } else {
                                "Open this file in a second editor to the side · F9"
                            },
                            side,
                            true,
                            theme,
                        )
                        .clicked()
                    {
                        actions.push(AppAction::EditorMoveToOtherGroup(d.id));
                    }
                }

                // Overflow `···` menu holds secondary actions (Split, Reload, Follow, Format, Table, Close).
                let is_img_doc = ed.docs[ed.active].image.is_some() || ed.docs[ed.active].viewer.is_some();
                let is_hex_doc = matches!(ed.docs[ed.active].viewer, Some(crate::viewers::Viewer::Hex(_)));
                let mut hex_to_text_now = false;
                let is_follow = ed.docs[ed.active].follow;
                let dots_resp = header_dots_btn(ui, "Editor options", !is_img_doc && is_follow, theme);
                let mut format_json_now = false;
                egui::Popup::menu(&dots_resp).show(|ui| {
                    use crate::menu;
                    ui.set_min_width(230.0);
                    let mut toggle_csv_now = false;
                    if !is_img_doc {
                        let d = &ed.docs[ed.active];
                        if menu::item_enabled(ui, d.dirty && !d.saving && !d.read_only, "Save", Some("Ctrl+S"), theme) {
                            actions.push(AppAction::EditorSave(d.id));
                            ui.close();
                        }
                        if d.tail_of.is_none() && menu::item_enabled(ui, !d.dirty, "Reload from disk", None, theme) {
                            actions.push(AppAction::EditorReload(d.id));
                            ui.close();
                        }
                        let can_follow = d.tail_of.map_or(!d.dirty || d.follow, |total| {
                            d.win_start + d.size_bytes as u64 + 1 >= total || d.follow
                        });
                        if menu::row(
                            ui,
                            "Follow live changes",
                            menu::Opts { checked: d.follow, disabled: !can_follow, ..Default::default() },
                            theme,
                        )
                        .clicked()
                        {
                            actions.push(AppAction::EditorToggleFollow(d.id));
                            ui.close();
                        }
                        if is_json_filename(&d.name)
                            && !d.read_only
                            && d.tail_of.is_none()
                            && menu::item(ui, "Format JSON", None, theme)
                        {
                            format_json_now = true;
                            ui.close();
                        }
                        if d.is_markdown() {
                            if menu::check(ui, "Show Markdown rendered", d.renders_markdown(settings), theme) {
                                md_toggle = true;
                                ui.close();
                            }
                            if d.mirror_of.is_none() && ed.can_split && menu::item(ui, "Rendered view to the side", None, theme) {
                                actions.push(AppAction::EditorMirrorToOtherGroup(d.id));
                                ui.close();
                            }
                        }
                        if delimited_sep(&d.name).is_some()
                            && menu::check(ui, "Table view", d.csv_table_mode, theme)
                        {
                            toggle_csv_now = true;
                            ui.close();
                        }
                        if d.tail_of.is_none() && menu::item_enabled(ui, !d.dirty, "Show bytes (hex)", None, theme) {
                            actions.push(AppAction::EditorShowHex(d.id));
                            ui.close();
                        }
                        if let Some(total) = d.tail_of {
                            menu::divider(ui, theme);
                            let at_start = d.win_start == 0;
                            let at_end = d.win_start + d.size_bytes as u64 + 1 >= total;
                            let busy = d.poll_inflight || d.dirty;
                            if menu::item_enabled(ui, !at_start && !busy, "Jump to start of file", None, theme) {
                                actions.push(AppAction::EditorWindow(d.id, WindowMove::Start));
                                ui.close();
                            }
                            if menu::item_enabled(ui, !at_end && !busy, "Jump to end of file", None, theme) {
                                actions.push(AppAction::EditorWindow(d.id, WindowMove::End));
                                ui.close();
                            }
                        }
                        menu::divider(ui, theme);
                    }
                    if is_hex_doc {
                        if menu::item(ui, "Open as text", None, theme) {
                            hex_to_text_now = true;
                            ui.close();
                        }
                        menu::divider(ui, theme);
                    }
                    if toggle_csv_now {
                        ed.docs[ed.active].csv_table_mode = !ed.docs[ed.active].csv_table_mode;
                    }
                    if ed.can_split {
                        let split_lbl = if ed.split { "Full width" } else { "Tile with terminal" };
                        if menu::item(ui, split_lbl, Some("F7"), theme) {
                            actions.push(AppAction::EditorToggleSplit);
                            ui.close();
                        }
                    }
                    {
                        let d = &ed.docs[ed.active];
                        let lbl = if d.group == 1 { "Move to main editor" } else { "Open to the side" };
                        if (d.group == 1 || ed.docs.len() > 1) && menu::item(ui, lbl, Some("F9"), theme) {
                            actions.push(AppAction::EditorMoveToOtherGroup(d.id));
                            ui.close();
                        }
                        if d.image.is_none()
                            && d.viewer.is_none()
                            && ed.can_split
                            && menu::row(ui, "Show in both editors", menu::Opts::default(), theme)
                                .on_hover_text("A live read-only view of this file in the other editor, to look at two places at once")
                                .clicked()
                        {
                            actions.push(AppAction::EditorMirrorToOtherGroup(d.id));
                            ui.close();
                        }
                    }
                    if ed.has_side()
                        && menu::row(ui, "Sync editors by time", menu::Opts { checked: ed.sync_time, ..Default::default() }, theme)
                            .on_hover_text("Moving the caret in one log scrolls the other editor to the same timestamp")
                            .clicked()
                    {
                        actions.push(AppAction::EditorToggleTimeSync);
                        ui.close();
                    }
                });
                if format_json_now {
                    format_active_json(&ctx, &mut ed.docs[ed.active]);
                }
                if hex_to_text_now {
                    let id = ed.docs[ed.active].id;
                    if let Err(e) = ed.hex_to_text(id) {
                        ed.docs[ed.active].status_note = Some((e, true));
                    }
                }

                if is_img_doc {
                    if let Some(img) = ed.docs[ed.active].image.as_mut() {
                    if text_button(ui, "+", false, true, theme) {
                        img.fit = false;
                        img.zoom = (img.zoom * 1.25).clamp(0.1, 8.0);
                    }
                    let z_label = if img.fit {
                        "Fit".to_string()
                    } else {
                        format!("{:.0}%", img.zoom * 100.0)
                    };
                    if text_button(ui, &z_label, !img.fit, true, theme) {
                        img.fit = !img.fit;
                        if !img.fit {
                            img.zoom = 1.0;
                        }
                    }
                    if text_button(ui, "−", false, true, theme) {
                        img.fit = false;
                        img.zoom = (img.zoom / 1.25).clamp(0.1, 8.0);
                    }
                    }
                } else {
                    if header_icon_btn(
                        ui,
                        atlas,
                        PixelIcon::Search,
                        "Find & Replace · Ctrl+F",
                        ed.find.open,
                        true,
                        theme,
                    )
                    .clicked()
                    {
                        ed.find.open = !ed.find.open;
                        if ed.find.open {
                            ed.find.focus = true;
                        }
                    }

                    let d = &ed.docs[ed.active];
                    if d.is_markdown() {
                        let label = if d.renders_markdown(settings) { "Edit" } else { "Preview" };
                        md_toggle |= text_button(ui, label, false, true, theme);
                    }

                    // Contextual primary pill ONLY when saving / dirty or actively tailing live.
                    let d = &ed.docs[ed.active];
                    if (d.dirty && !d.read_only) || d.saving {
                        let lbl = if d.saving { "Saving…" } else { "Save" };
                        if text_button(ui, lbl, true, !d.saving, theme) {
                            actions.push(AppAction::EditorSave(d.id));
                        }
                    }
                    if d.follow && header_live_pill(ui, theme) {
                        actions.push(AppAction::EditorToggleFollow(d.id));
                    }
                    if let Some(total) = d.tail_of {
                        let (did, start, len) = (d.id, d.win_start, d.size_bytes as u64);
                        let at_start = start == 0;
                        let at_end = start + len + 1 >= total;
                        let busy = d.poll_inflight || d.dirty;
                        if header_chevron_btn(ui, true, !at_end && !busy, "Later chunk", theme)
                            .clicked()
                        {
                            actions.push(AppAction::EditorWindow(did, WindowMove::Later));
                        }
                        if header_chevron_btn(ui, false, !at_start && !busy, "Earlier chunk", theme)
                            .clicked()
                        {
                            actions.push(AppAction::EditorWindow(did, WindowMove::Earlier));
                        }
                    }
                }

                // Open-files switcher dropdown when multiple files are open.
                if ed.docs.len() > 1 {
                    let galley = ui.painter().layout_no_wrap(ed.docs.len().to_string(), FontId::proportional(12.0), theme.fg_primary);
                    let (p_rect, p_resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 34.0, 26.0), Sense::click());
                    let lit = p_resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&p_resp));
                    let ink = if lit { theme.fg_primary } else { theme.fg_muted };
                    let p = ui.painter();
                    p.rect_filled(p_rect, CornerRadius::same(7), alpha(theme.fg_primary, if lit { 0.10 } else { 0.045 }));
                    p.galley_with_override_text_color(Pos2::new(p_rect.left() + 11.0, p_rect.center().y - galley.size().y * 0.5), galley, ink);
                    let c = Pos2::new(p_rect.right() - 13.0, p_rect.center().y + 0.5);
                    p.line_segment([c + Vec2::new(-3.5, -1.75), c + Vec2::new(0.0, 1.75)], Stroke::new(1.4, ink));
                    p.line_segment([c + Vec2::new(0.0, 1.75), c + Vec2::new(3.5, -1.75)], Stroke::new(1.4, ink));
                    p_resp.clone().on_hover_cursor(CursorIcon::PointingHand).on_hover_text("All open files");
                    let mut picker_close: Option<(u64, bool)> = None;
                    egui::Popup::menu(&p_resp)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            picker_close = open_files_list(ui, ed, atlas, theme, &mut picker_switch_to);
                        });
                    if let Some((id, dirty)) = picker_close {
                        if dirty {
                            ed.confirm_close = Some(id);
                        } else {
                            actions.push(AppAction::EditorClose(id));
                        }
                    }
                }
            },
        )
        .response
        .rect;
    if md_toggle {
        let on = !ed.docs[ed.active].renders_markdown(settings);
        set_md_preview(&mut ed.docs[ed.active], on, settings, &ctx);
    }
    if let Some(i) = picker_switch_to {
        ed.active = i;
        ed.docs[i].want_focus = true;
    }

    let left_rect = Rect::from_min_max(
        header_inner.min,
        Pos2::new((right_rect.left() - 10.0).max(header_inner.left()), header_inner.bottom()),
    );
    if left_rect.width() > 4.0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
            ui.set_clip_rect(left_rect);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ed.can_split {
                    // Grip: pick the whole editor up and drop it anywhere between the other columns.
                    let (grip, resp) = ui.allocate_exact_size(Vec2::new(16.0, 32.0), egui::Sense::drag());
                    let a = if resp.hovered() || resp.dragged() { 0.6 } else { 0.25 };
                    for dx in [-2.5f32, 2.5] {
                        for dy in [-6.0f32, 0.0, 6.0] {
                            ui.painter().circle_filled(grip.center() + Vec2::new(dx, dy), 1.4, alpha(theme.fg_muted, a));
                        }
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                    }
                    let resp = resp.on_hover_text("Drag to move the editor to another place");
                    if resp.drag_started() {
                        ed.grab = true;
                    }
                }
                let tabs_area = ui.available_rect_before_wrap();
                let tabs_w = tabs_area.width().max(0.0);
                if tabs_w > 0.0 {
                    // Mouse-wheel over the tab strip scrolls tabs horizontally.
                    if ui.rect_contains_pointer(tabs_area) {
                        let wheel = ui.input(|i| i.smooth_scroll_delta.y + i.smooth_scroll_delta.x);
                        if wheel.abs() > 0.1 {
                            ed.tab_scroll_x =
                                (ed.tab_scroll_x - wheel).clamp(0.0, ed.tab_scroll_max.max(0.0));
                        }
                    }
                    // The tabs keep the full header height; the scrollbar is a thin overlay at the
                    // bottom that only shows while the strip is hovered or being dragged.
                    let strip_rect = Rect::from_min_max(
                        Pos2::new(tabs_area.left(), left_rect.top()),
                        Pos2::new(tabs_area.right(), left_rect.bottom()),
                    );
                    let sb_lane = Rect::from_min_max(
                        Pos2::new(tabs_area.left(), left_rect.bottom() - 7.0),
                        Pos2::new(tabs_area.right(), left_rect.bottom() - 1.0),
                    );
                    let view_l = strip_rect.left();
                    let view_r = strip_rect.left() + tabs_w;

                    let mut active_tab_span: Option<(f32, f32)> = None;
                    let tab_scroll = ui
                        .scope_builder(egui::UiBuilder::new().max_rect(strip_rect), |ui| {
                            egui::ScrollArea::horizontal()
                                .id_salt("ams_editor_tabs")
                                .max_width(tabs_w)
                                .horizontal_scroll_offset(ed.tab_scroll_x)
                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                                .show(ui, |ui| {
                                    ui.horizontal_centered(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        let mut switch_to = None;
                                        let mut rects: Vec<Rect> = Vec::new();
                                        let mut drag_from: Option<usize> = None;
                                        let mut dropped: Option<usize> = None;
                                        for (idx, d) in ed.docs.iter().enumerate() {
                                            let is_active = idx == ed.active;
                                            let galley = ui.painter().layout_no_wrap(
                                                d.name.clone(),
                                                FontId::proportional(12.5),
                                                if is_active { theme.fg_primary } else { theme.fg_muted },
                                            );
                                            let ocol = origin_color(theme, d);
                                            let w = galley.size().x + 62.0;
                                            let (r, resp) = ui.allocate_exact_size(
                                                Vec2::new(w, 28.0),
                                                Sense::click_and_drag(),
                                            );
                                            rects.push(r);
                                            if resp.drag_started() {
                                                switch_to = Some(idx);
                                            }
                                            if resp.dragged() {
                                                drag_from = Some(idx);
                                            }
                                            if resp.drag_stopped() {
                                                dropped = Some(idx);
                                            }
                                            // Tabs that run past either edge fade out instead of being cut.
                                            let edge_op = |hidden: f32| (1.0 - hidden / r.width().max(1.0) * 1.6).clamp(0.12, 1.0);
                                            let op = edge_op((view_l + 14.0 - r.left()).max(0.0))
                                                .min(edge_op((r.right() - view_r + 14.0).max(0.0)));
                                            let mut tab_painter = ui.painter().clone();
                                            tab_painter.multiply_opacity(op);
                                            let p = &tab_painter;
                                            if is_active {
                                                p.rect_filled(r, CornerRadius::same(8), alpha(theme.fg_primary, 0.09));
                                            } else if resp.hovered() {
                                                p.rect_filled(r, CornerRadius::same(8), alpha(theme.fg_primary, 0.05));
                                            }
                                            atlas.paint_file(
                                                p,
                                                PixelIconAtlas::file_icon_for_name(&d.name, false),
                                                &d.name,
                                                Rect::from_center_size(Pos2::new(r.left() + 16.0, r.center().y), Vec2::splat(14.0)),
                                                if d.session_id.is_empty() {
                                                    if is_active { theme.fg_primary } else { theme.fg_muted }
                                                } else {
                                                    ocol
                                                },
                                            );
                                            p.galley_with_override_text_color(
                                                Pos2::new(r.left() + 30.0, r.center().y - galley.size().y * 0.5),
                                                galley,
                                                if is_active { theme.fg_primary } else { theme.fg_muted },
                                            );
                                            p.rect_filled(
                                                Rect::from_min_max(
                                                    Pos2::new(r.left() + 9.0, r.bottom() - 2.5),
                                                    Pos2::new(r.right() - 9.0, r.bottom() - 0.5),
                                                ),
                                                CornerRadius::same(1),
                                                alpha(ocol, if is_active { 0.95 } else { 0.4 }),
                                            );
                                            let close_rect = Rect::from_center_size(
                                                Pos2::new(r.right() - 14.0, r.center().y),
                                                Vec2::splat(18.0),
                                            );
                                            let close_hover = ui.rect_contains_pointer(close_rect);
                                            if d.dirty && !close_hover {
                                                p.circle_filled(close_rect.center(), 3.5, theme.status_warn);
                                            } else if is_active || resp.hovered() || close_hover {
                                                if close_hover {
                                                    p.rect_filled(close_rect, CornerRadius::same(5), alpha(theme.fg_primary, 0.12));
                                                }
                                                atlas.paint_colored(p, PixelIcon::Close, close_rect.shrink(4.0), theme.fg_muted);
                                            }
                                            if resp.clicked() {
                                                if close_hover {
                                                    if d.dirty {
                                                        ed.confirm_close = Some(d.id);
                                                    } else {
                                                        actions.push(AppAction::EditorClose(d.id));
                                                    }
                                                } else {
                                                    switch_to = Some(idx);
                                                }
                                            } else if resp.middle_clicked() {
                                                if d.dirty {
                                                    ed.confirm_close = Some(d.id);
                                                } else {
                                                    actions.push(AppAction::EditorClose(d.id));
                                                }
                                            }
                                            let many = ed.docs.len() > 1;
                                            resp.clone().context_menu(|ui| {
                                                use crate::menu;
                                                ui.set_min_width(220.0);
                                                if menu::item(ui, "Close", Some("Ctrl+W"), theme) {
                                                    if d.dirty {
                                                        ed.confirm_close = Some(d.id);
                                                    } else {
                                                        actions.push(AppAction::EditorClose(d.id));
                                                    }
                                                    ui.close();
                                                }
                                                if many && menu::item(ui, "Close others", None, theme) {
                                                    actions.push(AppAction::EditorCloseOthers { keep: d.id, right_only: false });
                                                    ui.close();
                                                }
                                                if many && menu::item(ui, "Close to the right", None, theme) {
                                                    actions.push(AppAction::EditorCloseOthers { keep: d.id, right_only: true });
                                                    ui.close();
                                                }
                                                menu::divider(ui, theme);
                                                let move_lbl = if d.group == 0 { "Open to the side" } else { "Move to main editor" };
                                                if (d.group == 1 || many) && menu::item(ui, move_lbl, Some("F9"), theme) {
                                                    actions.push(AppAction::EditorMoveToOtherGroup(d.id));
                                                    ui.close();
                                                }
                                                if d.image.is_none() && menu::item(ui, "Show in the other editor too", None, theme) {
                                                    actions.push(AppAction::EditorMirrorToOtherGroup(d.id));
                                                    ui.close();
                                                }
                                                if !d.path.starts_with("filter://") || !d.session_id.is_empty() {
                                                    menu::divider(ui, theme);
                                                }
                                                if !d.path.starts_with("filter://") && menu::item(ui, "Copy path", None, theme) {
                                                    ui.ctx().copy_text(d.path.clone());
                                                    ui.close();
                                                }
                                                if !d.session_id.is_empty() && menu::item(ui, "Go to its terminal", None, theme) {
                                                    actions.push(AppAction::EditorGotoSession(d.session_id.clone()));
                                                    ui.close();
                                                }
                                            });
                                            let where_ = if d.session_id.is_empty() {
                                                "On this PC".to_string()
                                            } else {
                                                format!("On {} ({})", d.origin, d.origin_detail)
                                            };
                                            resp.on_hover_text(format!(
                                                "{where_}\n{}\nCtrl+S save · Ctrl+W close",
                                                d.path
                                            ));
                                        }
                                        if let (Some(first), Some(active_r)) =
                                            (rects.first(), rects.get(ed.active))
                                        {
                                            active_tab_span = Some((
                                                active_r.left() - first.left(),
                                                active_r.right() - first.left(),
                                            ));
                                        }
                                        if let Some(i) = switch_to {
                                            ed.active = i;
                                            ed.docs[i].want_focus = true;
                                        }
                                        // Pulled well away from the strip: tear the tab out (the app docks it).
                                        let torn = drag_from.is_some()
                                            && ui.input(|i| i.pointer.interact_pos()).zip(rects.first()).is_some_and(
                                                |(p, r)| (p.y - r.center().y).abs() > 36.0,
                                            );
                                        if torn && let Some(i) = drag_from {
                                            ed.tear_out = Some(ed.docs[i].id);
                                        }
                                        // Drag a tab to reorder: show where it will land, move it on release.
                                        if !torn
                                            && let (Some(_), Some(pos)) = (drag_from.or(dropped), ui.input(|i| i.pointer.interact_pos()))
                                            && let (Some(first), Some(last)) = (rects.first(), rects.last())
                                            && (pos.y - first.center().y).abs() <= 36.0
                                        {
                                            let target = rects.iter().position(|r| pos.x < r.center().x).unwrap_or(rects.len());
                                            if drag_from.is_some() {
                                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                                let x = if target < rects.len() { rects[target].left() - 2.0 } else { last.right() + 2.0 };
                                                ui.painter().rect_filled(
                                                    Rect::from_min_max(Pos2::new(x - 1.0, first.top() + 2.0), Pos2::new(x + 1.0, first.bottom() - 2.0)),
                                                    CornerRadius::same(1),
                                                    theme.accent,
                                                );
                                            } else if let Some(from) = dropped {
                                                let to = if target > from { target - 1 } else { target };
                                                if to != from && from < ed.docs.len() {
                                                    let active_id = ed.docs[ed.active].id;
                                                    let doc = ed.docs.remove(from);
                                                    ed.docs.insert(to.min(ed.docs.len()), doc);
                                                    ed.active = ed.docs.iter().position(|d| d.id == active_id).unwrap_or(0);
                                                }
                                            }
                                        }
                                    });
                                })
                        })
                        .inner;

                    let content_w = tab_scroll.content_size.x;
                    let view_w = tab_scroll.inner_rect.width();
                    let max_scroll = (content_w - view_w).max(0.0);
                    ed.tab_scroll_max = max_scroll;
                    ed.tab_scroll_x = tab_scroll.state.clamped_offset().x.clamp(0.0, max_scroll);

                    let cur_active_id = ed.docs.get(ed.active).map_or(0, |d| d.id);
                    if ed.last_active_tab_id != cur_active_id {
                        ed.last_active_tab_id = cur_active_id;
                        if let Some((al, ar)) = active_tab_span
                            && max_scroll > 0.0
                        {
                            if al < ed.tab_scroll_x + 4.0 {
                                ed.tab_scroll_x = (al - 8.0).max(0.0);
                                ui.ctx().request_repaint();
                            } else if ar > ed.tab_scroll_x + view_w - 4.0 {
                                ed.tab_scroll_x = (ar - view_w + 8.0).min(max_scroll);
                                ui.ctx().request_repaint();
                            }
                        }
                    }

                    let strip_hot = ui.rect_contains_pointer(left_rect) || ed.tab_sb_drag.is_some();
                    let sb_op = ui.ctx().animate_bool_with_time(
                        ui.scope_id().with("ams_editor_tab_sb_vis"),
                        strip_hot && max_scroll > 1.0,
                        0.15,
                    );
                    if max_scroll > 1.0 {
                        // Slim draggable scrollbar, shown only while the strip is hovered.
                        if sb_op > 0.01 {
                            let track_rect = Rect::from_min_max(
                                Pos2::new(strip_rect.left() + 2.0, sb_lane.top() + 1.0),
                                Pos2::new(strip_rect.right() - 2.0, sb_lane.bottom() - 1.0),
                            );
                            let track_w = track_rect.width().max(1.0);
                            let thumb_w = ((view_w / content_w) * track_w).clamp(26.0, track_w);
                            let travel = (track_w - thumb_w).max(1.0);
                            let frac = (ed.tab_scroll_x / max_scroll).clamp(0.0, 1.0);
                            let thumb_x = track_rect.left() + frac * travel;
                            let thumb_rect = Rect::from_min_max(
                                Pos2::new(thumb_x, track_rect.top()),
                                Pos2::new(thumb_x + thumb_w, track_rect.bottom()),
                            );
                            let sb_resp = ui.interact(
                                sb_lane,
                                ui.scope_id().with("ams_editor_tab_sb"),
                                Sense::click_and_drag(),
                            );
                            if sb_resp.drag_started() {
                                if let Some(p) = sb_resp.interact_pointer_pos() {
                                    if thumb_rect.expand(4.0).contains(p) {
                                        ed.tab_sb_drag = Some(p.x - thumb_x);
                                    } else {
                                        let target_frac = ((p.x - track_rect.left() - thumb_w * 0.5) / travel).clamp(0.0, 1.0);
                                        ed.tab_scroll_x = target_frac * max_scroll;
                                        ed.tab_sb_drag = Some(thumb_w * 0.5);
                                    }
                                }
                            } else if sb_resp.dragged() {
                                if let (Some(grab_dx), Some(p)) = (ed.tab_sb_drag, sb_resp.interact_pointer_pos()) {
                                    let new_thumb_x = (p.x - grab_dx).clamp(track_rect.left(), track_rect.right() - thumb_w);
                                    let target_frac = ((new_thumb_x - track_rect.left()) / travel).clamp(0.0, 1.0);
                                    ed.tab_scroll_x = target_frac * max_scroll;
                                }
                            } else {
                                ed.tab_sb_drag = None;
                                if sb_resp.clicked()
                                    && let Some(p) = sb_resp.interact_pointer_pos()
                                {
                                    let target_frac = ((p.x - track_rect.left() - thumb_w * 0.5) / travel).clamp(0.0, 1.0);
                                    ed.tab_scroll_x = target_frac * max_scroll;
                                }
                            }
                            if sb_resp.hovered() || ed.tab_sb_drag.is_some() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            let cur_frac = (ed.tab_scroll_x / max_scroll).clamp(0.0, 1.0);
                            let cur_thumb_x = track_rect.left() + cur_frac * travel;
                            let bar_h = if ed.tab_sb_drag.is_some() || sb_resp.hovered() {
                                4.0
                            } else {
                                3.0
                            };
                            let mut sb_painter = ui.painter().clone();
                            sb_painter.multiply_opacity(sb_op);
                            let p = &sb_painter;
                            p.rect_filled(
                                Rect::from_center_size(track_rect.center(), Vec2::new(track_w, bar_h)),
                                CornerRadius::same(2),
                                alpha(theme.fg_primary, 0.11),
                            );
                            let thumb_col = if ed.tab_sb_drag.is_some() {
                                theme.accent
                            } else if sb_resp.hovered() {
                                alpha(theme.fg_primary, 0.78)
                            } else {
                                alpha(theme.fg_primary, 0.45)
                            };
                            p.rect_filled(
                                Rect::from_center_size(
                                    Pos2::new(cur_thumb_x + thumb_w * 0.5, track_rect.center().y),
                                    Vec2::new(thumb_w, bar_h),
                                ),
                                CornerRadius::same(2),
                                thumb_col,
                            );
                        }
                    } else {
                        ed.tab_sb_drag = None;
                    }
                }
            });
        });
    }

    // ── Confirm-close / find / goto bar ──
    if bar_h > 0.0 {
        painter.rect_filled(bar, CornerRadius::ZERO, alpha(theme.fg_primary, 0.035));
        painter.line_segment(
            [Pos2::new(bar.left(), bar.bottom() - 0.5), Pos2::new(bar.right(), bar.bottom() - 0.5)],
            Stroke::new(1.0, theme.border),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar.shrink2(Vec2::new(14.0, 0.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if let Some(cid) = ed.confirm_close {
                    let name = ed.docs.iter().find(|d| d.id == cid).map(|d| d.name.clone()).unwrap_or_default();
                    ui.label(RichText::new(format!("Save changes to {name}?")).size(12.5).color(theme.fg_primary));
                    if text_button(ui, "Save & close", true, true, theme) {
                        actions.push(AppAction::EditorSave(cid));
                        actions.push(AppAction::EditorCloseAfterSave(cid));
                        ed.confirm_close = None;
                    }
                    if text_button(ui, "Discard", false, true, theme) {
                        actions.push(AppAction::EditorClose(cid));
                    }
                    if text_button(ui, "Cancel", false, true, theme) {
                        ed.confirm_close = None;
                    }
                } else if has_conflict {
                    let (cid, cname, msg) = {
                        let d = &ed.docs[ed.active];
                        (d.id, d.name.clone(), d.conflict.clone().unwrap_or_default())
                    };
                    ui.label(
                        RichText::new(format!("{cname}: {msg}")).size(12.5).color(theme.status_warn),
                    );
                    if text_button(ui, "Overwrite", true, true, theme) {
                        actions.push(AppAction::EditorSaveForce(cid));
                    }
                    if text_button(ui, "Reload (discard mine)", false, true, theme) {
                        actions.push(AppAction::EditorReload(cid));
                    }
                    if text_button(ui, "Dismiss", false, true, theme) {
                        actions.push(AppAction::EditorDismissConflict(cid));
                    }
                } else if ed.find.goto_open {
                    ui.label(RichText::new("Go to line or time").size(12.0).color(theme.fg_muted));
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut ed.find.goto)
                            .hint_text("1234  ·  06:55  ·  17/12/2026 06:55")
                            .desired_width(230.0)
                            .font(FontId::monospace(12.5)),
                    );
                    if ed.find.focus {
                        r.request_focus();
                        ed.find.focus = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        if ed.find.goto.trim().parse::<usize>().is_err() && !ed.find.goto.trim().is_empty() {
                            actions.push(AppAction::EditorSeekTime { doc_id: ed.docs[ed.active].id, text: ed.find.goto.clone() });
                        } else if let Ok(n) = ed.find.goto.trim().parse::<usize>() {
                            let d = &mut ed.docs[ed.active];
                            // Line numbers in a big file's window are the file's own numbers.
                            let n = n.saturating_sub((d.line_base.max(1) - 1) as usize).max(1);
                            let mut off = 0;
                            for (i, l) in d.content.split_inclusive('\n').enumerate() {
                                if i + 1 >= n {
                                    break;
                                }
                                off += l.len();
                            }
                            d.pending_sel = Some((off.min(d.content.len()), off.min(d.content.len())));
                            d.scroll_to_sel = true;
                            d.want_focus = true;
                        }
                        ed.find.goto_open = false;
                    }
                } else if ed.find.open {
                    let enter_pressed;
                    let mut next = false;
                    let mut prev = false;
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut ed.find.query)
                            .hint_text("Find")
                            // The chips after it (count, Aa, ↑ ↓, Filter, Replace) need ~270 px.
                            .desired_width((ui.available_width() - 270.0).clamp(80.0, 220.0))
                            .font(FontId::monospace(12.5)),
                    );
                    if ed.find.focus {
                        r.request_focus();
                        ed.find.focus = false;
                    }
                    enter_pressed = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if enter_pressed {
                        if ui.input(|i| i.modifiers.shift) {
                            prev = true;
                        } else {
                            next = true;
                        }
                        r.request_focus();
                    }
                    let key = ed.docs[ed.active].content_key;
                    let total = match &ed.find.count {
                        Some((k, q, c, n)) if *k == key && *q == ed.find.query && *c == ed.find.case_sensitive => *n,
                        _ => {
                            let n = count_matches(&ed.docs[ed.active].content, &ed.find.query, ed.find.case_sensitive);
                            ed.find.count = Some((key, ed.find.query.clone(), ed.find.case_sensitive, n));
                            n
                        }
                    };
                    let windowed = ed.docs[ed.active].tail_of.is_some();
                    let label = if ed.find.query.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "{total} match{}{}",
                            if total == 1 { "" } else { "es" },
                            if windowed { " in this part" } else { "" }
                        )
                    };
                    ui.label(RichText::new(label).size(11.5).color(theme.fg_muted));
                    if chip(ui, if ed.find.case_sensitive { "Aa ✓" } else { "Aa" }, theme).clicked() {
                        ed.find.case_sensitive = !ed.find.case_sensitive;
                    }
                    if chip(ui, "↑", theme).clicked() {
                        prev = true;
                    }
                    if chip(ui, "↓", theme).clicked() {
                        next = true;
                    }
                    // Everything that filters or jumps by log level lives in one menu.
                    let filter = chip(ui, "Filter ▾", theme)
                        .on_hover_text("Keep only some lines in a new tab, or jump to the next error");
                    egui::Popup::menu(&filter)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            use crate::menu;
                            ui.set_min_width(220.0);
                            let has_q = !ed.find.query.trim().is_empty();
                            let lbl = if has_q {
                                format!("Lines with \u{201c}{}\u{201d}", elide_end(ui, ed.find.query.trim(), FontId::proportional(12.5), 150.0))
                            } else {
                                "Lines with the search text".to_string()
                            };
                            if menu::item_enabled(ui, has_q, &lbl, None, theme) {
                                actions.push(AppAction::EditorFilterFile {
                                    doc_id: ed.docs[ed.active].id,
                                    query: ed.find.query.clone(),
                                    case_sensitive: ed.find.case_sensitive,
                                });
                                ui.close();
                            }
                            menu::section(ui, "Log levels", theme);
                            for (lbl, q) in [
                                ("Errors only", "ERROR"),
                                ("Errors and warnings", "ERROR | WARN"),
                                ("Errors, warnings and info", "ERROR | WARN | INFO"),
                                ("Debug only", "DEBUG"),
                            ] {
                                if menu::item(ui, lbl, None, theme) {
                                    actions.push(AppAction::EditorFilterFile {
                                        doc_id: ed.docs[ed.active].id,
                                        query: q.to_string(),
                                        case_sensitive: true,
                                    });
                                    ui.close();
                                }
                            }
                            menu::section(ui, "Jump", theme);
                            for (lbl, word) in [("Next error", "ERROR"), ("Next warning", "WARN")] {
                                if menu::item(ui, lbl, None, theme) {
                                    ed.find.query = word.to_string();
                                    ed.find.case_sensitive = true;
                                    next = true;
                                    ui.close();
                                }
                            }
                        });
                    if chip(ui, if ed.find.replace_open { "Replace ▾" } else { "Replace ▸" }, theme).clicked() {
                        ed.find.replace_open = !ed.find.replace_open;
                    }
                    let q = ed.find.query.clone();
                    let cs = ed.find.case_sensitive;
                    if next || prev {
                        let d = &mut ed.docs[ed.active];
                        let from = d.pending_sel.map(|s| s.1).unwrap_or_else(|| {
                            TextEditState::load(&ctx, key_id(d.id))
                                .and_then(|s| s.cursor.char_range())
                                .map(|r| {
                                    let [lo, hi] = r.sorted_cursors();
                                    byte_of(&d.content, if next { hi.index.0 } else { lo.index.0 })
                                })
                                .unwrap_or(0)
                        });
                        let from = if prev { from.saturating_sub(1) } else { from };
                        // A huge file is searched in the loaded part first, then in the rest of the file.
                        let hit = find_in_wrap(&d.content, &q, from, cs, next, d.tail_of.is_none());
                        if let Some((s, e)) = hit {
                            d.pending_sel = Some((s, e));
                            d.scroll_to_sel = true;
                            ed.find.message = None;
                        } else if d.tail_of.is_some() && !q.is_empty() {
                            if d.dirty {
                                ed.find.message = Some("Save your changes to search the rest of the file".to_string());
                            } else {
                                let edge = if next { d.win_start + d.size_bytes as u64 } else { d.win_start };
                                actions.push(AppAction::EditorFindFile {
                                    doc_id: d.id,
                                    query: q.clone(),
                                    case_sensitive: cs,
                                    forward: next,
                                    from: edge,
                                });
                                ed.find.message = Some("Searching the whole file…".to_string());
                            }
                        } else {
                            ed.find.message = Some("No matches".to_string());
                        }
                    }
                    if ed.find.replace_open {
                        ui.add_space(8.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut ed.find.replace)
                                .hint_text("Replace with")
                                .desired_width(180.0)
                                .font(FontId::monospace(12.5)),
                        );
                        let read_only = ed.docs[ed.active].read_only;
                        if text_button(ui, "Replace all", false, !read_only && !q.is_empty(), theme) {
                            let rep = ed.find.replace.clone();
                            let d = &mut ed.docs[ed.active];
                            let cursor = cursor_byte(&ctx, key_id(d.id), &d.content);
                            let (new, n) = replace_all(&d.content, &q, &rep, cs);
                            if n > 0 {
                                d.push_undo(cursor);
                                d.content = new;
                                d.refresh_key();
                                d.commit();
                                d.dirty = d.content_key != d.saved_hash;
                                d.hl = None;
                                d.syn = None;
                                d.cur_cache = None;
                                d.lines_cache = None;
                                d.mini = None;
                            }
                            ed.find.message = Some(format!("Replaced {n}"));
                        }
                    }
                    if let Some(m) = &ed.find.message {
                        ui.label(RichText::new(m).size(11.5).color(theme.fg_muted));
                    }
                }
            });
        });
    }

    // ── Body ──
    let font_size = settings.editor_font_size.clamp(9.0, 28.0);
    let font = FontId::monospace(font_size);
    let (row_h, cell_w) = ctx.fonts_mut(|f| (f.row_height(&font), f.glyph_width(&font, '0')));
    let pal = Palette::from_theme(theme);
    let theme_key = theme.kind as u8 as u64;
    let content_key = ed.docs[ed.active].content_key;
    let line_count = {
        let d = &mut ed.docs[ed.active];
        match d.lines_cache {
            Some((k, n)) if k == content_key => n,
            _ => {
                let n = d.content.bytes().filter(|b| *b == b'\n').count() + 1;
                d.lines_cache = Some((content_key, n));
                n
            }
        }
    };
    let line_off = (ed.docs[ed.active].line_base.max(1) - 1) as usize;
    let line_exact = ed.docs[ed.active].line_exact;
    let digits = (line_count + line_off).to_string().len().max(3);
    let gutter_w = if settings.editor_line_numbers { digits as f32 * cell_w + 26.0 } else { 10.0 };

    let (focused_edit, dirty_now);
    if is_image_doc {
        let doc = &mut ed.docs[ed.active];
        if let Some(v) = doc.viewer.as_mut() {
            ui.scope_builder(egui::UiBuilder::new().max_rect(body.shrink2(Vec2::new(4.0, 4.0))), |ui| {
                ui.set_clip_rect(body.intersect(ui.clip_rect()));
                v.show(ui, theme);
            });
        } else {
            render_image_preview_body(ui, doc, body, &ctx, theme);
        }
        focused_edit = (1, 1, 0);
        dirty_now = false;
    } else if ed.docs[ed.active].renders_markdown(settings) {
        let doc = &mut ed.docs[ed.active];
        let id = doc.id;
        let md = doc.md.get_or_insert_with(|| Box::new(crate::viewers::markdown::MdView::new(id)));
        // The place in the text and in the rendered view follow each other.
        if let Some(y) = doc.pending_scroll_y.take() {
            md.show_src(byte_of_line(&doc.content, (y / row_h).round() as usize));
        }
        let mut events = Vec::new();
        ui.scope_builder(egui::UiBuilder::new().max_rect(body.shrink2(Vec2::new(4.0, 0.0))), |ui| {
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            events = md.show(ui, &doc.content, doc.content_key, font_size + 1.0, theme);
        });
        let top = md.top_src().min(doc.content.len());
        if doc.md_top != top {
            doc.md_top = top;
            doc.last_scroll_y = doc.content.as_bytes()[..top].iter().filter(|b| **b == b'\n').count() as f32 * row_h;
        }
        for e in events {
            use crate::viewers::markdown::MdEvent;
            match e {
                MdEvent::Link(target) => actions.push(AppAction::MarkdownLink { doc_id: id, target }),
                MdEvent::LoadImage(src) => actions.push(AppAction::MarkdownImage { doc_id: id, src }),
                MdEvent::ToggleTask(at) => doc.toggle_task(at),
            }
        }
        focused_edit = (1, 1, 0);
        dirty_now = doc.dirty;
    } else if ed.docs[ed.active].csv_table_mode && delimited_sep(&file_name).is_some() {
        let doc = &mut ed.docs[ed.active];
        let sep = delimited_sep(&file_name).unwrap_or(',');
        render_csv_table_body(ui, doc, sep, body, theme);
        focused_edit = (1, 1, 0);
        dirty_now = doc.dirty;
    } else {
        let doc = &mut ed.docs[ed.active];

        // Key operations (Tab, Enter, comment, duplicate, …) while the text widget has focus.
        if ctx.memory(|m| m.has_focus(te_id)) && !doc.read_only {
            let mut op: Option<Op> = None;
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::SHIFT, Key::Tab) {
                    op = Some(Op::Outdent);
                } else if i.consume_key(Modifiers::NONE, Key::Tab) {
                    op = Some(Op::Indent);
                } else if rule.auto_indent && i.consume_key(Modifiers::NONE, Key::Enter) {
                    op = Some(Op::Newline);
                } else if i.consume_key(Modifiers::COMMAND, Key::Slash) {
                    op = Some(Op::ToggleComment);
                } else if i.consume_key(Modifiers::COMMAND, Key::D) {
                    op = Some(Op::Duplicate);
                } else if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::K) {
                    op = Some(Op::DeleteLine);
                } else if i.consume_key(Modifiers::ALT, Key::ArrowUp) {
                    op = Some(Op::MoveUp);
                } else if i.consume_key(Modifiers::ALT, Key::ArrowDown) {
                    op = Some(Op::MoveDown);
                }
            });
            if let Some(op) = op {
                let mut st = TextEditState::load(&ctx, te_id).unwrap_or_default();
                let (a, b) = st
                    .cursor
                    .char_range()
                    .map(|r| {
                        let [lo, hi] = r.sorted_cursors();
                        (byte_of(&doc.content, lo.index.0), byte_of(&doc.content, hi.index.0))
                    })
                    .unwrap_or((0, 0));
                let before = doc.content.clone();
                if let Some((na, nb)) = apply_op(&mut doc.content, op, (a, b), &rule, lang.line_comment.first().copied()) {
                    doc.undo.push((before, a));
                    if doc.undo.len() > EditorDoc::UNDO_LIMIT {
                        doc.undo.remove(0);
                    }
                    doc.redo.clear();
                    doc.typing = false;
                    let (ca, cb) = (char_of(&doc.content, na.min(doc.content.len())), char_of(&doc.content, nb.min(doc.content.len())));
                    st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(ca), CCursor::new(cb))));
                    st.store(&ctx, te_id);
                    doc.refresh_key();
                    doc.commit();
                    doc.dirty = doc.content_key != doc.saved_hash;
                    doc.scroll_to_sel = true;
                    doc.hl = None;
                    doc.syn = None;
                    doc.cur_cache = None;
                    doc.lines_cache = None;
                    doc.mini = None;
                }
            }
        }
        if let Some((a, b)) = doc.pending_sel.take() {
            let a = a.min(doc.content.len());
            let b = b.min(doc.content.len());
            let (ca, cb) = (char_of(&doc.content, a), char_of(&doc.content, b));
            let mut st = TextEditState::load(&ctx, te_id).unwrap_or_default();
            st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(ca), CCursor::new(cb))));
            st.store(&ctx, te_id);
            // Moving the cursor programmatically (follow/live reloads, time sync) must not
            // pull the keyboard away from a terminal: only keep focus the editor already had.
            // Callers that want focus (goto line, open at offset, undo) set `want_focus` themselves.
            let had_focus = ctx.memory(|m| m.has_focus(te_id));
            doc.want_focus = (had_focus && !(ed.find.open || ed.find.goto_open)) || doc.want_focus;
            doc.scroll_to_sel = true;
        }

        let wrap = rule.word_wrap && doc.content.len() < HIGHLIGHT_LIMIT;
        let big = doc.content.len() > HIGHLIGHT_LIMIT;
        let read_only = doc.read_only;
        let show_minimap = settings.editor_show_minimap;
        // Huge files get a slim "file map" down the right edge (see below).
        let map_big = show_minimap && ed.map_big;
        let map_w = if !show_minimap {
            0.0
        } else if map_big {
            BIG_MAP_W.min(body.width() * 0.4)
        } else {
            14.0
        };
        let map_rect = Rect::from_min_max(Pos2::new(body.right() - map_w, body.top()), body.max);
        let body_ui_rect = if doc.tail_of.is_some() && show_minimap {
            Rect::from_min_max(body.min, Pos2::new(body.right() - map_w, body.bottom()))
        } else {
            body
        };
        let mut cursor_info = (1usize, 1usize, 0usize);
        let mut changed = false;
        let doc_name = doc.name.clone();
        let pre_edit_cursor = cursor_byte(&ctx, te_id, &doc.content);
        let had_edit_event = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Cut
                        | egui::Event::Key { pressed: true, .. }
                        | egui::Event::Ime(_)
                )
            })
        });
        let cached_content_key = doc.content_key;
        let cached_content_len = doc.content_len;

        ui.scope_builder(egui::UiBuilder::new().max_rect(body_ui_rect.shrink2(Vec2::new(0.0, 0.0))), |ui| {
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt(("ams_editor_scroll", doc.id))
                .auto_shrink([false, false]);
            // Back on screen after being hidden: its content isn't measured yet on this frame, so
            // the old offset would be clamped to the top. Put it back now and again next frame, and
            // hold any jump to the cursor until the content has a size.
            let frame = ctx.cumulative_frame_nr();
            let returning = doc.last_drawn_frame + 1 < frame;
            doc.last_drawn_frame = frame;
            if let Some(y) = doc.pending_scroll_y.take() {
                scroll = scroll.vertical_scroll_offset(y);
            } else if returning {
                scroll = scroll.vertical_scroll_offset(doc.last_scroll_y);
                doc.pending_scroll_y = Some(doc.last_scroll_y);
                ctx.request_repaint();
            }
            let scroll_out = scroll.show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let origin = ui.cursor().min;
                let avail_w = ui.available_width();
                let min_rows = ((body_ui_rect.height() / row_h) as usize).max(4);
                let text_w = (avail_w - gutter_w - 8.0).max(80.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(gutter_w);
                    let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap_width: f32| -> Arc<egui::Galley> {
                        let s = text.as_str();
                        let ww = if wrap { wrap_width } else { f32::INFINITY };
                        let mut h = DefaultHasher::new();
                        let text_hash = if had_edit_event || s.len() != cached_content_len {
                            hash_str(s)
                        } else {
                            cached_content_key
                        };
                        text_hash.hash(&mut h);
                        ww.to_bits().hash(&mut h);
                        font_size.to_bits().hash(&mut h);
                        lang.id.hash(&mut h);
                        theme_key.hash(&mut h);
                        let key = h.finish();
                        let fonts_now = (ui.ctx().pixels_per_point().to_bits(), crate::fonts::atlas_generation(ui.ctx()));
                        if let Some(c) = &doc.hl
                            && c.key == key
                            && let Some((p, g)) = &c.galley
                            && *p == fonts_now
                        {
                            return g.clone();
                        }
                        // The job is moved into the layout (no copy); a display-scale change just
                        // re-colours, which is incremental.
                        let job = if big {
                            syntax::plain_job(s, &pal, font.clone(), ww)
                        } else {
                            syntax::highlight_doc(&mut doc.syn, s, &doc_name, lang, rule.syntax != "auto", &pal, font.clone(), ww)
                        };
                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                        doc.hl = Some(HlCache { key, galley: Some((fonts_now, galley.clone())) });
                        galley
                    };
                    let mut edit = |ui: &mut Ui| {
                        egui::TextEdit::multiline(&mut doc.content)
                            .id(te_id)
                            .font(font.clone())
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::symmetric(4, 6))
                            .desired_width(if wrap { text_w } else { 0.0 })
                            .desired_rows(min_rows)
                            .lock_focus(true)
                            .interactive(!read_only)
                            .layouter(&mut layouter)
                            .show(ui)
                    };
                    let out = if wrap {
                        edit(ui)
                    } else {
                        egui::ScrollArea::horizontal()
                            .id_salt(("ams_editor_hscroll", doc_name.as_str()))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_min_width(text_w);
                                edit(ui)
                            })
                            .inner
                    };
                    changed = out.response.changed();
                    let galley_pos = out.galley_pos;
                    let galley = out.galley.clone();

                    // Current line highlight + status numbers.
                    if let Some(range) = out.cursor_range {
                        let prim = range.primary;
                        if settings.editor_highlight_current_line {
                            let r = galley.pos_from_cursor(prim).translate(galley_pos.to_vec2());
                            let clip = ui.clip_rect();
                            let line_rect = Rect::from_min_max(
                                Pos2::new(clip.left().max(origin.x + gutter_w), r.top()),
                                Pos2::new(clip.right(), r.bottom()),
                            );
                            ui.painter().rect_filled(line_rect, CornerRadius::ZERO, alpha(theme.fg_primary, 0.035));
                        }
                        let (ln, col) = match doc.cur_cache {
                            Some((k, i, lc)) if k == content_key && i == prim.index.0 => lc,
                            _ => {
                                let lc = line_col(&doc.content, prim.index.0);
                                // Text edited this very frame: don't cache under the old fingerprint.
                                doc.cur_cache = (!changed).then_some((content_key, prim.index.0, lc));
                                lc
                            }
                        };
                        let sel = if range.is_empty() {
                            0
                        } else {
                            let [lo, hi] = range.sorted_cursors();
                            hi.index.0 - lo.index.0
                        };
                        cursor_info = (ln, col, sel);
                    }

                    // Line-number gutter, sticky horizontally, aligned to galley rows.
                    let clip = ui.clip_rect();
                    let gp = ui.painter().with_clip_rect(Rect::from_min_max(
                        Pos2::new(origin.x, clip.top()),
                        Pos2::new(origin.x + gutter_w, clip.bottom()),
                    ));
                    gp.rect_filled(
                        Rect::from_min_max(Pos2::new(origin.x, clip.top()), Pos2::new(origin.x + gutter_w, clip.bottom())),
                        CornerRadius::ZERO,
                        theme.bg_terminal,
                    );
                    // One pass over the rows (O(n)); numbers and bookmarks on each line's first row.
                    let cur_ln = cursor_info.0;
                    let mut visible_lines: Vec<(f32, usize)> = Vec::new();
                    {
                        let mut ln = 0usize;
                        let mut first = true;
                        for row in galley.rows.iter() {
                            let is_first = first;
                            if is_first {
                                ln += 1;
                            }
                            first = row.ends_with_newline;
                            let y = galley_pos.y + row.pos.y;
                            if !is_first || y + row_h < clip.top() {
                                continue;
                            }
                            if y > clip.bottom() {
                                break;
                            }
                            visible_lines.push((y, ln));
                        }
                    }
                    for &(y, ln) in &visible_lines {
                        let abs = ln + line_off;
                        if doc.bookmarks.contains(&abs) {
                            // A small diamond (same shape as the status chip) and a faint band
                            // over the line number, in a colour that reads in every theme.
                            let col = bookmark_color(theme);
                            let c = Pos2::new(origin.x + 8.0, y + row_h * 0.5);
                            gp.rect_filled(
                                Rect::from_min_max(Pos2::new(origin.x + 1.0, y + 1.0), Pos2::new(origin.x + gutter_w - 2.0, y + row_h - 1.0)),
                                CornerRadius::same(3),
                                alpha(col, 0.10),
                            );
                            let r = 3.6;
                            gp.add(egui::Shape::convex_polygon(
                                vec![c + Vec2::new(0.0, -r), c + Vec2::new(r, 0.0), c + Vec2::new(0.0, r), c + Vec2::new(-r, 0.0)],
                                col,
                                Stroke::NONE,
                            ));
                        }
                        if settings.editor_line_numbers {
                            gp.text(
                                Pos2::new(origin.x + gutter_w - 12.0, y + 6.0),
                                egui::Align2::RIGHT_TOP,
                                abs.to_string(),
                                FontId::monospace(font_size - 1.5),
                                if ln == cur_ln {
                                    theme.fg_primary
                                } else {
                                    alpha(theme.term_muted, if line_exact { 0.75 } else { 0.45 })
                                },
                            );
                        }
                    }
                    if settings.editor_line_numbers {
                        gp.line_segment(
                            [Pos2::new(origin.x + gutter_w - 0.5, clip.top()), Pos2::new(origin.x + gutter_w - 0.5, clip.bottom())],
                            Stroke::new(1.0, alpha(theme.border, 0.7)),
                        );
                    }
                    // Click a line number to bookmark that line.
                    let gutter_rect = Rect::from_min_max(
                        Pos2::new(origin.x, clip.top()),
                        Pos2::new(origin.x + gutter_w - 2.0, clip.bottom()),
                    );
                    let g_resp = ui
                        .interact(gutter_rect, ui.scope_id().with(("ams_gutter", doc.id)), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if g_resp.clicked()
                        && let Some(p) = g_resp.interact_pointer_pos()
                        && let Some(&(_, ln)) = visible_lines.iter().rev().find(|(y, _)| *y <= p.y)
                    {
                        let abs = ln + line_off;
                        if !doc.bookmarks.remove(&abs) {
                            doc.bookmarks.insert(abs);
                        }
                    }

                    if doc.scroll_to_sel && !returning {
                        doc.scroll_to_sel = false;
                        if let Some(range) = out.cursor_range {
                            let r = galley.pos_from_cursor(range.primary).translate(galley_pos.to_vec2());
                            ui.scroll_to_rect(r.expand2(Vec2::new(40.0, row_h * 2.0)), Some(Align::Center));
                        }
                    }
                });
            });
            if !returning {
                doc.last_scroll_y = scroll_out.state.clamped_offset().y;
            } else if doc.scroll_to_sel {
                // The pending jump to the cursor (e.g. a followed log that grew) wins next frame.
                doc.pending_scroll_y = None;
            }
            // Big files: keep scrolling past the edge of the window to load the next/previous one.
            if let Some(total) = doc.tail_of {
                let off = scroll_out.state.clamped_offset().y;
                let at_top = off <= 0.5;
                let at_bottom = off + scroll_out.inner_rect.height() >= scroll_out.content_size.y - 1.0;
                let key = egui::Id::NULL.with(("ams_edge", doc.id));
                let (was_top, was_bottom): (bool, bool) = ui.data(|d| d.get_temp(key)).unwrap_or((false, false));
                ui.data_mut(|d| d.insert_temp(key, (at_top, at_bottom)));
                let wheel: f32 = ui.input(|i| {
                    i.raw
                        .events
                        .iter()
                        .map(|e| match e {
                            egui::Event::MouseWheel { delta, .. } => delta.y,
                            _ => 0.0,
                        })
                        .sum()
                });
                let over = ui.rect_contains_pointer(body_ui_rect);
                if over && !doc.dirty && !doc.poll_inflight && wheel != 0.0 {
                    let end = doc.win_start + doc.size_bytes as u64;
                    if wheel < 0.0 && at_bottom && was_bottom && end + 1 < total {
                        actions.push(AppAction::EditorWindow(doc.id, WindowMove::Later));
                    } else if wheel > 0.0 && at_top && was_top && doc.win_start > 0 {
                        actions.push(AppAction::EditorWindow(doc.id, WindowMove::Earlier));
                    }
                }
                // File map: the whole file as a slim track down the right edge. The lit segment is
                // the part loaded now, the notch inside it is where you're reading; arrows show
                // that more lies above/below. Click or drag to jump anywhere.
                if !show_minimap {
                    // User hid the big-file minimap in Editor settings.
                } else if map_big {
                    big_map(ui, theme, doc, content_key, map_rect, off, scroll_out.inner_rect.height(), scroll_out.content_size.y, total, actions);
                } else {
                let mb = |b: u64| b as f64 / 1048576.0;
                let end = doc.win_start + doc.size_bytes as u64;
                let id = egui::Id::NULL.with(("ams_file_map", doc.id));
                let resp = ui.interact(map_rect, id, egui::Sense::click_and_drag());
                let track = Rect::from_min_max(
                    Pos2::new(map_rect.center().x - 3.0, map_rect.top() + 16.0),
                    Pos2::new(map_rect.center().x + 3.0, map_rect.bottom() - 16.0),
                );
                let hot = resp.hovered() || resp.dragged();
                ui.painter().rect_filled(track, CornerRadius::same(3), alpha(theme.fg_primary, if hot { 0.2 } else { 0.11 }));
                let fy = |b: u64| track.top() + track.height() * (b as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                let y0 = fy(doc.win_start);
                let y1 = fy(end).max(y0 + 10.0).min(track.bottom());
                let lit = Rect::from_min_max(Pos2::new(track.left() - 1.0, y0), Pos2::new(track.right() + 1.0, y1));
                let busy = doc.poll_inflight;
                ui.painter().rect_filled(lit, CornerRadius::same(4), alpha(theme.accent, if busy { 0.45 } else { 0.9 }));
                if doc.dirty {
                    ui.painter().rect_stroke(lit.expand(1.0), CornerRadius::same(5), Stroke::new(1.0, theme.status_warn), egui::StrokeKind::Outside);
                }
                // Where you are inside the loaded part.
                let content_h = scroll_out.content_size.y.max(1.0);
                let reading = ((off + scroll_out.inner_rect.height() * 0.5) / content_h).clamp(0.0, 1.0);
                let ry = lit.top() + lit.height() * reading;
                ui.painter().line_segment(
                    [Pos2::new(map_rect.center().x - 6.0, ry), Pos2::new(map_rect.center().x + 6.0, ry)],
                    Stroke::new(2.0, theme.fg_primary),
                );
                // Arrows: more file above / below.
                let arrow = |up: bool, lit_now: bool| {
                    let c = Pos2::new(map_rect.center().x, if up { map_rect.top() + 8.0 } else { map_rect.bottom() - 8.0 });
                    let d = if up { -1.0 } else { 1.0 };
                    let pts = vec![c + Vec2::new(-4.5, -2.5 * d), c + Vec2::new(4.5, -2.5 * d), c + Vec2::new(0.0, 3.0 * d)];
                    let col = alpha(theme.accent, if lit_now { 1.0 } else { 0.5 });
                    ui.painter().add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
                };
                if doc.win_start > 0 {
                    arrow(true, at_top);
                }
                if end + 1 < total {
                    arrow(false, at_bottom);
                }
                let hover = if doc.dirty {
                    "Save your changes to move to another part of the file".to_string()
                } else {
                    let f = resp
                        .hover_pos()
                        .map(|h| ((h.y - track.top()) / track.height()).clamp(0.0, 1.0));
                    format!(
                        "{:.1} MB above  ·  {:.1} MB below\n{}",
                        mb(doc.win_start),
                        mb(total.saturating_sub(end)),
                        f.map_or("Click or drag to jump".to_string(), |f| format!(
                            "Click to jump to {:.1} MB ({:.0}%)",
                            mb((f as f64 * total as f64) as u64),
                            f * 100.0
                        ))
                    )
                };
                resp.clone().on_hover_text_at_pointer(hover);
                if hot && !doc.dirty {
                    if let Some(h) = resp.hover_pos() {
                        ui.painter().line_segment(
                            [Pos2::new(map_rect.left() + 2.0, h.y), Pos2::new(map_rect.right() - 2.0, h.y)],
                            Stroke::new(1.5, alpha(theme.fg_primary, 0.7)),
                        );
                    }
                }
                if !doc.dirty
                    && !doc.poll_inflight
                    && (resp.drag_stopped() || resp.clicked())
                    && let Some(p) = resp.interact_pointer_pos().or(resp.hover_pos())
                {
                    let f = ((p.y - track.top()) / track.height()).clamp(0.0, 1.0);
                    actions.push(AppAction::EditorWindow(doc.id, WindowMove::Seek((f as f64 * total as f64) as u64)));
                }
                }
            }
        });

        if changed {
            if !doc.typing {
                if let Some(prev) = doc.last_committed.take() {
                    doc.undo.push((prev, pre_edit_cursor));
                    if doc.undo.len() > EditorDoc::UNDO_LIMIT {
                        doc.undo.remove(0);
                    }
                    doc.redo.clear();
                }
                doc.typing = true;
            }
            doc.refresh_key();
            doc.dirty = doc.content_key != doc.saved_hash;
            doc.cur_cache = None;
            doc.lines_cache = None;
            doc.mini = None;
            doc.csv_cache = None;
            doc.status_note = None;
        } else if doc.typing && !ctx.memory(|m| m.has_focus(te_id)) {
            doc.typing = false;
            doc.commit();
        }
        if doc.want_focus && !(ed.find.focus || ed.find.goto_open && ed.find.focus) {
            ctx.memory_mut(|m| m.request_focus(te_id));
            doc.want_focus = false;
        }
        focused_edit = cursor_info;
        dirty_now = doc.dirty;
    }
    let _ = dirty_now;

    // ── Status bar ──
    // The right-hand group (language, wrap, indent…) is placed first; the left group gets the
    // space that remains, so long host names truncate instead of overlapping it.
    let status_inner = status.shrink2(Vec2::new(12.0, 0.0));
    let right_used = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(status_inner)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| {
                let d = &ed.docs[ed.active];
                ui.spacing_mut().item_spacing.x = 2.0;
                if let Some(v) = &d.viewer {
                    ui.add(egui::Label::new(RichText::new(format!("{}  ·  {}", v.status(), fmt_size(d.size_bytes))).size(11.0).monospace().color(theme.fg_muted)).truncate());
                } else if let Some(img) = &d.image {
                    ui.label(
                        RichText::new(format!(
                            "{} × {} px  ·  {}",
                            img.width,
                            img.height,
                            fmt_size(d.size_bytes)
                        ))
                        .size(11.0)
                        .monospace()
                        .color(theme.fg_muted),
                    );
                } else {
                let key = rule_key(&file_name);
                let mut new_rule: Option<EditorRule> = None;
                let base = {
                    let mut r = rule.clone();
                    r.ext = key.clone();
                    r
                };

                // Narrow tiles keep only the interactive chips (syntax, wrap,
                // indent); size / line endings / encoding move to the tooltip.
                let size_eol = format!(
                    "{}  ·  {}",
                    fmt_size(d.size_bytes.max(d.content.len())),
                    if d.crlf { "CRLF" } else { "LF" }
                );
                // As the editor narrows, the least useful items go first: size and encoding,
                // then line endings, then the indent and wrap chips (they move into the
                // language menu, so nothing becomes unreachable).
                let w = status_inner.width();
                let (show_size, show_eol, show_indent, show_wrap) = (w >= 640.0, w >= 540.0, w >= 460.0, w >= 380.0);
                let enc_resp = chip(ui, &d.encoding.label(), theme).on_hover_text("Encoding — reopen or save the file with another one");
                encoding_menu(&enc_resp, d, theme, actions);
                if show_size {
                    ui.label(RichText::new(&size_eol).size(11.0).color(theme.fg_muted));
                } else if show_eol {
                    ui.label(RichText::new(if d.crlf { "CRLF" } else { "LF" }).size(11.0).color(theme.fg_muted))
                        .on_hover_text(&size_eol);
                }

                let lang_resp = chip(ui, lang.name, theme).on_hover_text(if show_eol {
                    String::new()
                } else {
                    size_eol.clone()
                });
                egui::Popup::menu(&lang_resp).show(|ui| {
                    ui.set_min_width(190.0);
                    if !show_wrap && crate::menu::check(ui, "Word wrap", rule.word_wrap, theme) {
                        let mut r = base.clone();
                        r.word_wrap = !r.word_wrap;
                        new_rule = Some(r);
                        ui.close();
                    }
                    if !show_indent {
                        crate::menu::submenu(ui, "Indentation", theme, |ui| {
                            if let Some(r) = indent_menu(ui, &rule, &base, &key, theme) {
                                new_rule = Some(r);
                            }
                        });
                        crate::menu::divider(ui, theme);
                    }
                    crate::menu::section(ui, &format!("Syntax for .{key} files"), theme);
                    if crate::menu::check(ui, "Auto-detect", rule.syntax == "auto", theme) {
                        let mut r = base.clone();
                        r.syntax = "auto".into();
                        new_rule = Some(r);
                        ui.close();
                    }
                    crate::menu::divider(ui, theme);
                    egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                        for l in LANGS.iter() {
                            if crate::menu::check(ui, l.name, rule.syntax == l.id, theme) {
                                let mut r = base.clone();
                                r.syntax = l.id.to_string();
                                new_rule = Some(r);
                                ui.close();
                            }
                        }
                    });
                });

                if show_wrap {
                    let wrap_resp = chip(ui, if rule.word_wrap { "Wrap: on" } else { "Wrap: off" }, theme)
                        .on_hover_text(format!("Applies to all .{key} files"));
                    if wrap_resp.clicked() {
                        let mut r = base.clone();
                        r.word_wrap = !r.word_wrap;
                        new_rule = Some(r);
                    }
                }

                if show_indent {
                    let ind = if rule.use_spaces { format!("Spaces: {}", rule.tab_width) } else { format!("Tabs: {}", rule.tab_width) };
                    let ind_resp = chip(ui, &ind, theme);
                    egui::Popup::menu(&ind_resp).show(|ui| {
                        ui.set_min_width(170.0);
                        if let Some(r) = indent_menu(ui, &rule, &base, &key, theme) {
                            new_rule = Some(r);
                        }
                    });
                }
                if let Some(r) = new_rule {
                    actions.push(AppAction::EditorSetRule(r));
                }
                }
            },
        )
        .response
        .rect;
    let left_rect = Rect::from_min_max(
        status_inner.min,
        Pos2::new((right_used.left() - 12.0).max(status_inner.left() + 40.0), status_inner.max.y),
    );
    let mut map_toggle = false;
    let mut bm_chip_next = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
        // Narrow editors: the left items get cut off instead of running under the right ones.
        ui.set_clip_rect(left_rect.intersect(ui.clip_rect()));
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let d = &ed.docs[ed.active];
            if let Some(v) = &d.viewer {
                ui.label(RichText::new(v.kind()).size(10.5).color(theme.accent));
            } else if d.image.is_some() {
                ui.label(RichText::new("Quick Look").size(10.5).color(theme.accent));
            } else if d.renders_markdown(settings) {
                ui.label(RichText::new("Markdown").size(10.5).color(theme.accent));
            } else {
                let (ln, col, sel) = focused_edit;
                let (off, exact) = (d.line_base.max(1) as usize - 1, d.line_exact);
                let mut t = format!("Ln {}{}, Col {col}", if exact { "" } else { "~" }, ln + off);
                if sel > 0 {
                    t.push_str(&format!("  ·  {sel} selected"));
                }
                ui.label(RichText::new(t).font(FontId::monospace(11.0)).color(theme.fg_muted));
            }
            if let Some(total) = d.tail_of {
                let mb = |b: u64| b as f64 / 1048576.0;
                let (win_start, win_len) = (d.win_start, d.size_bytes as u64);
                // Narrow: the range alone says it is a part of a big file.
                if left_rect.width() >= 300.0 {
                    ui.label(
                        RichText::new(" BIG FILE ")
                            .size(10.0)
                            .strong()
                            .color(theme.status_warn)
                            .background_color(alpha(theme.status_warn, 0.16)),
                    );
                }
                ui.label(
                    RichText::new(format!(
                        "{:.1}–{:.1} of {:.1} MB",
                        mb(win_start),
                        mb(win_start + win_len),
                        mb(total)
                    ))
                    .size(10.5)
                    .color(theme.fg_primary),
                )
                .on_hover_text("This file is too big to open whole, so you see one part of it at a time. You can edit that part and save: only it is rewritten. Scroll past the top/bottom, use the map on the right edge, or Start / Earlier / Later / End to move (save first). Find searches the whole file. Follow at the end to watch it grow.");
                if settings.editor_show_minimap {
                    let chip = ui
                        .add(
                            egui::Label::new(
                                RichText::new(if ed.map_big { " ▥ Map ▸ " } else { " ▥ Map " })
                                    .size(10.5)
                                    .color(if ed.map_big { theme.accent } else { theme.fg_muted })
                                    .background_color(alpha(theme.accent, if ed.map_big { 0.16 } else { 0.07 })),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Show a large map of the file: a miniature of the part that is loaded, and black where the rest of the file is. Click or drag it to move around fast.");
                    if chip.clicked() {
                        map_toggle = true;
                    }
                }
            } else if d.read_only && d.image.is_none() && d.viewer.is_none() && left_rect.width() > 170.0 {
                ui.label(RichText::new("READ-ONLY").size(10.5).color(theme.status_warn));
            }
            if !d.bookmarks.is_empty() {
                let n = d.bookmarks.len();
                let chip = ui
                    .add(
                        egui::Label::new(
                            RichText::new(format!(" ◆ {n} "))
                                .size(10.5)
                                .color(bookmark_color(theme))
                                .background_color(alpha(bookmark_color(theme), 0.12)),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!(
                        "{n} bookmark{} — click or F2 for the next one, Shift+F2 for the previous.\nCtrl+F2 or a click on a line number adds / removes one.",
                        if n == 1 { "" } else { "s" }
                    ));
                if chip.clicked() {
                    bm_chip_next = true;
                }
            }
            if d.saving {
                ui.label(RichText::new("◌ Saving…").size(11.0).color(theme.accent));
            } else if d.dirty {
                ui.label(RichText::new("● modified").size(11.0).color(theme.status_warn));
            }
            if let Some((note, is_err)) = &d.status_note {
                ui.add(
                    egui::Label::new(
                        RichText::new(note)
                            .size(10.5)
                            .color(if *is_err { theme.status_err } else { theme.status_ok }),
                    )
                    .truncate(),
                )
                .on_hover_text(note);
            }
            {
                let col = origin_color(theme, d);
                let remote = !d.on_this_pc();
                let text = if d.path.starts_with("filter://") {
                    "●  Filtered view — read-only".to_string()
                } else if remote {
                    origin_label(&d.origin, &d.origin_detail)
                } else {
                    "●  This PC".to_string()
                };
                let resp = ui
                    .add(
                        egui::Label::new(RichText::new(text).size(11.0).color(col))
                            .truncate()
                            .sense(if remote { Sense::click() } else { Sense::hover() }),
                    )
                    .on_hover_text(if remote {
                        format!("{}\nClick to go to this session's terminal", d.path)
                    } else {
                        d.path.clone()
                    });
                if remote && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    actions.push(AppAction::EditorGotoSession(d.session_id.clone()));
                }
            }
        });
    });
    if map_toggle {
        ed.map_big = !ed.map_big;
    }
    if bm_chip_next && let Some(id) = ed.docs.get(ed.active).map(|d| d.id) {
        let ctx = ui.ctx().clone();
        ed.jump_bookmark(&ctx, id, true);
    }
}

/// The encoding chip's menu: read the file again in another encoding, write it in another one,
/// or look at its bytes.
fn encoding_menu(resp: &egui::Response, d: &EditorDoc, theme: &AppTheme, actions: &mut Vec<AppAction>) {
    use crate::menu;
    egui::Popup::menu(resp).show(|ui| {
        ui.set_min_width(250.0);
        let windowed = d.tail_of.is_some();
        menu::submenu(ui, "Reopen with encoding", theme, |ui| {
            ui.set_min_width(250.0);
            if d.dirty {
                ui.label(RichText::new("Save or undo your changes first").size(11.0).color(theme.fg_muted));
            }
            for enc in text_encoding::choices() {
                let disabled = d.dirty || windowed;
                if menu::row(ui, &enc.description(), menu::Opts { checked: enc == d.encoding, disabled, ..Default::default() }, theme).clicked() {
                    actions.push(AppAction::EditorEncoding { doc_id: d.id, encoding: enc, reopen: true });
                    ui.close();
                }
            }
        });
        menu::submenu(ui, "Save with encoding", theme, |ui| {
            ui.set_min_width(250.0);
            for enc in text_encoding::choices() {
                let disabled = d.read_only || d.saving || windowed;
                if menu::row(ui, &enc.description(), menu::Opts { checked: enc == d.encoding, disabled, ..Default::default() }, theme).clicked() {
                    actions.push(AppAction::EditorEncoding { doc_id: d.id, encoding: enc, reopen: false });
                    ui.close();
                }
            }
        });
        menu::divider(ui, theme);
        if menu::item_enabled(ui, !d.dirty && !windowed, "Show bytes (hex)", None, theme) {
            actions.push(AppAction::EditorShowHex(d.id));
            ui.close();
        }
    });
}

fn render_image_preview_body(
    ui: &mut Ui,
    doc: &mut EditorDoc,
    body: Rect,
    ctx: &egui::Context,
    theme: &AppTheme,
) {
    let Some(img) = doc.image.as_mut() else {
        return;
    };
    if img.texture.is_none() && !img.rgba.is_empty() && img.width > 0 && img.height > 0 {
        let color_image = egui::ColorImage::from_rgba_unmultiplied(
            [img.width as usize, img.height as usize],
            &img.rgba,
        );
        let tex = ctx.load_texture(
            format!("ams_img_{}", doc.id),
            color_image,
            egui::TextureOptions::LINEAR,
        );
        img.texture = Some(tex);
        img.rgba.clear();
        img.rgba.shrink_to_fit();
    }
    let Some(tex) = &img.texture else {
        return;
    };
    let (w, h) = (img.width.max(1) as f32, img.height.max(1) as f32);
    let draw_size = if img.fit {
        let avail = (body.size() - Vec2::splat(32.0)).max(Vec2::splat(40.0));
        let scale = (avail.x / w).min(avail.y / h).min(1.0).max(0.05);
        Vec2::new((w * scale).round(), (h * scale).round())
    } else {
        Vec2::new((w * img.zoom).round(), (h * img.zoom).round())
    };
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::both()
            .id_salt(("ams_editor_img", doc.id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail = ui.available_size();
                let pad_x = ((avail.x - draw_size.x) * 0.5).max(16.0);
                let pad_y = ((avail.y - draw_size.y) * 0.5).max(16.0);
                ui.add_space(pad_y);
                ui.horizontal(|ui| {
                    ui.add_space(pad_x);
                    let (r, _) = ui.allocate_exact_size(draw_size, Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(4), theme.bg_panel);
                    ui.painter().image(
                        tex.id(),
                        r,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                });
            });
    });
}

fn render_csv_table_body(
    ui: &mut Ui,
    doc: &mut EditorDoc,
    sep: char,
    body: Rect,
    theme: &AppTheme,
) {
    const MAX_TABLE_ROWS: usize = 2000;
    let needs_reparse = !matches!(&doc.csv_cache, Some((k, _)) if *k == doc.content_key);
    if needs_reparse {
        let rows = parse_delimited_rows(&doc.content, sep, MAX_TABLE_ROWS);
        doc.csv_cache = Some((doc.content_key, rows));
    }
    let rows = match &doc.csv_cache {
        Some((_, r)) => r.as_slice(),
        None => &[],
    };
    if rows.is_empty() {
        ui.scope_builder(egui::UiBuilder::new().max_rect(body.shrink(16.0)), |ui| {
            ui.label(RichText::new("Empty table").size(12.5).color(theme.fg_muted));
        });
        return;
    }
    let num_cols = rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
    let mut col_widths = vec![80.0f32; num_cols];
    for r in rows.iter().take(120) {
        for (c, cell) in r.iter().enumerate() {
            let w = (cell.chars().count().min(36) as f32 * 7.6 + 20.0).clamp(70.0, 260.0);
            col_widths[c] = col_widths[c].max(w);
        }
    }
    let row_h = 24.0;
    let total_w: f32 = col_widths.iter().sum();

    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::both()
            .id_salt(("ams_editor_csv", doc.id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for (row_idx, row) in rows.iter().enumerate() {
                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(total_w.max(body.width()), row_h), Sense::hover());
                    if !ui.is_rect_visible(row_rect) {
                        continue;
                    }
                    let is_hdr = row_idx == 0;
                    if is_hdr {
                        ui.painter().rect_filled(row_rect, CornerRadius::ZERO, theme.bg_panel);
                    } else if row_idx % 2 == 1 {
                        ui.painter().rect_filled(row_rect, CornerRadius::ZERO, alpha(theme.fg_primary, 0.025));
                    }
                    ui.painter().line_segment(
                        [Pos2::new(row_rect.left(), row_rect.bottom()), Pos2::new(row_rect.right(), row_rect.bottom())],
                        Stroke::new(1.0, alpha(theme.border, if is_hdr { 0.9 } else { 0.45 })),
                    );
                    let mut x = row_rect.left();
                    for (c_idx, cw) in col_widths.iter().enumerate() {
                        let cell_rect = Rect::from_min_size(Pos2::new(x, row_rect.top()), Vec2::new(*cw, row_h));
                        if c_idx > 0 {
                            ui.painter().line_segment(
                                [Pos2::new(x, row_rect.top()), Pos2::new(x, row_rect.bottom())],
                                Stroke::new(1.0, alpha(theme.border, 0.45)),
                            );
                        }
                        if let Some(val) = row.get(c_idx)
                            && !val.is_empty()
                        {
                            let mut cell_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(cell_rect.shrink2(Vec2::new(8.0, 2.0)))
                                    .layout(egui::Layout::left_to_right(Align::Center)),
                            );
                            let rt = if is_hdr {
                                RichText::new(val).size(11.5).strong().color(theme.fg_primary)
                            } else {
                                RichText::new(val).size(11.5).monospace().color(theme.fg_primary)
                            };
                            if cell_ui.add(egui::Label::new(rt).truncate().sense(Sense::click())).clicked() {
                                ui.ctx().copy_text(val.clone());
                            }
                        }
                        x += *cw;
                    }
                }
                if rows.len() >= MAX_TABLE_ROWS {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("  Showing first {MAX_TABLE_ROWS} rows — switch to Raw to inspect the rest."))
                            .size(11.0)
                            .color(theme.fg_muted),
                    );
                }
            });
    });
}

const BIG_MAP_W: f32 = 132.0;

/// Per-row summary of the loaded text for the big map: relative line length and a flag
/// (1 = WARN, 2 = ERROR) so problems stand out in the miniature.
fn mini_rows(text: &str, rows: usize) -> Vec<(f32, u8)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let n = lines.len().max(1);
    (0..rows)
        .map(|r| {
            let (a, b) = (r * n / rows, ((r + 1) * n / rows).max(r * n / rows + 1).min(n));
            let (mut sum, mut flag) = (0usize, 0u8);
            for l in &lines[a.min(n - 1)..b] {
                sum += l.len().min(120);
                if flag < 2 && (l.contains("ERROR") || l.contains("FATAL") || l.contains("Exception")) {
                    flag = 2;
                } else if flag < 1 && l.contains("WARN") {
                    flag = 1;
                }
            }
            let cnt = (b - a).max(1);
            ((sum as f32 / cnt as f32 / 120.0).clamp(0.0, 1.0), flag)
        })
        .collect()
}

/// The large file map. Top and bottom are black: that part of the file isn't loaded (click to
/// load it). The middle is a miniature of the loaded text with a draggable box for what is on
/// screen — the part you can scroll through without any waiting.
#[allow(clippy::too_many_arguments)]
fn big_map(
    ui: &mut Ui,
    theme: &AppTheme,
    doc: &mut EditorDoc,
    key: u64,
    rect: Rect,
    off: f32,
    view_h: f32,
    content_h: f32,
    total: u64,
    actions: &mut Vec<AppAction>,
) {
    let mb = |b: u64| b as f64 / 1048576.0;
    let end = doc.win_start + doc.size_bytes as u64;
    let (above, below) = (doc.win_start, total.saturating_sub(end));
    let r = rect.shrink2(Vec2::new(4.0, 4.0));
    let (has_top, has_bot) = (above > 0, below > 1);
    let mid_frac = match (has_top, has_bot) {
        (true, true) => 0.6,
        (false, false) => 1.0,
        _ => 0.75,
    };
    let side = r.height() * (1.0 - mid_frac);
    let top_h = match (has_top, has_bot) {
        (true, true) => side * (above as f32 / (above + below).max(1) as f32).clamp(0.25, 0.75),
        (true, false) => side,
        _ => 0.0,
    };
    let bot_h = if has_bot { side - top_h } else { 0.0 };
    let top = Rect::from_min_size(r.min, Vec2::new(r.width(), top_h));
    let mid = Rect::from_min_max(Pos2::new(r.left(), top.bottom()), Pos2::new(r.right(), r.bottom() - bot_h));
    let bot = Rect::from_min_max(Pos2::new(r.left(), mid.bottom()), r.max);

    let id = egui::Id::NULL.with(("ams_big_map", doc.id));
    let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
    let painter = ui.painter().clone();
    let dark = Color32::from_black_alpha(150);
    let busy = doc.poll_inflight || doc.dirty;

    // Black = not loaded, with cached chunk accent markers.
    for (area, has, label) in [(top, has_top, format!("▲ {:.1} MB", mb(above))), (bot, has_bot, format!("▼ {:.1} MB", mb(below)))] {
        if !has {
            continue;
        }
        painter.rect_filled(area, CornerRadius::same(3), dark);
        for c in &doc.chunk_cache {
            if c.win_start == doc.win_start {
                continue;
            }
            let c_end = c.win_start + c.bytes.len() as u64;
            if area == top && c.win_start < doc.win_start && above > 0 {
                let s = c.win_start;
                let e = c_end.min(doc.win_start);
                let y0 = area.top() + (s as f32 / above as f32) * area.height();
                let y1 = (area.top() + (e as f32 / above as f32) * area.height()).max(y0 + 3.0).min(area.bottom());
                let band = Rect::from_min_max(Pos2::new(area.left() + 2.0, y0), Pos2::new(area.right() - 2.0, y1));
                painter.rect_filled(band, CornerRadius::same(2), alpha(theme.accent, 0.28));
                painter.rect_filled(
                    Rect::from_min_max(band.left_top(), Pos2::new(band.left() + 2.5, band.bottom())),
                    CornerRadius::same(1),
                    alpha(theme.accent, 0.85),
                );
            } else if area == bot && c_end > end && below > 0 {
                let s = c.win_start.max(end);
                let e = c_end.min(total);
                let y0 = area.top() + ((s - end) as f32 / below as f32) * area.height();
                let y1 = (area.top() + ((e - end) as f32 / below as f32) * area.height()).max(y0 + 3.0).min(area.bottom());
                let band = Rect::from_min_max(Pos2::new(area.left() + 2.0, y0), Pos2::new(area.right() - 2.0, y1));
                painter.rect_filled(band, CornerRadius::same(2), alpha(theme.accent, 0.28));
                painter.rect_filled(
                    Rect::from_min_max(band.left_top(), Pos2::new(band.left() + 2.5, band.bottom())),
                    CornerRadius::same(1),
                    alpha(theme.accent, 0.85),
                );
            }
        }
        if area.height() > 18.0 {
            painter.text(area.center(), egui::Align2::CENTER_CENTER, label, FontId::monospace(10.0), alpha(theme.fg_muted, 0.85));
        }
    }

    // Miniature of the loaded text.
    painter.rect_filled(mid, CornerRadius::same(3), alpha(theme.fg_primary, 0.05));
    let rows = ((mid.height() / 2.0) as usize).clamp(1, 600);
    if !matches!(&doc.mini, Some((k, n, _)) if *k == key && *n == rows) {
        doc.mini = Some((key, rows, mini_rows(&doc.content, rows)));
    }
    if let Some((_, _, v)) = &doc.mini {
        let rh = mid.height() / rows as f32;
        let inner_w = mid.width() - 8.0;
        let shapes: Vec<egui::Shape> = v
            .iter()
            .enumerate()
            .filter(|(_, (w, f))| *w > 0.0 || *f > 0)
            .map(|(i, (w, f))| {
                let col = match f {
                    2 => alpha(theme.status_err, 0.9),
                    1 => alpha(theme.status_warn, 0.8),
                    _ => alpha(theme.fg_primary, 0.3),
                };
                let y = mid.top() + i as f32 * rh;
                egui::Shape::rect_filled(
                    Rect::from_min_size(Pos2::new(mid.left() + 4.0, y), Vec2::new((inner_w * w.max(0.08)).max(2.0), (rh - 0.5).max(1.0))),
                    CornerRadius::ZERO,
                    col,
                )
            })
            .collect();
        painter.extend(shapes);
    }
    // What is on screen now.
    let ch = content_h.max(1.0);
    let vy0 = mid.top() + mid.height() * (off / ch).clamp(0.0, 1.0);
    let vh = (mid.height() * (view_h / ch)).clamp(8.0, mid.height());
    let vy1 = (vy0 + vh).min(mid.bottom());
    let view = Rect::from_min_max(Pos2::new(mid.left(), (vy1 - vh).max(mid.top())), Pos2::new(mid.right(), vy1));
    painter.rect_filled(view, CornerRadius::same(2), alpha(theme.accent, 0.16));
    painter.rect_stroke(view, CornerRadius::same(2), Stroke::new(1.0, alpha(theme.accent, 0.9)), egui::StrokeKind::Inside);
    if mid.height() > 40.0 {
        let lab = |y: f32, a: egui::Align2, t: String| painter.text(Pos2::new(mid.right() - 3.0, y), a, t, FontId::monospace(9.0), alpha(theme.fg_muted, 0.7));
        lab(mid.top() + 1.0, egui::Align2::RIGHT_TOP, format!("{:.1}", mb(doc.win_start)));
        lab(mid.bottom() - 1.0, egui::Align2::RIGHT_BOTTOM, format!("{:.1}", mb(end)));
    }

    // Interaction.
    let hover = resp.hover_pos();
    let origin = ui.input(|i| i.pointer.press_origin());
    let grab_mid = resp.dragged() && origin.is_some_and(|o| mid.contains(o));
    let to_scroll = |p: Pos2| (((p.y - mid.top()) / mid.height().max(1.0)) * ch - view_h * 0.5).clamp(0.0, (ch - view_h).max(0.0));
    if let Some(p) = resp.interact_pointer_pos()
        && (grab_mid || (resp.clicked() && mid.contains(p)))
    {
        doc.pending_scroll_y = Some(to_scroll(p));
        ui.ctx().request_repaint();
    }
    let jump = |p: Pos2| -> Option<u64> {
        if has_top && top.contains(p) {
            let f = ((p.y - top.top()) / top.height().max(1.0)).clamp(0.0, 1.0) as f64;
            Some((f * above as f64) as u64)
        } else if has_bot && bot.contains(p) {
            let f = ((p.y - bot.top()) / bot.height().max(1.0)).clamp(0.0, 1.0) as f64;
            Some(end + (f * below as f64) as u64)
        } else {
            None
        }
    };
    if let Some(p) = hover
        && !grab_mid
    {
        if let Some(at) = jump(p) {
            let col = alpha(theme.fg_primary, 0.7);
            painter.line_segment([Pos2::new(rect.left() + 3.0, p.y), Pos2::new(rect.right() - 3.0, p.y)], Stroke::new(1.5, col));
            let tip = if busy {
                "Save your changes to load another part of the file".to_string()
            } else if let Some(cached) = doc.chunk_cache.iter().find(|c| {
                c.win_start <= at && at < c.win_start + c.bytes.len() as u64
            }) {
                format!(
                    "Cached ({:.1}–{:.1} MB) — click to jump instantly",
                    mb(cached.win_start),
                    mb(cached.win_start + cached.bytes.len() as u64),
                )
            } else {
                format!("Not loaded yet — click to load around {:.1} MB", mb(at))
            };
            resp.clone().on_hover_text_at_pointer(tip);
        } else if mid.contains(p) {
            resp.clone().on_hover_text_at_pointer(format!(
                "Loaded part: {:.1}–{:.1} MB. Drag the box (or click) to scroll through it.",
                mb(doc.win_start),
                mb(end)
            ));
        }
    }
    if !busy
        && (resp.clicked() || resp.drag_stopped())
        && let Some(p) = resp.interact_pointer_pos().or(hover)
        && !grab_mid
        && let Some(at) = jump(p)
    {
        actions.push(AppAction::EditorWindow(doc.id, WindowMove::Seek(at)));
    }
}

impl EditorState {
    fn want_text_focus(&mut self) {
        if let Some(d) = self.docs.get_mut(self.active) {
            d.want_focus = true;
        }
    }
}

/// Short origin text for the status bar. A session title that already names `user@host` (a
/// terminal title with its cwd) would repeat the identity, so show the identity alone then.
fn origin_label(origin: &str, detail: &str) -> String {
    if detail.is_empty() {
        format!("●  {origin}")
    } else if origin.is_empty() || origin.contains('@') || origin.contains(detail) {
        format!("●  {detail}")
    } else {
        format!("●  {origin}  ·  {detail}")
    }
}

fn fmt_size(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.2} MB", n as f64 / 1048576.0)
    }
}

#[allow(dead_code)]
fn _unused(_: &Lang) {}

#[cfg(test)]
mod origin_tests {
    use super::origin_label;

    #[test]
    fn origin_is_not_repeated() {
        assert_eq!(origin_label("dev@box: /var/log", "dev@10.0.0.1:22"), "●  dev@10.0.0.1:22");
        assert_eq!(origin_label("prod", "dev@10.0.0.1:22"), "●  prod  ·  dev@10.0.0.1:22");
        assert_eq!(origin_label("prod", ""), "●  prod");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn markdown_opens_rendered_and_its_boxes_change_the_text() {
        let mut ed = EditorState::default();
        ed.open_remote("s".into(), ("root".into(), String::new()), "/srv/a.md".into(), "a.md".into(), b"# T\n\n- [ ] one\n- [x] two\n".to_vec(), None);
        let id = ed.docs[0].id;
        assert!(ed.docs[0].renders_markdown(&AppSettings::default()));
        frame_with(&mut ed, 800.0, None);
        ed.docs[0].toggle_task(7);
        assert!(ed.docs[0].dirty && ed.docs[0].content.contains("- [x] one"));
        assert!(ed.docs[0].undo(0) && !ed.docs[0].dirty);
        // A search result is shown in the text.
        ed.goto_line(id, 3);
        assert!(!ed.docs[0].renders_markdown(&AppSettings::default()));
        // To the side: the text here, and rendered there.
        assert!(ed.mirror_to_other_group(id));
        assert_eq!((ed.docs[0].md_preview, ed.docs[1].md_preview), (Some(false), Some(true)));
        assert!(ed.docs[1].is_markdown());
    }

    #[test]
    fn files_say_where_they_are_whichever_way_they_were_opened() {
        let mut ed = EditorState::default();
        for (sid, origin, path) in [("", THIS_PC, "C:\\docs\\a.txt"), ("loc-1", THIS_PC, "/C:/docs/b.txt"), ("ssh-1", "Web", "/srv/c.txt")] {
            ed.open_remote(sid.into(), (origin.into(), String::new()), path.into(), "f".into(), b"x".to_vec(), None);
        }
        let places: Vec<String> = ed.docs.iter().map(|d| d.place()).collect();
        assert_eq!(places, ["C:\\docs", "C:\\docs", "Web  \u{b7}  /srv"]);
    }

    #[test]
    fn mirror_view_follows_its_source_and_closes_with_it() {
        let mut ed = EditorState::default();
        ed.open_remote(String::new(), ("PC".into(), String::new()), "/a.log".into(), "a.log".into(), b"one\n".to_vec(), None);
        let src = ed.docs[0].id;
        assert!(ed.mirror_to_other_group(src));
        assert_eq!(ed.docs.len(), 2);
        let view = ed.docs.iter().find(|d| d.mirror_of == Some(src)).unwrap();
        assert!(view.read_only);
        assert_eq!(view.group, 1);
        assert_eq!(view.content, "one\n");
        // Asking again focuses the same view instead of opening another.
        assert!(ed.mirror_to_other_group(src));
        assert_eq!(ed.docs.len(), 2);

        let s = ed.doc_mut(src).unwrap();
        s.content.push_str("two\n");
        s.refresh_key();
        ed.sync_mirrors();
        assert_eq!(ed.docs.iter().find(|d| d.mirror_of == Some(src)).unwrap().content, "one\ntwo\n");

        ed.close_doc(src);
        ed.sync_mirrors();
        assert!(ed.docs.is_empty());
    }

    #[test]
    fn bookmarks_jump_forward_and_back_with_wraparound() {
        let ctx = egui::Context::default();
        let mut ed = EditorState::default();
        ed.open_remote(String::new(), ("PC".into(), String::new()), "/b.txt".into(), "b.txt".into(), b"a\nb\nc\nd\n".to_vec(), None);
        let id = ed.docs[0].id;
        assert!(!ed.jump_bookmark(&ctx, id, true));
        ed.docs[0].bookmarks.extend([2, 4]);
        assert!(ed.jump_bookmark(&ctx, id, true));
        assert_eq!(ed.docs[0].pending_sel, Some((2, 2)));
        // Backwards from the top wraps to the last bookmark.
        assert!(ed.jump_bookmark(&ctx, id, false));
        assert_eq!(ed.docs[0].pending_sel, Some((6, 6)));
    }

    #[test]
    fn side_editor_groups_move_fold_back_and_keep_focus() {
        let mut ed = EditorState::default();
        for n in ["a.log", "b.conf", "c.txt"] {
            ed.open_remote(String::new(), ("PC".into(), String::new()), format!("/{n}"), n.into(), b"x".to_vec(), None);
        }
        let id = |ed: &EditorState, n: &str| ed.docs.iter().find(|d| d.name == n).unwrap().id;
        assert!(!ed.has_side());

        // Send b.conf to the side: it becomes the focused group's active tab.
        let b = id(&ed, "b.conf");
        ed.move_to_other_group(b);
        assert!(ed.has_side());
        assert_eq!(ed.focus_group, 1);
        assert_eq!(ed.docs[ed.active].id, b);

        // New files open where the focus is.
        ed.open_remote(String::new(), ("PC".into(), String::new()), "/d.md".into(), "d.md".into(), b"x".to_vec(), None);
        assert_eq!(ed.docs.iter().find(|d| d.name == "d.md").unwrap().group, 1);

        // Focusing the main editor brings back its own active tab.
        ed.focus_group_tab(0);
        assert_eq!(ed.focus_group, 0);
        assert_eq!(ed.docs[ed.active].group, 0);

        // Closing every side tab removes the side editor.
        for n in ["b.conf", "d.md"] {
            let i = id(&ed, n);
            ed.close_doc(i);
        }
        ed.normalize_groups();
        assert!(!ed.has_side());
        assert_eq!(ed.focus_group, 0);

        // Main editor never stays empty while the side one has tabs: they fold back.
        let a = id(&ed, "a.log");
        ed.move_to_other_group(a);
        for i in ed.docs.iter().filter(|d| d.group == 0).map(|d| d.id).collect::<Vec<_>>() {
            ed.close_doc(i);
        }
        ed.normalize_groups();
        assert!(ed.docs.iter().all(|d| d.group == 0));
    }

    use super::*;

    fn rule() -> EditorRule {
        EditorRule::default()
    }

    #[test]
    fn indent_and_outdent_block() {
        let mut s = "a\nb\nc".to_string();
        let sel = apply_op(&mut s, Op::Indent, (0, 3), &rule(), None).unwrap();
        assert_eq!(s, "    a\n    b\nc");
        assert_eq!(sel.0, 0);
        let mut s2 = "    a\n    b\nc".to_string();
        apply_op(&mut s2, Op::Outdent, (0, 12), &rule(), None).unwrap();
        assert_eq!(s2, "a\nb\nc");
    }

    #[test]
    fn newline_keeps_indent_and_opens_blocks() {
        let mut s = "  foo {}".to_string();
        let at = s.len() - 1;
        let sel = apply_op(&mut s, Op::Newline, (at, at), &rule(), None).unwrap();
        assert_eq!(s, "  foo {\n      \n  }");
        assert_eq!(&s[..sel.0], "  foo {\n      ");
    }

    #[test]
    fn toggles_comments() {
        let mut s = "a\n  b\n".to_string();
        apply_op(&mut s, Op::ToggleComment, (0, 5), &rule(), Some("//")).unwrap();
        assert_eq!(s, "// a\n//   b\n");
        apply_op(&mut s, Op::ToggleComment, (0, 11), &rule(), Some("//")).unwrap();
        assert_eq!(s, "a\n  b\n");
    }

    #[test]
    fn line_moves_and_delete() {
        let mut s = "1\n2\n3".to_string();
        apply_op(&mut s, Op::MoveDown, (0, 0), &rule(), None).unwrap();
        assert_eq!(s, "2\n1\n3");
        apply_op(&mut s, Op::DeleteLine, (2, 2), &rule(), None).unwrap();
        assert_eq!(s, "2\n3");
        apply_op(&mut s, Op::Duplicate, (0, 0), &rule(), None).unwrap();
        assert_eq!(s, "2\n2\n3");
    }

    #[test]
    fn find_and_replace() {
        assert_eq!(find_in("Foo foo", "foo", 1, false, true), Some((4, 7)));
        assert_eq!(find_in("Foo foo", "foo", 0, true, true), Some((4, 7)));
        let (out, n) = replace_all("aXbx", "x", "-", false);
        assert_eq!((out.as_str(), n), ("a-b-", 2));
    }

    #[test]
    fn rule_keys_and_lookup() {
        assert_eq!(rule_key("Main.RS"), "rs");
        assert_eq!(rule_key("Makefile"), "makefile");
        assert_eq!(rule_key(".bashrc"), "bashrc");
        let s = AppSettings::default();
        assert!(!s.editor_rule_for("Makefile").use_spaces);
        assert_eq!(s.editor_rule_for("a.yml").tab_width, 2);
        assert_eq!(s.editor_rule_for("zzz.unknown").tab_width, 4);
    }

    #[test]
    fn reload_replaces_text_and_clears_dirty_and_conflict() {
        let mut ed = EditorState::default();
        ed.open_remote("s".into(), ("srv".into(), "u@h:22".into()), "/log".into(), "log".into(), b"one\n".to_vec(), Some((1, 4)));
        let id = ed.docs[0].id;
        ed.docs[0].content.push_str("edited");
        ed.docs[0].dirty = true;
        ed.docs[0].conflict = Some("x".into());
        ed.reload(id, b"one\r\ntwo\r\n".to_vec(), Some((2, 12)), None, 0, true);
        let d = &ed.docs[0];
        assert_eq!(d.content, "one\ntwo\n");
        assert!(d.crlf && !d.dirty && d.conflict.is_none());
        assert_eq!(d.stamp, Some((2, 12)));
    }

    #[test]
    fn a_search_hit_is_selected_even_when_the_window_uses_crlf() {
        let mut ed = EditorState::default();
        let raw = b"alpha\r\nbeta\r\nNEEDLE here\r\n".to_vec();
        ed.open_remote("s".into(), ("srv".into(), "u@h:22".into()), "/log".into(), "log".into(), raw.clone(), None);
        let id = ed.docs[0].id;
        let at = raw.windows(6).position(|w| w == b"NEEDLE").unwrap();
        ed.select_bytes(id, &raw, at, at + 6);
        let (a, b) = ed.docs[0].pending_sel.unwrap();
        assert_eq!(&ed.docs[0].content[a..b], "NEEDLE");
    }

    /// Renders the editor headlessly at `width`, optionally clicking at `click`, and returns the
    /// actions it produced.
    fn frame_with(ed: &mut EditorState, width: f32, click: Option<egui::Pos2>) -> Vec<AppAction> {
        let ctx = egui::Context::default();
        let theme = AppTheme::from_name(ams_core::ThemeName::default());
        let atlas = PixelIconAtlas::default();
        let settings = AppSettings::default();
        let mut actions = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 700.0));
        for frame in 0..4 {
            let mut input = egui::RawInput { screen_rect: Some(screen), time: Some(frame as f64 * 0.016), ..Default::default() };
            if let Some(p) = click {
                input.events.push(egui::Event::PointerMoved(p));
                if frame == 2 || frame == 3 {
                    input.events.push(egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed: frame == 2,
                        modifiers: Default::default(),
                    });
                }
            }
            let mut out = ctx.run_ui(input, |ui| {
                ui.scope_builder(egui::UiBuilder::new().max_rect(screen), |ui| {
                    render_editor(ui, ed, &theme, &settings, &atlas, true, &mut actions);
                });
            });
            out.textures_delta.clear();
        }
        actions
    }

    fn big_doc() -> EditorState {
        let mut ed = EditorState::default();
        let text = "[17/12/2026 02:32:37][DEBUG] some log line with a fair amount of text on it\n".repeat(400);
        ed.open_remote(
            "s".into(),
            ("a-rather-long-session-name".into(), "dev@10.0.0.5:22".into()),
            "/var/log/vfr/vfr-service-1.log".into(),
            "vfr-service-1.log".into(),
            text.into_bytes(),
            None,
        );
        ed.mark_tail("s", "/var/log/vfr/vfr-service-1.log", 100_000_000, 61_300_000);
        ed.visible = true;
        ed
    }

    #[test]
    fn big_file_editor_renders_at_any_width_without_panicking() {
        for w in [320.0, 600.0, 1000.0, 1800.0] {
            let mut ed = big_doc();
            frame_with(&mut ed, w, None);
        }
    }

    #[test]
    fn clicking_the_file_map_jumps_to_that_part_of_the_file() {
        let mut ed = big_doc();
        // The map is the slim strip on the right edge, between the header and the status bar.
        let acts = frame_with(&mut ed, 1000.0, Some(Pos2::new(1000.0 - 7.0, 350.0)));
        let seek = acts.iter().find_map(|a| match a {
            AppAction::EditorWindow(_, WindowMove::Seek(at)) => Some(*at),
            _ => None,
        });
        let at = seek.expect("clicking the file map must ask to seek");
        assert!(at > 20_000_000 && at < 80_000_000, "jump target {at} should be mid-file");
    }

    fn seek_of(acts: &[AppAction]) -> Option<u64> {
        acts.iter().find_map(|a| match a {
            AppAction::EditorWindow(_, WindowMove::Seek(at)) => Some(*at),
            _ => None,
        })
    }

    #[test]
    fn the_big_map_loads_black_parts_and_scrolls_the_loaded_part() {
        let x = 1000.0 - 60.0;
        // Black area above the loaded window: jumps somewhere before it.
        let mut ed = big_doc();
        ed.map_big = true;
        let at = seek_of(&frame_with(&mut ed, 1000.0, Some(Pos2::new(x, 120.0)))).expect("top is a jump");
        assert!(at < 61_300_000, "{at} must lie before the loaded part");
        // Black area below it.
        let mut ed = big_doc();
        ed.map_big = true;
        let at = seek_of(&frame_with(&mut ed, 1000.0, Some(Pos2::new(x, 640.0)))).expect("bottom is a jump");
        assert!(at > 61_300_000, "{at} must lie after the loaded part");
        // The miniature of the loaded text scrolls it instead of loading anything.
        let mut ed = big_doc();
        ed.map_big = true;
        let acts = frame_with(&mut ed, 1000.0, Some(Pos2::new(x, 400.0)));
        assert!(seek_of(&acts).is_none());
        assert!(ed.docs[0].pending_scroll_y.is_some(), "clicking the miniature must scroll");
    }

    #[test]
    fn mini_rows_flag_errors_and_warnings() {
        let text = "ok line\nsomething ERROR here\nWARN: careful\nok\n";
        let v = mini_rows(text, 5);
        assert_eq!(v.len(), 5);
        assert!(v.iter().any(|(_, f)| *f == 2) && v.iter().any(|(_, f)| *f == 1));
    }

    #[test]
    fn a_filter_result_is_a_read_only_tab_that_replaces_its_older_self() {
        let mut ed = EditorState::default();
        ed.open_filtered("ERROR — a.log (2)".into(), "        2  ERROR x\n".into());
        ed.open_filtered("ERROR — a.log (2)".into(), "        2  ERROR y\n".into());
        assert_eq!(ed.docs.len(), 1);
        assert!(ed.docs[0].read_only && ed.docs[0].path.starts_with("filter://"));
        assert!(ed.docs[0].content.contains("ERROR y"));
    }

    #[test]
    fn go_to_a_time_selects_that_line() {
        let mut ed = EditorState::default();
        let text = "[17/12/2026 00:00:00] a\n    trace\n[17/12/2026 00:00:05] b\n[17/12/2026 00:00:09] c\n";
        ed.open_remote("".into(), ("x".into(), "".into()), "/l".into(), "l".into(), text.as_bytes().to_vec(), None);
        let id = ed.docs[0].id;
        let at = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
        assert!(ed.goto_time(id, at("2026-12-17 00:00:04")));
        let b = text.find("[17/12/2026 00:00:05]").unwrap();
        assert_eq!(ed.docs[0].pending_sel, Some((b, b)));
        assert!(!ed.goto_time(id, at("2027-01-01 00:00:00")));
    }

    #[test]
    fn line_numbers_follow_the_window_through_the_file() {
        let mut ed = EditorState::default();
        let win = |n: usize| "line\n".repeat(n).into_bytes(); // 5 bytes per line
        ed.open_remote("s".into(), ("srv".into(), "u@h".into()), "/l".into(), "l".into(), win(100), None);
        let id = ed.docs[0].id;
        ed.mark_tail("s", "/l", 1_000_000, 0);
        assert_eq!((ed.docs[0].line_base, ed.docs[0].line_exact), (1, true));
        // Next window starts where this one ended: its first line is 101, exactly.
        ed.reload(id, win(100), None, Some(1_000_000), 500, false);
        assert_eq!((ed.docs[0].line_base, ed.docs[0].line_exact), (101, true));
        // And going back restores the original numbering.
        ed.reload(id, win(100), None, Some(1_000_000), 0, false);
        assert_eq!(ed.docs[0].line_base, 1);
        // A far jump is only estimated until the background count reports in.
        ed.reload(id, win(100), None, Some(1_000_000), 50_000, false);
        assert!(!ed.docs[0].line_exact && ed.docs[0].line_base > 1);
        ed.set_line_base(id, 50_000, 10_001);
        assert_eq!((ed.docs[0].line_base, ed.docs[0].line_exact), (10_001, true));
        // The count is remembered: coming back later needs no new reading.
        ed.reload(id, win(100), None, Some(1_000_000), 0, false);
        ed.reload(id, win(100), None, Some(1_000_000), 50_000, false);
        assert_eq!((ed.docs[0].line_base, ed.docs[0].line_exact), (10_001, true));
    }

    /// Dev benchmark: what one keystroke costs in a big window (highlight + layout).
    /// Run with `cargo test --release -p ams-app keystroke_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn keystroke_cost_in_a_big_window() {
        use std::time::Instant;
        let ctx = egui::Context::default();
        let theme = AppTheme::from_name(ams_core::ThemeName::default());
        let pal = Palette::from_theme(&theme);
        let line = "[17/12/2026 02:32:37][DEBUG][es.indra.mova.vfr.comm.bus.BusMQTTImpl] messageArrived (channel=io-00, topic=x/y/z) DATA - {id=IO-00_Relay1, intValue=0, floatValue=null, status=1}\n";
        let mut text = line.repeat(262_144 / line.len());
        let lang = syntax::detect("x.log", "auto", &text);
        let font = FontId::monospace(14.0);
        for (label, wrap_w) in [("wrap", 900.0f32), ("nowrap", f32::INFINITY)] {
            let mut cache = None;
            let mut run = |text: &str, label2: &str| {
                let t0 = Instant::now();
                let h = hash_str(text);
                let t_hash = t0.elapsed();
                let t1 = Instant::now();
                let job = syntax::highlight_doc(&mut cache, text, "x.log", lang, false, &pal, font.clone(), wrap_w);
                let t_hl = t1.elapsed();
                let t2 = Instant::now();
                let job2 = job.clone();
                let t_clone = t2.elapsed();
                let t3 = Instant::now();
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let g = ui.fonts_mut(|f| f.layout_job(job2.clone()));
                    std::hint::black_box((g.rows.len(), h));
                });
                let t_layout = t3.elapsed();
                out.textures_delta.clear();
                println!(
                    "{label} {label2:>8}: hash {:?}  highlight {:?}  job-clone {:?}  layout {:?}  (sections {})",
                    t_hash, t_hl, t_clone, t_layout, job.sections.len()
                );
            };
            // Reference points: one section for the whole text, and ~3 sections per line.
            for (name, plain) in [("plain", true), ("per-line", false)] {
                let mut job = if plain {
                    syntax::plain_job(&text, &pal, font.clone(), wrap_w)
                } else {
                    let mut j = egui::text::LayoutJob::default();
                    j.wrap.max_width = wrap_w;
                    for l in text.split_inclusive('\n') {
                        let (a, b) = l.split_at(l.len().min(30));
                        j.append(a, 0.0, egui::TextFormat::simple(font.clone(), pal.fg));
                        j.append(b, 0.0, egui::TextFormat::simple(font.clone(), pal.fg));
                    }
                    j
                };
                job.break_on_newline = true;
                for i in 0..3 {
                    let mut j = job.clone();
                    if i > 0 {
                        j.text.insert(j.text.len() / 2, 'q');
                        if let Some(sec) = j.sections.last_mut() { sec.byte_range.end += 1; }
                    }
                    let t = Instant::now();
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        let g = ui.fonts_mut(|f| f.layout_job(j.clone()));
                        std::hint::black_box(g.rows.len());
                    });
                    out.textures_delta.clear();
                    println!("{label} {name} layout #{i}: {:?} (sections {})", t.elapsed(), job.sections.len());
                }
            }
            run(&text, "first");
            text.insert(text.len() / 2, 'x');
            run(&text, "edit mid");
            text.insert(text.len() / 2, 'y');
            run(&text, "edit mid");
            text.insert(10, 'z');
            run(&text, "edit top");
        }
    }

    #[test]
    fn crlf_roundtrip_and_save_rules() {
        let mut ed = EditorState::default();
        ed.open_remote("s".into(), ("srv".into(), "u@h:22".into()), "/a.txt".into(), "a.txt".into(), b"a \r\nb\r\n".to_vec(), None);
        let d = &mut ed.docs[0];
        assert!(d.crlf);
        assert_eq!(d.content, "a \nb\n");
        let mut r = EditorRule::default();
        r.trim_trailing_ws = true;
        let (bytes, _) = prepare_save(d, &r).unwrap();
        assert_eq!(bytes, b"a\r\nb\r\n");
    }

    #[test]
    fn undo_and_redo_restore_content_dirty_and_content_key() {
        let mut ed = EditorState::default();
        ed.open_remote("s".into(), ("srv".into(), String::new()), "/u.txt".into(), "u.txt".into(), b"hello\nworld\n".to_vec(), None);
        let d = &mut ed.docs[0];
        let orig_key = d.content_key;
        assert!(!d.dirty);

        // Simulate a mutation via push_undo (e.g. replace_all / apply_op).
        d.push_undo(0);
        d.content = "HELLO\nworld\n".into();
        d.refresh_key();
        d.commit();
        d.dirty = d.content_key != d.saved_hash;
        assert!(d.dirty);
        assert_ne!(d.content_key, orig_key);

        // Second mutation (e.g. indent via apply_op).
        let before = d.content.clone();
        let rule = EditorRule::default();
        assert!(apply_op(&mut d.content, Op::Indent, (0, 5), &rule, None).is_some());
        d.undo.push((before, 0));
        d.redo.clear();
        d.refresh_key();
        d.commit();
        d.dirty = d.content_key != d.saved_hash;
        assert!(d.content.starts_with("    HELLO"));

        // Undo back to first mutation.
        assert!(d.undo(4));
        assert_eq!(d.content, "HELLO\nworld\n");
        assert!(d.dirty);

        // Undo back to original saved content clears dirty and restores content_key.
        assert!(d.undo(0));
        assert_eq!(d.content, "hello\nworld\n");
        assert!(!d.dirty);
        assert_eq!(d.content_key, orig_key);
        assert!(!d.undo(0));

        // Redo restores both mutations in order.
        assert!(d.redo(0));
        assert_eq!(d.content, "HELLO\nworld\n");
        assert!(d.dirty);
        assert!(d.redo(0));
        assert!(d.content.starts_with("    HELLO"));
        assert!(!d.redo(0));
    }

    #[test]
    fn case_insensitive_find_count_and_replace_match_without_copy() {
        let text = "Alpha beta ALPHA gamma aLpHa";
        assert_eq!(count_matches(text, "alpha", false), 3);
        assert_eq!(count_matches(text, "ALPHA", true), 1);
        assert_eq!(find_in_wrap(text, "alpha", 0, false, true, true), Some((0, 5)));
        assert_eq!(find_in_wrap(text, "alpha", 1, false, true, true), Some((11, 16)));
        assert_eq!(find_in_wrap(text, "alpha", 16, false, false, true), Some((11, 16)));
        assert_eq!(find_in_wrap(text, "alpha", 25, false, true, false), None);
        assert_eq!(find_in_wrap(text, "alpha", 25, false, true, true), Some((0, 5)));
        let (replaced, n) = replace_all(text, "alpha", "X", false);
        assert_eq!(n, 3);
        assert_eq!(replaced, "X beta X gamma X");
        // Trailing first-byte match shorter than needle must not panic out of bounds.
        assert_eq!(find_in_wrap("xyz a", "alpha", 0, false, true, true), None);
        assert_eq!(count_matches("xyz a", "alpha", false), 0);
    }

    #[test]
    fn parses_csv_and_tsv_with_quotes_and_escapes() {
        let csv = "name,role,note\r\n\"Doe, Jane\",admin,\"says \"\"hi\"\"\"\nBob,user,plain\n";
        let rows = parse_delimited_rows(csv, ',', 100);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], vec!["name", "role", "note"]);
        assert_eq!(rows[1], vec!["Doe, Jane", "admin", "says \"hi\""]);
        assert_eq!(rows[2], vec!["Bob", "user", "plain"]);

        let tsv = "a\tb\nc\td";
        assert_eq!(parse_delimited_rows(tsv, '\t', 10), vec![vec!["a", "b"], vec!["c", "d"]]);
    }

    #[test]
    fn detects_images_and_jumps_to_line() {
        assert!(is_image_filename("shot.PNG"));
        assert!(is_image_filename("photo.jpeg"));
        assert!(!is_image_filename("code.rs"));

        let mut ed = EditorState::default();
        ed.open_remote("s".into(), ("srv".into(), String::new()), "/f.txt".into(), "f.txt".into(), b"one\ntwo\nthree\n".to_vec(), None);
        let id = ed.docs[0].id;
        ed.goto_line(id, 3);
        assert_eq!(ed.docs[0].pending_sel, Some((8, 8)));
        assert!(ed.docs[0].scroll_to_sel);
    }

    #[test]
    fn chunk_cache_hits_evicts_lru_and_clears_on_save() {
        let mut ed = EditorState::default();
        ed.open_remote(
            "s".into(),
            ("srv".into(), String::new()),
            "/big.log".into(),
            "big.log".into(),
            b"tail\n".to_vec(),
            None,
        );
        let id = ed.docs[0].id;
        let total = 20_000_000u64;
        ed.mark_tail("s", "/big.log", total, 19_000_000);
        assert_eq!(ed.docs[0].chunk_cache.len(), 1);

        ed.reload(id, b"chunk-0\n".to_vec(), None, Some(total), 0, false);
        ed.reload(id, b"chunk-1\n".to_vec(), None, Some(total), 1000, false);
        ed.reload(id, b"chunk-2\n".to_vec(), None, Some(total), 2000, false);

        let hit_start = ed.docs[0].find_cached_chunk(WindowMove::Start, 1000).unwrap();
        assert_eq!(hit_start.win_start, 0);
        assert_eq!(hit_start.bytes, b"chunk-0\n");

        ed.reload(id, vec![b'a'; 100], None, Some(total), 5000, false);
        ed.reload(id, vec![b'b'; 100], None, Some(total), 5100, false);
        let earlier = ed.docs[0].find_cached_chunk(WindowMove::Earlier, 100).unwrap();
        assert_eq!(earlier.win_start, 5000);
        ed.docs[0].win_start = 5000;
        ed.docs[0].size_bytes = 100;
        let later = ed.docs[0].find_cached_chunk(WindowMove::Later, 100).unwrap();
        assert_eq!(later.win_start, 5100);
        let seek = ed.docs[0].find_cached_chunk(WindowMove::Seek(5150), 100).unwrap();
        assert_eq!(seek.win_start, 5100);
        assert!(ed.docs[0].find_cached_chunk(WindowMove::End, 100).is_none());

        for i in 0..(MAX_CACHED_CHUNKS as u64 + 10) {
            let off = 100_000 + i * 1000;
            ed.docs[0].cache_window(off, vec![b'x'; 500], None, total);
        }
        assert_eq!(ed.docs[0].chunk_cache.len(), MAX_CACHED_CHUNKS);
        assert!(ed.docs[0].chunk_cache.iter().all(|c| c.win_start != 0));

        ed.mark_saved(id, 0, None, None);
        assert!(ed.docs[0].chunk_cache.is_empty());
    }

    #[test]
    fn compact_header_renders_cleanly_with_many_tabs_and_scrollbar() {
        let mut ed = EditorState::default();
        for i in 0..8 {
            ed.open_remote(
                "s".into(),
                ("srv".into(), String::new()),
                format!("/var/log/service-file-{i}.log"),
                format!("service-file-{i}.log"),
                b"line\n".to_vec(),
                None,
            );
        }
        ed.active = 7;
        frame_with(&mut ed, 720.0, None);
        assert!(ed.tab_scroll_max > 0.0, "many tabs must overflow and enable horizontal scrollbar");
    }
}

/// The open-files list behind the `n ⌄` button: two lines per file (name, then
/// where it lives), the current one marked, and a close button on every row.
/// Returns a file to close: (doc id, has unsaved changes).
fn open_files_list(
    ui: &mut Ui,
    ed: &EditorState,
    atlas: &PixelIconAtlas,
    theme: &AppTheme,
    switch_to: &mut Option<usize>,
) -> Option<(u64, bool)> {
    let mut close = None;
    let width = ed
        .docs
        .iter()
        .map(|d| {
            let a = ui.painter().layout_no_wrap(d.name.clone(), FontId::proportional(12.5), theme.fg_primary).size().x;
            let b = ui.painter().layout_no_wrap(d.place(), FontId::proportional(11.0), theme.fg_muted).size().x;
            a.max(b)
        })
        .fold(0.0f32, f32::max)
        .clamp(240.0, 460.0)
        + 80.0;
    ui.spacing_mut().item_spacing.y = 2.0;
    crate::menu::section(ui, &format!("{} open files", ed.docs.len()), theme);
    egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
        for (idx, doc) in ed.docs.iter().enumerate() {
            let is_cur = idx == ed.active;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 42.0), Sense::click());
            let close_rect = Rect::from_center_size(Pos2::new(rect.right() - 16.0, rect.center().y), Vec2::splat(20.0));
            let over_close = ui.rect_contains_pointer(close_rect);
            let p = ui.painter();
            if is_cur || resp.hovered() {
                p.rect_filled(
                    rect,
                    CornerRadius::same(7),
                    alpha(theme.fg_primary, if resp.hovered() { 0.08 } else { 0.05 }),
                );
            }
            if is_cur {
                p.rect_filled(
                    Rect::from_min_size(Pos2::new(rect.left() + 2.0, rect.top() + 12.0), Vec2::new(3.0, 18.0)),
                    CornerRadius::same(2),
                    theme.accent,
                );
            }
            let icon = PixelIconAtlas::file_icon_for_name(&doc.name, false);
            atlas.paint_file(p, icon, &doc.name, Rect::from_min_size(Pos2::new(rect.left() + 14.0, rect.center().y - 7.0), Vec2::splat(14.0)), Color32::WHITE);
            let text_x = rect.left() + 38.0;
            let text_w = (close_rect.left() - 8.0 - text_x).max(20.0);
            let name_col = if is_cur { theme.fg_primary } else { alpha(theme.fg_primary, 0.86) };
            let name = elide_end(ui, &doc.name, FontId::proportional(12.5), text_w);
            p.text(Pos2::new(text_x, rect.top() + 13.5), egui::Align2::LEFT_CENTER, name, FontId::proportional(12.5), name_col);
            let place = elide_start(ui, &doc.place(), FontId::proportional(11.0), text_w);
            p.text(
                Pos2::new(text_x, rect.top() + 29.0),
                egui::Align2::LEFT_CENTER,
                place,
                FontId::proportional(11.0),
                if doc.on_this_pc() { theme.fg_muted } else { alpha(origin_color(theme, doc), 0.85) },
            );
            // Unsaved: a dot that turns into the close button on hover.
            if doc.dirty && !over_close {
                p.circle_filled(close_rect.center(), 4.0, theme.status_warn);
            } else {
                if over_close {
                    p.rect_filled(close_rect, CornerRadius::same(6), alpha(theme.fg_primary, 0.12));
                }
                atlas.paint_colored(
                    p,
                    PixelIcon::Close,
                    close_rect.shrink(5.0),
                    if over_close { theme.fg_primary } else { alpha(theme.fg_muted, 0.8) },
                );
            }
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            if resp.clicked() {
                if over_close {
                    close = Some((doc.id, doc.dirty));
                } else {
                    *switch_to = Some(idx);
                    ui.close();
                }
            } else if resp.middle_clicked() {
                close = Some((doc.id, doc.dirty));
            }
            if over_close {
                resp.on_hover_text(if doc.dirty { "Close (asks to save first)" } else { "Close" });
            } else if !doc.path.starts_with("filter://") {
                resp.on_hover_text(&doc.path);
            }
        }
    });
    close
}

/// Cuts `text` with an ellipsis so it fits `max_w`.
/// Bookmark colour: the theme accent, unless it is too grey to stand out (monochrome
/// themes), then the warning amber.
fn bookmark_color(theme: &AppTheme) -> Color32 {
    let a = theme.accent;
    let (hi, lo) = (a.r().max(a.g()).max(a.b()), a.r().min(a.g()).min(a.b()));
    if hi.saturating_sub(lo) < 48 { theme.status_warn } else { a }
}

/// The indentation menu of the status bar (also offered inside the language menu when the
/// editor is too narrow for its own chip).
fn indent_menu(ui: &mut Ui, rule: &EditorRule, base: &EditorRule, key: &str, theme: &AppTheme) -> Option<EditorRule> {
    let mut out = None;
    crate::menu::section(ui, &format!("Indentation for .{key} files"), theme);
    for (spaces, w) in [(true, 2u8), (true, 4), (true, 8), (false, 4), (false, 8)] {
        let label = if spaces { format!("Spaces: {w}") } else { format!("Tabs (width {w})") };
        if crate::menu::check(ui, &label, rule.use_spaces == spaces && rule.tab_width == w, theme) {
            let mut r = base.clone();
            r.use_spaces = spaces;
            r.tab_width = w;
            out = Some(r);
            ui.close();
        }
    }
    crate::menu::divider(ui, theme);
    if crate::menu::check(ui, "Trim trailing whitespace on save", rule.trim_trailing_ws, theme) {
        let mut r = base.clone();
        r.trim_trailing_ws = !rule.trim_trailing_ws;
        out = Some(r);
    }
    if crate::menu::check(ui, "Ensure final newline on save", rule.final_newline, theme) {
        let mut r = base.clone();
        r.final_newline = !rule.final_newline;
        out = Some(r);
    }
    if crate::menu::check(ui, "Auto-indent", rule.auto_indent, theme) {
        let mut r = base.clone();
        r.auto_indent = !rule.auto_indent;
        out = Some(r);
    }
    out
}

fn elide_end(ui: &Ui, text: &str, font: FontId, max_w: f32) -> String {
    let fits = |t: &str| ui.painter().layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x <= max_w;
    if fits(text) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let t: String = chars[..mid].iter().collect::<String>() + "…";
        if fits(&t) { lo = mid } else { hi = mid - 1 }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

/// The same for a place: the end of the path tells more than its start, and the server before
/// it stays.
fn elide_start(ui: &Ui, text: &str, font: FontId, max_w: f32) -> String {
    let width = |t: &str| ui.painter().layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x;
    if width(text) <= max_w {
        return text.to_string();
    }
    let (server, path) = text.rsplit_once("\u{b7}  ").map_or((String::new(), text), |(s, p)| (format!("{s}\u{b7}  "), p));
    let room = (max_w - width(&server)).max(20.0);
    let back: String = path.chars().rev().collect();
    server + &elide_end(ui, &back, font.clone(), room).chars().rev().collect::<String>()
}
