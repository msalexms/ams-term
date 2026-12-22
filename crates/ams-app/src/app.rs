use std::collections::{HashMap, HashSet, VecDeque};
mod sftp_ops;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ams_core::{
    AgentPermissionMode, CredentialVault, DetectedShell, IconPack, OpenLocalRequest,
    OpenSshRequest, SavedProtocol, SavedSession, SavedSnippet, SessionHandle, SessionId,
    SessionManager, SftpEntry, ShellType, ThemeName, TunnelInfo,
};
use egui::{Color32, CornerRadius, FontId, Pos2, Rect, RichText, Stroke, Vec2};
use tokio::sync::mpsc;

use crate::actions::{
    AppAction, PendingHostKey, RemoteSearchHit, RemoteSearchMode, SessionEditorState, SidebarTab,
    SnippetEditorState, SnippetPromptState, WindowMove, WizardProtocol,
};
use crate::editor::{
    EditorState, MAX_EDIT_BYTES, MAX_IMAGE_BYTES, THIS_PC, is_image_filename, paint_right_edge_fade,
    prepare_save, render_editor_group,
};
use crate::fonts::install_fonts;
use crate::home::{icon_for_shell_type, render_home_dashboard};
use crate::modals::{
    CommandPaletteState, SearchOverlayState, SettingsModalState, render_command_palette,
    render_host_key_modal, render_search_overlay, render_settings_modal,
    render_snippet_editor_modal, render_snippet_prompt_modal,
};
use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::session_editor::{SessionEditorLists, render_session_editor_modal};
use crate::sidebar::{SidebarState, render_sftp_island, render_sidebar_drawer};
use crate::split_pane::{LayoutPreset, PaneId, SplitDir};
use crate::terminal_widget::{TerminalPaneOpts, TerminalViewState, render_terminal_pane};
use crate::theme::AppTheme;
use crate::tiling::{DropTarget, TileKind, TileNode, TileSlot, resolve_drop_target, spatial_neighbor};

/// What a viewer tab is built from, read off the UI thread.
pub enum ViewerPayload {
    Hex(Vec<u8>),
    Pdf(Vec<u8>),
    /// A local file to play; `true` when it is a downloaded copy to delete on close.
    Media(std::path::PathBuf, bool),
}

/// Biggest PDF read into memory to show.
const MAX_PDF_BYTES: u64 = 256 * 1024 * 1024;

/// The first `max` bytes of a file, and its size.
async fn read_head(sftp: Option<&Arc<dyn ams_core::SftpClient>>, path: &str, max: usize, done: Option<ams_core::Progress>) -> Result<(Vec<u8>, u64), String> {
    use tokio::io::AsyncReadExt;
    match sftp {
        Some(f) => {
            let size = f.stat(path).await.map_err(|e| e.to_string())?.size;
            let bytes = f.read_range(path, 0, (size as usize).min(max), done).await.map_err(|e| e.to_string())?;
            Ok((bytes, size))
        }
        None => {
            let file = tokio::fs::File::open(path).await.map_err(|e| e.to_string())?;
            let size = file.metadata().await.map_err(|e| e.to_string())?.len();
            let mut buf = Vec::new();
            file.take(max as u64).read_to_end(&mut buf).await.map_err(|e| e.to_string())?;
            Ok((buf, size))
        }
    }
}

pub enum BgMessage {
    ShellsDetected(Vec<ams_core::DetectedShell>),
    UpdateChecked {
        manual: bool,
        result: Result<ams_core::update::Release, String>,
    },
    SessionOpened {
        session: Arc<SessionHandle>,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
    },
    ErrorToast(String),
    InfoToast(String),
    RecordingFailed(SessionId, String),
    SftpListed {
        session_id: SessionId,
        path: String,
        entries: Vec<SftpEntry>,
        resolved_home: Option<String>,
    },
    SftpError {
        session_id: SessionId,
        error: String,
        from_follow: bool,
    },
    SessionTested {
        ok: bool,
        message: String,
    },
    EditorLoaded {
        session_id: SessionId,
        remote_path: String,
        file_name: String,
        bytes: Vec<u8>,
        stamp: Option<(u64, u64)>,
        tail_of: Option<u64>,
        win_start: u64,
        goto_line: Option<usize>,
    },
    /// A local file was read off-thread and is ready to open in the editor.
    EditorLocalLoaded {
        path: String,
        file_name: String,
        bytes: Vec<u8>,
        stamp: Option<(u64, u64)>,
        goto_line: Option<usize>,
    },
    /// A local or remote image was decoded off-thread and is ready for Quick Look.
    EditorImageLoaded {
        session_id: SessionId,
        path: String,
        file_name: String,
        size_bytes: usize,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    /// A file to show in a viewer tab (PDF, audio/video, bytes). `replace`: in place of its text tab.
    MarkdownImage {
        doc_id: u64,
        src: String,
        result: Result<egui::ColorImage, String>,
    },
    EditorViewerLoaded {
        session_id: SessionId,
        path: String,
        file_name: String,
        total: u64,
        payload: ViewerPayload,
        replace: bool,
    },
    TransferFinished(u64),
    EditorSaved {
        doc_id: u64,
        hash: u64,
        path: String,
        stamp: Option<(u64, u64)>,
        /// For a windowed file: `(bytes written for the window, new file size)`.
        window: Option<(u64, u64)>,
    },
    EditorConflict {
        doc_id: u64,
        message: String,
    },
    /// A whole-file search found `sel` (byte range inside `bytes`, the window around it).
    /// Exact first-line number of the window starting at byte `at`.
    EditorLineBase {
        doc_id: u64,
        at: u64,
        base: u64,
    },
    /// A time search found where to open the window.
    EditorSeek {
        doc_id: u64,
        at: u64,
    },
    /// Whole-file line filter finished: open it as a read-only tab.
    EditorFiltered {
        name: String,
        text: String,
        capped: bool,
    },
    EditorFound {
        doc_id: u64,
        bytes: Vec<u8>,
        stamp: Option<(u64, u64)>,
        tail_of: Option<u64>,
        win_start: u64,
        sel: (usize, usize),
    },
    EditorReloaded {
        doc_id: u64,
        bytes: Vec<u8>,
        stamp: Option<(u64, u64)>,
        tail_of: Option<u64>,
        win_start: u64,
        /// Park the view at the end of the new text (follow, or moving to an earlier window).
        to_end: bool,
        /// `true` when the user asked for it (discards edits); `false` for follow polling.
        user: bool,
    },
    EditorPolled {
        doc_id: u64,
    },
    EditorSaveFailed {
        doc_id: u64,
        error: String,
    },
    TunnelStarted(TunnelInfo),
    HostKeyPrompt(PendingHostKey),
    RemoteSearchFinished {
        session_id: SessionId,
        request_id: u64,
        query: String,
        results: Result<Vec<RemoteSearchHit>, String>,
    },
    TelemetrySample {
        session_id: SessionId,
        sample: Result<Option<ServerTelemetry>, String>,
    },
    ReconnectFailed {
        old_session_id: SessionId,
        error: String,
    },
}

#[derive(Clone, Debug)]
pub struct ServerTelemetry {
    pub load_1m: f32,
    pub mem_pct: u8,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub disk_pct: u8,
    pub uptime_secs: u64,
    pub updated: Instant,
}

#[derive(Default)]
struct TelemetryState {
    samples: HashMap<SessionId, ServerTelemetry>,
    in_flight: HashSet<SessionId>,
    last_poll: HashMap<SessionId, Instant>,
    unsupported: HashSet<SessionId>,
}

/// Progress of one background file operation; the worker updates the atomics.
struct Transfer {
    id: u64,
    label: String,
    done: ams_core::Progress,
    total: ams_core::Progress,
    cancel: ams_core::CancelFlag,
    started: Instant,
}

/// Size of the visible window of a huge file. Under the editor's highlight limit, so it stays coloured.
const WINDOW_BYTES: usize = 256 * 1024;

struct Fetched {
    bytes: Vec<u8>,
    stamp: Option<(u64, u64)>,
    /// `Some(total size)` when only a window of a huge file was read.
    tail_of: Option<u64>,
    /// Byte offset where that window starts.
    win_start: u64,
}

/// Local counterpart of `SftpClient::splice_range`.
async fn splice_local(path: &str, start: u64, old_len: u64, data: &[u8]) -> std::io::Result<u64> {
    let mut file = tokio::fs::OpenOptions::new().read(true).write(true).open(path).await?;
    let total = file.metadata().await?.len();
    let new_total = ams_core::splice_in_place(&mut file, total, start, old_len, data).await?;
    if new_total < total {
        file.set_len(new_total).await?;
    }
    Ok(new_total)
}

/// Reads a file for the editor. Files over the edit limit yield a 1 MB window (`start` = its
/// offset, `None` = the end of the file).
async fn fetch_for_editor(
    sftp: Option<&Arc<dyn ams_core::SftpClient>>,
    path: &str,
    done: Option<ams_core::Progress>,
    total: Option<ams_core::Progress>,
    start: Option<u64>,
) -> Result<Fetched, String> {
    use std::sync::atomic::Ordering;
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let (size, stamp) = match sftp {
        Some(f) => {
            let st = f.stat(path).await.map_err(|e| e.to_string())?;
            (st.size, entry_stamp(&st))
        }
        None => {
            let m = tokio::fs::metadata(path).await.map_err(|e| e.to_string())?;
            (m.len(), meta_stamp(&m))
        }
    };
    let tail = size as usize > MAX_EDIT_BYTES;
    let (offset, len) = if tail {
        let last = size - WINDOW_BYTES as u64;
        (start.map_or(last, |s| s.min(last)), WINDOW_BYTES)
    } else {
        (0, MAX_EDIT_BYTES + 1)
    };
    if let Some(t) = &total {
        t.store((len as u64).min(size), Ordering::Relaxed);
    }
    // A window starts one byte early so we can tell whether it begins on a line boundary.
    let read_from = offset.saturating_sub(tail as u64);
    let read_len = len + (offset - read_from) as usize;
    let mut bytes = match sftp {
        Some(f) => f
            .read_range(path, read_from, read_len, done)
            .await
            .map_err(|e| e.to_string())?,
        None => {
            let mut file = tokio::fs::File::open(path).await.map_err(|e| e.to_string())?;
            if read_from > 0 {
                file.seek(std::io::SeekFrom::Start(read_from)).await.map_err(|e| e.to_string())?;
            }
            let mut buf = Vec::new();
            file.take(read_len as u64).read_to_end(&mut buf).await.map_err(|e| e.to_string())?;
            buf
        }
    };
    let mut win_start = read_from;
    if tail {
        // Cut on whole lines (and so whole UTF-8 characters) at both ends of the window.
        if offset > 0 {
            let cut = bytes.iter().position(|b| *b == b'\n').map_or(bytes.len(), |nl| nl + 1);
            bytes.drain(..cut);
            win_start += cut as u64;
        }
        if read_from + (read_len as u64) < size
            && let Some(nl) = bytes.iter().rposition(|b| *b == b'\n')
        {
            bytes.truncate(nl + 1);
        }
    } else if bytes.len() > MAX_EDIT_BYTES {
        return Err("File is too large to edit".to_string());
    }
    Ok(Fetched { bytes, stamp, tail_of: tail.then_some(size), win_start })
}

#[derive(Clone, Copy, PartialEq)]
enum IslandKind {
    Sidebar,
    Files,
    Editor,
}

impl IslandKind {
    fn idx(self) -> usize {
        match self {
            IslandKind::Sidebar => 0,
            IslandKind::Files => 1,
            IslandKind::Editor => 2,
        }
    }
    fn title(self) -> &'static str {
        match self {
            IslandKind::Sidebar => "Sessions",
            IslandKind::Files => "Files",
            IslandKind::Editor => "Editor",
        }
    }
    fn pane(self) -> ams_core::LayoutPane {
        match self {
            IslandKind::Sidebar => ams_core::LayoutPane::Sessions,
            IslandKind::Files => ams_core::LayoutPane::Files,
            IslandKind::Editor => ams_core::LayoutPane::Editor,
        }
    }
    fn of_pane(p: ams_core::LayoutPane) -> Option<Self> {
        match p {
            ams_core::LayoutPane::Sessions => Some(IslandKind::Sidebar),
            ams_core::LayoutPane::Files => Some(IslandKind::Files),
            ams_core::LayoutPane::Editor => Some(IslandKind::Editor),
            ams_core::LayoutPane::Terminal => None,
        }
    }
}

struct IslandDrag {
    kind: IslandKind,
    /// Width the island had when it was picked up; the drop slot opens to this size.
    width: f32,
}

/// Height of the title row (icon, title, subtitle) that doubles as a drag handle. Everything
/// below it — path bars, filters, lists — must never start a drag.
const ISLAND_HEADER_H: f32 = 26.0;
/// Width reserved on the right side of an island's title row for its collapse/close button,
/// kept completely outside the drag handle so clicking it never starts a panel drag.
const ISLAND_HEADER_ACTION_W: f32 = 44.0;

/// `(header, top strip)` grab rectangles for an island whose outer rect is `outer` and whose
/// padded content starts at `inner`.
fn island_grab_zones(outer: Rect, inner: Rect) -> (Rect, Rect) {
    let grab_right = (inner.right() - ISLAND_HEADER_ACTION_W).max(inner.left());
    (
        Rect::from_min_max(inner.min, Pos2::new(grab_right, inner.top() + ISLAND_HEADER_H)),
        Rect::from_min_max(outer.min, Pos2::new(grab_right.max(outer.left()), outer.top() + 16.0)),
    )
}

/// Invisible grab areas on an island: the strip along its top edge (always free of widgets) and
/// the header (excluding the top-right collapse/close button). Returns true once the pointer
/// has actually moved past the drag threshold so a plain click never picks up the island.
fn island_grab(ui: &mut egui::Ui, outer: Rect, id: &str, theme: &AppTheme) -> bool {
    let r = ui.available_rect_before_wrap();
    let (header, strip) = island_grab_zones(outer, r);
    let resp = ui.interact(header, egui::Id::NULL.with(id), egui::Sense::drag());
    let strip_resp = ui.interact(strip, egui::Id::NULL.with((id, "strip")), egui::Sense::drag());
    // A small grip so it's obvious the island can be picked up.
    let grip = Rect::from_center_size(
        Pos2::new(r.center().x, r.top() + 5.0),
        Vec2::new(30.0, 4.0),
    );
    let hot = resp.hovered() || resp.dragged() || strip_resp.hovered() || strip_resp.dragged();
    let a = if hot { 0.55 } else { 0.22 };
    ui.painter().rect_filled(grip, CornerRadius::same(2), with_alpha(theme.fg_muted, a));
    if strip_resp.hovered() || resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    (resp.dragged() || strip_resp.dragged()) && ui.input(|i| i.pointer.is_decidedly_dragging())
}

thread_local! {
    /// CPU time of each `ui()` call, only read by the `AMS_BENCH` dev aid.
    static CPU_MS: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct CpuTimer(Instant);

impl Drop for CpuTimer {
    fn drop(&mut self) {
        let ms = self.0.elapsed().as_secs_f32() * 1000.0;
        CPU_MS.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() < 100_000 {
                c.push(ms);
            }
        });
    }
}

struct PendingDrop {
    session_id: SessionId,
    host: String,
    remote_dir: String,
    files: Vec<String>,
}

/// Layout transition state: what was on screen, and since when it is moving.
#[derive(Default)]
struct TileAnim {
    tab: u64,
    key: u64,
    shown: Vec<(TileKind, Rect)>,
    from: Vec<(TileKind, Rect)>,
    start: Option<f64>,
}

/// Hash of the tile tree's shape (which tile sits where), ignoring split ratios,
/// so dragging a divider or resizing the window doesn't start an animation.
fn tile_shape_hash(node: &TileNode, zoomed: Option<TileKind>) -> u64 {
    use std::hash::{Hash, Hasher};
    fn walk(n: &TileNode, h: &mut std::collections::hash_map::DefaultHasher) {
        match n {
            TileNode::Leaf(k) => {
                0u8.hash(h);
                k.hash(h);
            }
            TileNode::Split { dir, first, second, .. } => {
                (1u8, *dir == SplitDir::Vertical).hash(h);
                walk(first, h);
                walk(second, h);
            }
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    walk(node, &mut h);
    zoomed.hash(&mut h);
    h.finish()
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min + (b.min - a.min) * t, a.max + (b.max - a.max) * t)
}

struct TabWorkspace {
    id: u64,
    tiles: TileNode,
    pane_sessions: HashMap<PaneId, Option<SessionId>>,
    active_pane: PaneId,
    focused_tile: TileKind,
    /// Workspace rect of the last layout, to keep list tiles' pixel size on resize.
    tiles_rect: Option<Rect>,
    /// Which panels (Sessions, Files, editor) this tab had open, restored when
    /// switching back to it so closing one in another tab doesn't affect this one.
    panels: Option<TabPanels>,
    /// A tile shown alone over the whole workspace (Ctrl+Shift+M); the layout is kept.
    zoomed: Option<TileKind>,
    /// Where each hidden panel sat (Sessions, Files, the editors), so showing it again puts
    /// it back beside the same tiles, with its size, instead of docking it at the edge.
    /// In the order they were hidden: putting them back last-first rebuilds the full layout.
    hidden: Vec<(TileKind, TileSlot)>,
    /// The whole layout, hidden panels included, taken when a panel is hidden. While the tiles
    /// on screen keep its shape, showing a panel is only taking less of it away, so panels that
    /// were neighbours come back together in any order. A rearrangement falls back to `hidden`.
    layout_memory: Option<TileNode>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TabPanels {
    sessions: bool,
    files: bool,
    editor: bool,
}

/// What a restored SSH terminal does once connected: go back to its folder, reopen its files.
struct SshRestore {
    saved_id: String,
    cwd: Option<String>,
    files: Vec<String>,
    started: Instant,
    connected_at: Option<Instant>,
}

impl TabWorkspace {
    fn new(id: u64, pane_id: PaneId, session_id: Option<SessionId>) -> Self {
        let mut pane_sessions = HashMap::new();
        pane_sessions.insert(pane_id, session_id);
        Self {
            id,
            tiles: TileNode::Leaf(TileKind::Terminal(pane_id)),
            pane_sessions,
            active_pane: pane_id,
            focused_tile: TileKind::Terminal(pane_id),
            tiles_rect: None,
            panels: None,
            zoomed: None,
            hidden: Vec::new(),
            layout_memory: None,
        }
    }

    fn active_session_id(&self) -> Option<SessionId> {
        self.find_session(self.active_pane)
    }

    fn find_session(&self, pid: PaneId) -> Option<SessionId> {
        self.pane_sessions.get(&pid).and_then(|s| s.clone())
    }

    fn set_pane_session(&mut self, pid: PaneId, sid: SessionId) -> bool {
        if let std::collections::hash_map::Entry::Occupied(mut e) = self.pane_sessions.entry(pid)
        {
            e.insert(Some(sid));
            true
        } else {
            false
        }
    }

    fn collect_session_ids(&self, out: &mut Vec<SessionId>) {
        for pid in self.tiles.terminal_pane_ids() {
            if let Some(Some(sid)) = self.pane_sessions.get(&pid) {
                out.push(sid.clone());
            }
        }
    }

    fn collect_leaves(&self, out: &mut Vec<(PaneId, Option<SessionId>)>) {
        for pid in self.tiles.terminal_pane_ids() {
            out.push((pid, self.find_session(pid)));
        }
    }

    fn pane_of_session(&self, sid: &str) -> Option<PaneId> {
        self.tiles.terminal_pane_ids().into_iter().find(|pid| {
            self.pane_sessions
                .get(pid)
                .and_then(|s| s.as_deref())
                == Some(sid)
        })
    }

    fn leaf_count(&self) -> usize {
        self.tiles.terminal_count()
    }

    fn first_pane_id(&self) -> PaneId {
        self.tiles.first_terminal().unwrap_or(self.active_pane)
    }

    fn current_preset(&self) -> LayoutPreset {
        self.tiles.current_terminal_preset()
    }

    fn split_pane(
        &mut self,
        target: PaneId,
        dir: SplitDir,
        new_pane: PaneId,
        sid: Option<SessionId>,
    ) -> bool {
        if self.tiles.split_tile(
            &TileKind::Terminal(target),
            dir,
            TileKind::Terminal(new_pane),
            false,
            0.5,
        ) {
            self.pane_sessions.insert(new_pane, sid);
            true
        } else {
            false
        }
    }

    fn close_pane(&mut self, pid: PaneId) -> bool {
        if self.tiles.terminal_count() <= 1 || !self.tiles.contains(&TileKind::Terminal(pid)) {
            return false;
        }
        let _ = self.tiles.remove_tile(&TileKind::Terminal(pid));
        self.pane_sessions.remove(&pid);
        if self.active_pane == pid {
            self.active_pane = self.first_pane_id();
        }
        if self.focused_tile == TileKind::Terminal(pid) {
            self.focused_tile = TileKind::Terminal(self.active_pane);
        }
        true
    }

    fn replace_terminal_subtree(node: &mut TileNode, anchor: PaneId, replacement: TileNode) -> bool {
        match node {
            TileNode::Leaf(TileKind::Terminal(pid)) if *pid == anchor => {
                *node = replacement;
                true
            }
            TileNode::Leaf(_) => false,
            TileNode::Split { first, second, .. } => {
                Self::replace_terminal_subtree(first, anchor, replacement.clone())
                    || Self::replace_terminal_subtree(second, anchor, replacement)
            }
        }
    }

    fn apply_preset(
        &mut self,
        preset: LayoutPreset,
        alloc_id: &mut impl FnMut() -> PaneId,
    ) -> (Vec<PaneId>, Vec<SessionId>, PaneId) {
        let mut leaves = Vec::new();
        self.collect_leaves(&mut leaves);
        if let Some(pos) = leaves.iter().position(|(id, _)| *id == self.active_pane) {
            let active = leaves.remove(pos);
            leaves.insert(0, active);
        }

        let want = match preset {
            LayoutPreset::Single => 1,
            LayoutPreset::TwoCols | LayoutPreset::TwoRows => 2,
            LayoutPreset::FourGrid => 4,
        };

        let mut removed_sessions = Vec::new();
        while leaves.len() > want {
            if let Some((pid, sid)) = leaves.pop() {
                let _ = self.tiles.remove_tile(&TileKind::Terminal(pid));
                self.pane_sessions.remove(&pid);
                if let Some(s) = sid {
                    removed_sessions.push(s);
                }
            }
        }

        let mut need_spawn = Vec::new();
        while leaves.len() < want {
            let nid = alloc_id();
            need_spawn.push(nid);
            self.pane_sessions.insert(nid, None);
            leaves.push((nid, None));
        }

        let focus_pane = leaves.first().map(|(id, _)| *id).unwrap_or(self.active_pane);
        let term_root = match preset {
            LayoutPreset::Single => TileNode::Leaf(TileKind::Terminal(leaves[0].0)),
            LayoutPreset::TwoCols => TileNode::Split {
                dir: SplitDir::Horizontal,
                ratio: 0.5,
                first: Box::new(TileNode::Leaf(TileKind::Terminal(leaves[0].0))),
                second: Box::new(TileNode::Leaf(TileKind::Terminal(leaves[1].0))),
            },
            LayoutPreset::TwoRows => TileNode::Split {
                dir: SplitDir::Vertical,
                ratio: 0.5,
                first: Box::new(TileNode::Leaf(TileKind::Terminal(leaves[0].0))),
                second: Box::new(TileNode::Leaf(TileKind::Terminal(leaves[1].0))),
            },
            LayoutPreset::FourGrid => {
                let top = TileNode::Split {
                    dir: SplitDir::Horizontal,
                    ratio: 0.5,
                    first: Box::new(TileNode::Leaf(TileKind::Terminal(leaves[0].0))),
                    second: Box::new(TileNode::Leaf(TileKind::Terminal(leaves[1].0))),
                };
                let bottom = TileNode::Split {
                    dir: SplitDir::Horizontal,
                    ratio: 0.5,
                    first: Box::new(TileNode::Leaf(TileKind::Terminal(leaves[2].0))),
                    second: Box::new(TileNode::Leaf(TileKind::Terminal(leaves[3].0))),
                };
                TileNode::Split {
                    dir: SplitDir::Vertical,
                    ratio: 0.5,
                    first: Box::new(top),
                    second: Box::new(bottom),
                }
            }
        };

        let surviving = self.tiles.terminal_pane_ids();
        let anchor = surviving
            .iter()
            .copied()
            .find(|pid| *pid == focus_pane)
            .or_else(|| surviving.first().copied())
            .unwrap_or(focus_pane);

        for pid in surviving {
            if pid != anchor {
                let _ = self.tiles.remove_tile(&TileKind::Terminal(pid));
            }
        }
        if !Self::replace_terminal_subtree(&mut self.tiles, anchor, term_root.clone()) {
            self.tiles = term_root;
        }
        self.active_pane = focus_pane;
        self.focused_tile = TileKind::Terminal(focus_pane);
        (need_spawn, removed_sessions, focus_pane)
    }

    fn sync_panels(
        &mut self,
        show_sessions: bool,
        show_files: bool,
        show_editor: bool,
        body_w: f32,
        island_w: &[f32; 3],
        default_split_ratio: f32,
    ) {
        let bw = body_w.max(600.0);
        if show_sessions && !self.tiles.contains(&TileKind::Sessions) {
            if !self.show_tile(TileKind::Sessions) {
                // Narrow windows: the session list yields space to the terminals.
                let r = (island_w[0] / bw).clamp(0.16, 0.22);
                self.tiles
                    .dock_at_root(SplitDir::Horizontal, TileKind::Sessions, true, r);
            }
        } else if !show_sessions && self.tiles.contains(&TileKind::Sessions) {
            self.hide_tile(TileKind::Sessions);
        }

        if show_files && !self.tiles.contains(&TileKind::Files) {
            if !self.show_tile(TileKind::Files) {
                let r = (island_w[1] / bw).clamp(0.01, 0.38);
                self.tiles
                    .dock_at_root(SplitDir::Horizontal, TileKind::Files, false, 1.0 - r);
            }
        } else if !show_files && self.tiles.contains(&TileKind::Files) {
            self.hide_tile(TileKind::Files);
        }

        if show_editor && !self.tiles.contains(&TileKind::Editor) {
            if !self.show_tile(TileKind::Editor) {
                let r = default_split_ratio.clamp(0.25, 0.75);
                if !self.tiles.split_terminal_group(SplitDir::Horizontal, TileKind::Editor, false, r) {
                    self.tiles
                        .dock_at_root(SplitDir::Horizontal, TileKind::Editor, false, r);
                }
            }
        } else if !show_editor && self.tiles.contains(&TileKind::Editor) {
            self.hide_tile(TileKind::Editor);
        }

        if !self.tiles.contains(&self.focused_tile) {
            self.focused_tile = TileKind::Terminal(self.active_pane);
        }
    }

    /// Takes a panel out of the layout and remembers its place. The editor takes the side
    /// editor with it when they share a corner, so both come back stacked or side by side.
    fn hide_tile(&mut self, kind: TileKind) {
        if !self.tiles.contains(&kind) {
            return;
        }
        // The memory still matches the screen, so it already holds this panel in its place.
        self.layout_memory = Some(self.memory().unwrap_or_else(|| self.tiles.clone()));
        let editors = [TileKind::Editor, TileKind::EditorSide];
        let members = if kind == TileKind::Editor { &editors[..] } else { std::slice::from_ref(&kind) };
        // A panel shown again some other way (a drag) is no longer hidden.
        self.hidden.retain(|(k, _)| !self.tiles.contains(k) && *k != kind);
        let absent: Vec<TileKind> = self.hidden.iter().map(|(k, _)| *k).collect();
        match self.tiles.take_group(kind, members, &absent) {
            Some(slot) => self.hidden.push((kind, slot)),
            None => {
                let _ = self.tiles.remove_tile(&kind);
            }
        }
    }

    /// Puts a hidden panel back where it was; `false` when its old neighbours are all gone.
    /// `layout_memory` with the current sizes, if the tiles on screen still have its shape.
    fn memory(&self) -> Option<TileNode> {
        let mut memory = self.layout_memory.clone()?;
        let shown = self.tiles.leaves();
        let keep = |k: &TileKind| shown.contains(k);
        if !memory.pruned(&keep)?.same_shape(&self.tiles) {
            return None;
        }
        memory.take_ratios(&self.tiles, &keep);
        Some(memory)
    }

    /// Puts a hidden panel back where it was; `false` when there is nowhere to put it.
    fn show_tile(&mut self, kind: TileKind) -> bool {
        let slot = self.hidden.iter().position(|(k, _)| *k == kind).map(|i| self.hidden.remove(i).1);
        if let Some(memory) = self.memory()
            && memory.contains(&kind)
        {
            let mut keep = self.tiles.leaves();
            keep.push(kind);
            if kind == TileKind::Editor {
                // Hidden with the editor; the side editor is hidden again if it has no files.
                keep.push(TileKind::EditorSide);
            }
            if let Some(tiles) = memory.pruned(&|k| keep.contains(k)) {
                self.tiles = tiles;
                return true;
            }
        }
        slot.is_some_and(|slot| self.tiles.restore_group(slot))
    }

    /// The layout with every hidden panel back in its place, and the panels that were hidden
    /// (in hiding order): what a restart needs to rebuild this tab exactly.
    fn full_layout(&self) -> (TileNode, Vec<TileKind>) {
        let is_panel = |k: &TileKind| !matches!(k, TileKind::Terminal(_));
        if let Some(memory) = self.memory() {
            // Closed terminals leave; panels not on screen are the hidden ones.
            let shown = self.tiles.leaves();
            if let Some(full) = memory.pruned(&|k| shown.contains(k) || is_panel(k)) {
                let mut hidden: Vec<TileKind> = self.hidden.iter().map(|(k, _)| *k).filter(|k| full.contains(k) && !shown.contains(k)).collect();
                for k in full.leaves() {
                    if is_panel(&k) && !shown.contains(&k) && !hidden.contains(&k) {
                        hidden.push(k);
                    }
                }
                return (full, hidden);
            }
        }
        let mut tiles = self.tiles.clone();
        let mut hidden = Vec::new();
        for (kind, slot) in self.hidden.iter().rev() {
            if !tiles.contains(kind) && tiles.restore_group(slot.clone()) {
                hidden.push(*kind);
            }
        }
        hidden.reverse();
        (tiles, hidden)
    }

    fn reset_layout(
        &mut self,
        show_sessions: bool,
        show_files: bool,
        show_editor: bool,
        body_w: f32,
        island_w: &[f32; 3],
        default_split_ratio: f32,
    ) {
        let _ = self.tiles.remove_tile(&TileKind::Sessions);
        let _ = self.tiles.remove_tile(&TileKind::Files);
        let _ = self.tiles.remove_tile(&TileKind::Editor);
        let _ = self.tiles.remove_tile(&TileKind::EditorSide);
        self.hidden.clear();
        self.layout_memory = None;
        self.sync_panels(
            show_sessions,
            show_files,
            show_editor,
            body_w,
            island_w,
            default_split_ratio,
        );
        self.tiles.equalize_ratios();
    }

    fn tab_title(&self, manager: &SessionManager) -> String {
        if let Some(sid) = self.active_session_id()
            && let Some(sess) = manager.get_session(&sid)
        {
            let raw = sess.display_title();
            return shorten_windows_title(&raw, &sess.base_title());
        }
        "Terminal".to_string()
    }
}

pub struct AmsTermApp {
    manager: Arc<SessionManager>,
    runtime: Arc<tokio::runtime::Runtime>,
    agent_port: u16,
    shells: Vec<DetectedShell>,
    atlas: PixelIconAtlas,
    tabs: Vec<TabWorkspace>,
    active_tab_idx: usize,
    tab_custom_titles: HashMap<u64, String>,
    renaming_tab: Option<(u64, String)>,
    show_home: bool,
    /// Tab whose panel state the global visibility flags currently reflect.
    panels_tab_id: Option<u64>,
    /// Editor tab being dragged out to dock as its own editor (see `EditorState::tear_out`).
    torn_doc: Option<u64>,
    next_tab_id: u64,
    next_pane_id: u64,
    pane_views: HashMap<SessionId, TerminalViewState>,
    known_sessions: HashSet<SessionId>,
    /// Last output sequence the user has seen per session, to flag activity in background tabs.
    seen_seq: HashMap<SessionId, u64>,
    /// Running uploads/downloads/file loads, drawn as a progress card.
    transfers: Vec<Transfer>,
    next_transfer_id: u64,
    sidebar: SidebarState,
    sidebar_visible: bool,
    sftp_visible: bool,
    editor: EditorState,
    editor_close_after_save: std::collections::HashSet<u64>,
    /// Show the editor next to the terminal instead of replacing it.
    editor_split: bool,
    editor_split_ratio: f32,
    /// In split view: keyboard input goes to the editor (true) or the terminal (false).
    editor_focus: bool,
    /// Saved session a single click just dialled, so the second click of a double-click
    /// doesn't open a duplicate connection.
    last_saved_launch: Option<(String, Instant)>,
    /// Next periodic workspace save (see `autosave_workspace`); starts late to let tabs restore.
    workspace_autosave_at: Instant,
    /// Last folder each terminal reported, kept while a program hides its prompt.
    term_cwds: HashMap<SessionId, String>,
    /// Restored SSH panes waiting for their session, then for the connection.
    ssh_restore_panes: HashMap<(u64, PaneId), SshRestore>,
    ssh_restores: HashMap<SessionId, SshRestore>,
    /// Restored files still loading, as `(session id, path)`, since when; they keep the editor
    /// as it was. One that never loads (deleted meanwhile) is forgotten after a minute.
    restoring_files: HashMap<(String, String), Instant>,
    /// The editor tab that was in front when the app closed.
    restore_active_file: Option<ams_core::SavedFile>,
    multi_exec: bool,
    /// Tiles glide to their new place when the layout changes shape.
    tile_anim: TileAnim,
    /// Panes excluded from broadcast input (click their BROADCAST pill).
    broadcast_skip: HashSet<SessionId>,
    session_editor: Option<SessionEditorState>,
    snippet_editor: Option<SnippetEditorState>,
    snippet_prompt: Option<SnippetPromptState>,
    host_key_queue: VecDeque<PendingHostKey>,
    telemetry: TelemetryState,
    command_palette: CommandPaletteState,
    settings_modal: SettingsModalState,
    tour: Option<crate::tour::TourState>,
    command_history: ams_core::CommandHistory,
    whats_new: bool,
    search_overlay: SearchOverlayState,
    toast: Option<(String, Instant)>,
    toast_error: bool,
    /// Developer aid: `AMS_BENCH=<frames>` prints frame-time stats and exits.
    bench: Option<(usize, Instant, Vec<f32>)>,
    pending_delete_session: Option<(String, String)>,
    /// Output / connection tracking per session (long-command and auto-reconnect watching).
    watches: HashMap<SessionId, crate::watch::SessionWatch>,
    /// Sessions being written to a log file: id → flag that stops the writer.
    recordings: HashMap<SessionId, Arc<std::sync::atomic::AtomicBool>>,
    /// Reconnect attempts so far per server (`user@host:port`) and when the last one was made.
    reconnect_tries: HashMap<String, (usize, Instant)>,
    /// Reconnects scheduled: session id → when to try.
    reconnect_at: HashMap<SessionId, Instant>,
    /// Sessions currently running an explicit or automatic reconnect/restart attempt.
    reconnecting: HashSet<SessionId>,
    /// Files dropped on an SSH terminal, waiting for "upload or open?".
    pending_drop: Option<PendingDrop>,
    /// Island currently being dragged to the other side of the Home workspace.
    island_drag: Option<IslandDrag>,
    /// Floating tile currently being dragged in the 2D BSP tiling workspace.
    tile_drag: Option<(TileKind, String)>,
    /// Last rendered leaf rects for spatial tile navigation (`Ctrl+Alt+Arrows`).
    last_tile_rects: Vec<(TileKind, Rect)>,
    /// Last drawn width (incl. margins) of the sessions / files / editor islands.
    island_w: [f32; 3],
    /// Where each settled column was last frame; used to pick the drop slot.
    col_rects: Vec<(ams_core::LayoutPane, Rect)>,
    /// Place the dock from settings on the next frame (startup / reset); afterwards egui remembers drags.
    dock_place: bool,
    dock_last_screen: Vec2,
    applied_glass: Option<(bool, bool)>,
    frame_count: u32,
    backdrop_tex: Option<(ams_core::BackdropStyle, bool, egui::TextureHandle)>,
    clipboard: Option<arboard::Clipboard>,
    bg_tx: mpsc::UnboundedSender<BgMessage>,
    bg_rx: mpsc::UnboundedReceiver<BgMessage>,
    egui_ctx: Option<egui::Context>,
    on_exit_cb: Option<Box<dyn FnOnce() + Send>>,
    theme_override: Option<ThemeName>,
    icon_override: Option<IconPack>,
    last_theme: Option<ThemeName>,
    last_font_family: String,
}

impl AmsTermApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        manager: Arc<SessionManager>,
        runtime: Arc<tokio::runtime::Runtime>,
        agent_port: u16,
        theme_override: Option<ThemeName>,
        icon_override: Option<IconPack>,
        on_exit_cb: Option<Box<dyn FnOnce() + Send>>,
    ) -> Self {
        let settings = manager.settings();
        let initial_theme = theme_override.unwrap_or(settings.theme);
        install_fonts(&cc.egui_ctx, &settings.font_family);
        let theme = AppTheme::from_name(initial_theme);
        theme.apply_egui_visuals(&cc.egui_ctx);

        let ctx_wakeup = cc.egui_ctx.clone();
        // `request_repaint()` paints two frames, so that widgets settle; terminal output needs
        // one. A busy terminal is painted at most 60 times a second, and one that is off
        // screen 4 times (its tab's activity mark).
        let started = Instant::now();
        let output_frame = std::sync::atomic::AtomicU64::new(0);
        manager.set_ui_wakeup(Arc::new(move |wake| match wake {
            ams_core::terminal::Wake::State => ctx_wakeup.request_repaint(),
            ams_core::terminal::Wake::Output => {
                use std::sync::atomic::Ordering::Relaxed;
                let now = started.elapsed().as_micros() as u64;
                let last = output_frame.load(Relaxed);
                // A frame still ahead is shared by every terminal that prints before it.
                let at = if last > now { last } else { (last + 16_000).max(now + 1) };
                output_frame.store(at, Relaxed);
                ctx_wakeup.request_repaint_after(Duration::from_micros(at - now));
            }
            ams_core::terminal::Wake::HiddenOutput => ctx_wakeup.request_repaint_after(Duration::from_millis(250)),
        }));

        let (bg_tx, bg_rx) = mpsc::unbounded_channel();
        // WSL distros join the list a moment later: asking for them would delay the window.
        let shells = ams_pty::detect_windows_shells();
        {
            let (manager, tx, ctx) = (manager.clone(), bg_tx.clone(), cc.egui_ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(BgMessage::ShellsDetected(manager.detect_shells()));
                ctx.request_repaint();
            });
        }

        let hk_tx = bg_tx.clone();
        let hk_ctx = cc.egui_ctx.clone();
        ams_ssh::set_host_key_verifier(Arc::new(move |prompt: ams_ssh::HostKeyPrompt| {
            let tx = hk_tx.clone();
            let ctx = hk_ctx.clone();
            Box::pin(async move {
                let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
                if tx
                    .send(BgMessage::HostKeyPrompt(PendingHostKey {
                        prompt,
                        reply: reply_tx,
                    }))
                    .is_err()
                {
                    return false;
                }
                ctx.request_repaint();
                reply_rx.await.unwrap_or(false)
            })
        }));

        let mut app = Self {
            manager,
            runtime,
            agent_port,
            shells,
            atlas: PixelIconAtlas::default(),
            tabs: Vec::new(),
            active_tab_idx: 0,
            tab_custom_titles: HashMap::new(),
            renaming_tab: None,
            show_home: false,
            panels_tab_id: None,
            torn_doc: None,
            next_tab_id: 1,
            next_pane_id: 1,
            pane_views: HashMap::new(),
            known_sessions: HashSet::new(),
            seen_seq: HashMap::new(),
            transfers: Vec::new(),
            next_transfer_id: 1,
            sidebar: SidebarState::default(),
            sidebar_visible: settings.sidebar_visible,
            sftp_visible: false,
            editor: {
                let mut e = EditorState::default();
                e.map_big = true;
                e
            },
            editor_close_after_save: Default::default(),
            editor_split: true,
            editor_split_ratio: 0.5,
            editor_focus: true,
            last_saved_launch: None,
            workspace_autosave_at: Instant::now() + Duration::from_secs(8),
            term_cwds: HashMap::new(),
            ssh_restore_panes: HashMap::new(),
            ssh_restores: HashMap::new(),
            restoring_files: HashMap::new(),
            restore_active_file: None,
            multi_exec: false,
            broadcast_skip: HashSet::new(),
            tile_anim: TileAnim::default(),
            session_editor: None,
            snippet_editor: None,
            snippet_prompt: None,
            host_key_queue: VecDeque::new(),
            telemetry: TelemetryState::default(),
            command_palette: CommandPaletteState::default(),
            settings_modal: SettingsModalState::default(),
            tour: None,
            command_history: ams_core::CommandHistory::load_default(),
            whats_new: false,
            search_overlay: SearchOverlayState::default(),
            toast: None,
            toast_error: false,
            bench: std::env::var("AMS_BENCH")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .map(|n| (n, Instant::now(), Vec::new())),
            pending_delete_session: None,
            watches: HashMap::new(),
            recordings: HashMap::new(),
            reconnect_tries: HashMap::new(),
            reconnect_at: HashMap::new(),
            reconnecting: HashSet::new(),
            pending_drop: None,
            island_drag: None,
            tile_drag: None,
            last_tile_rects: Vec::new(),
            island_w: [300.0, 360.0, 520.0],
            col_rects: Vec::new(),
            dock_place: true,
            dock_last_screen: Vec2::ZERO,
            applied_glass: None,
            frame_count: 0,
            backdrop_tex: None,
            clipboard: arboard::Clipboard::new().ok(),
            bg_tx,
            bg_rx,
            egui_ctx: Some(cc.egui_ctx.clone()),
            on_exit_cb,
            theme_override,
            icon_override,
            last_theme: Some(initial_theme),
            last_font_family: settings.font_family.clone(),
        };

        if app.bench.is_none() {
            app.start_housekeeping(&settings);
        }
        // Nothing to reopen (first run, or every tab was closed): the home screen, no terminal.
        if !app.restore_workspace(&settings) {
            if app.bench.is_some() {
                app.spawn_local_into("powershell", None, None, true);
            } else {
                app.show_home = true;
            }
        }
        // `ams-term --edit <file>` opens a file straight in the editor.
        let args: Vec<String> = std::env::args().collect();
        if let Some(pos) = args.iter().position(|a| a == "--edit")
            && let Some(path) = args.get(pos + 1)
        {
            app.open_local_path(path);
        }
        app
    }

    /// Daily backup, first-run guide / what's-new, and the background update check.
    fn start_housekeeping(&mut self, settings: &ams_core::AppSettings) {
        // Copies of remote media left by the last run.
        std::thread::spawn(|| {
            let _ = std::fs::remove_dir_all(crate::viewers::temp_dir());
        });
        if let Some(dir) = ams_core::storage::config_dir() {
            std::thread::spawn(move || {
                let day = chrono::Local::now().format("%Y-%m-%d").to_string();
                let _ = ams_core::backup::backup_config(&dir, &day, ams_core::backup::KEEP);
            });
        }
        let version = env!("CARGO_PKG_VERSION");
        if settings.tour_seen < crate::tour::TOUR_VERSION {
            self.tour = Some(crate::tour::TourState::new(true));
        } else if settings.last_seen_version != version {
            self.whats_new = true;
        }
        if settings.check_updates {
            self.check_for_updates(false);
        }
    }

    fn check_for_updates(&mut self, manual: bool) {
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        std::thread::spawn(move || {
            let result = ams_core::update::fetch_latest().map_err(|e| e.to_string());
            let _ = tx.send(BgMessage::UpdateChecked { manual, result });
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    /// Reopens last session's tabs and local files. Returns `false` if there was nothing to restore.
    fn restore_workspace(&mut self, settings: &ams_core::AppSettings) -> bool {
        use ams_core::WorkspaceEntry;
        if !settings.restore_tabs || self.bench.is_some() {
            return false;
        }
        let mut any = false;
        if !settings.workspace_tabs.is_empty() {
            let active = settings.workspace_tab_active.min(settings.workspace_tabs.len() - 1);
            for (i, t) in settings.workspace_tabs.iter().enumerate() {
                any |= self.restore_saved_tab(t, i == active);
            }
            if any {
                // The focused tab's own panels apply on the first frame (see `sync_tab_panels`).
                self.panels_tab_id = None;
            }
        }
        for (i, entry) in settings.workspace.iter().enumerate().filter(|_| settings.workspace_tabs.is_empty()) {
            let focus = i == settings.workspace_active.min(settings.workspace.len().saturating_sub(1));
            match entry {
                WorkspaceEntry::Local { shell, cwd } => {
                    let shell = self.saved_shell_hint(shell);
                    self.spawn_local_inner(&shell, None, None, focus, None, cwd.clone());
                    any = true;
                }
                WorkspaceEntry::Ssh { saved_id, .. } => {
                    if self.manager.get_saved_session(saved_id).is_some() {
                        self.launch_saved(saved_id, None);
                        any = true;
                    }
                }
            }
        }
        // Files load in the background and leave the editor shown or hidden as each tab had it.
        self.restore_active_file = settings.workspace_active_file.clone();
        for f in &settings.workspace_files {
            if std::path::Path::new(f).is_file() {
                self.restoring_files.insert((String::new(), f.clone()), Instant::now());
                self.open_local_path(f);
            }
        }
        // Remote files wait for the first restored terminal on their server.
        for f in &settings.workspace_remote_files {
            let pane = self.ssh_restore_panes.iter_mut().filter(|(_, r)| r.saved_id == f.saved_id).min_by_key(|(k, _)| **k);
            if let Some((_, r)) = pane
                && !r.files.contains(&f.path)
            {
                r.files.push(f.path.clone());
            }
        }
        any || !self.restoring_files.is_empty()
    }

    /// A saved local shell, as a hint `spawn_local_into` understands. Versions up to 0.6.2 saved a
    /// WSL terminal as the bare distro name (`Ubuntu-24.04`), which reopened as PowerShell.
    fn saved_shell_hint(&self, saved: &str) -> String {
        let s = saved.trim();
        let known = ["cmd", "pwsh", "bash", "powershell", "wsl"];
        if known.iter().any(|k| s.eq_ignore_ascii_case(k)) || s.to_ascii_lowercase().starts_with("wsl:") {
            return s.to_string();
        }
        // Asked again because the startup list has no WSL distros yet.
        match self.manager.detect_shells().iter().find_map(|d| match &d.shell_type {
            ShellType::Wsl(name) if name.eq_ignore_ascii_case(s) => Some(name.clone()),
            _ => None,
        }) {
            Some(name) => format!("wsl:{name}"),
            None => s.to_string(),
        }
    }

    /// What to reopen for a live session, if it can be reopened at all.
    fn workspace_entry_for(&self, sid: &SessionId) -> Option<ams_core::WorkspaceEntry> {
        use ams_core::WorkspaceEntry;
        let sess = self.manager.get_session(sid).filter(|s| s.open_to_agents())?;
        let cwd = self.term_cwds.get(sid).cloned();
        Some(match &sess.kind {
            ams_core::SessionKind::Local { shell, .. } => WorkspaceEntry::Local { shell: shell.hint(), cwd },
            ams_core::SessionKind::Ssh { saved_id: Some(id), .. } => WorkspaceEntry::Ssh { saved_id: id.clone(), cwd },
            _ => return None,
        })
    }

    /// Updates the folder each terminal is in, for saving. A terminal running a program shows
    /// no prompt, so its last known folder stays.
    fn refresh_term_cwds(&mut self) {
        let ids = self.manager.session_ids();
        self.term_cwds.retain(|sid, _| ids.contains(sid));
        let home = std::env::var("USERPROFILE").ok();
        for sid in ids {
            let Some(sess) = self.manager.get_session(&sid) else { continue };
            // Until the prompt shows, a restored terminal is where it was asked to start.
            let pending = match &sess.kind {
                ams_core::SessionKind::Local { cwd, .. } => cwd.clone(),
                ams_core::SessionKind::Ssh { .. } => self.ssh_restores.get(&sid).and_then(|r| r.cwd.clone()),
            };
            if self.ssh_restores.contains_key(&sid) {
                if let Some(c) = pending {
                    self.term_cwds.insert(sid, c);
                }
                continue;
            }
            let Some(raw) = sess.detected_cwd() else {
                if let Some(c) = pending {
                    self.term_cwds.entry(sid).or_insert(c);
                }
                continue;
            };
            let cwd = match &sess.kind {
                ams_core::SessionKind::Local { shell, .. } => local_restore_cwd(shell, &raw, home.as_deref()),
                ams_core::SessionKind::Ssh { .. } => ssh_cd_line(&raw).map(|_| raw.trim().to_string()),
            };
            match cwd {
                Some(c) => self.term_cwds.insert(sid, c),
                None => self.term_cwds.remove(&sid),
            };
        }
    }

    /// How an editor file is saved so it can reopen: local files by path (also those opened
    /// through a Windows terminal's Files panel), remote ones by saved session.
    fn saved_file_of(&self, d: &crate::editor::EditorDoc) -> Option<ams_core::SavedFile> {
        if d.path.contains("://") {
            return None;
        }
        let local = |path: String| Some(ams_core::SavedFile { saved_id: String::new(), path });
        if d.session_id.is_empty() {
            return local(d.path.clone());
        }
        let sess = self.manager.get_session(&d.session_id)?;
        match &sess.kind {
            ams_core::SessionKind::Local { shell, .. } if !matches!(shell, ShellType::Wsl(_)) => {
                windows_local_path(&d.path).and_then(local)
            }
            ams_core::SessionKind::Ssh { saved_id: Some(id), .. } => {
                Some(ams_core::SavedFile { saved_id: id.clone(), path: d.path.clone() })
            }
            _ => None,
        }
    }

    /// Whether the doc of `(session id, path)` is the saved file `f`.
    fn is_saved_file(&self, f: &ams_core::SavedFile, sid: &str, path: &str) -> bool {
        if f.saved_id.is_empty() {
            return sid.is_empty() && f.path == path;
        }
        f.path == path
            && self.manager.get_session(&sid.to_string()).is_some_and(
                |s| s.agent_view().is_none() && matches!(&s.kind, ams_core::SessionKind::Ssh { saved_id: Some(id), .. } if *id == f.saved_id),
            )
    }

    /// Before a file loads into the editor: if it is being restored, what to put back after.
    fn begin_file_open(&mut self, sid: &str, path: &str) -> Option<(bool, usize, bool)> {
        let before = self
            .restoring_files
            .remove(&(sid.to_string(), path.to_string()))
            .map(|_| (self.editor.visible, self.editor.active, self.editor.docs.is_empty()));
        if before.is_none() {
            // A file the user opened is the front one now.
            self.restore_active_file = None;
        }
        before
    }

    /// A restored file doesn't show the editor or take the front tab from the file that was
    /// in front when the app closed.
    fn end_file_open(&mut self, before: Option<(bool, usize, bool)>, sid: &str, path: &str) {
        let Some((visible, active, was_empty)) = before else { return };
        if !self.tabs.is_empty() {
            self.editor.visible = visible;
        }
        let Some(idx) = self.editor.docs.iter().position(|d| d.session_id == sid && d.path == path) else { return };
        self.editor.docs[idx].want_focus = false;
        let wanted = self.restore_active_file.as_ref().is_some_and(|f| self.is_saved_file(f, sid, path));
        if wanted {
            self.editor.active = idx;
            self.restore_active_file = None;
        } else if !was_empty {
            self.editor.active = active.min(self.editor.docs.len() - 1);
        }
    }

    /// Sends restored SSH terminals back to their folder and reopens their files once connected.
    fn run_ssh_restores(&mut self, actions: &mut Vec<AppAction>) {
        // A terminal that never came (the host needs details first) restores nothing.
        self.ssh_restore_panes.retain(|_, r| r.started.elapsed() < Duration::from_secs(300));
        if self.ssh_restores.is_empty() {
            return;
        }
        let ids: Vec<SessionId> = self.ssh_restores.keys().cloned().collect();
        for sid in ids {
            let sess = self.manager.get_session(&sid);
            let status = sess.as_ref().map(|s| s.status());
            let Some(r) = self.ssh_restores.get_mut(&sid) else { continue };
            let gave_up = match &status {
                None | Some(ams_core::SessionStatus::Exited(_) | ams_core::SessionStatus::Error(_)) => true,
                Some(ams_core::SessionStatus::Connected) => false,
                // Waiting on a password or a slow host.
                Some(_) => r.started.elapsed() > Duration::from_secs(300),
            };
            if gave_up {
                self.ssh_restores.remove(&sid);
                continue;
            }
            let (Some(sess), Some(ams_core::SessionStatus::Connected)) = (sess, status) else { continue };
            let since = *r.connected_at.get_or_insert_with(Instant::now);
            for path in std::mem::take(&mut r.files) {
                self.restoring_files.insert((sid.clone(), path.clone()), Instant::now());
                let file_name = path.rsplit('/').next().unwrap_or(&path).to_string();
                actions.push(AppAction::SftpOpenPreview { session_id: sid.clone(), remote_path: path, file_name });
            }
            // Wait for the prompt (or a moment, for prompts that don't show the folder).
            let here = sess.detected_cwd();
            if here.is_none() && since.elapsed() < Duration::from_secs(3) {
                continue;
            }
            let r = self.ssh_restores.remove(&sid).expect("restore present");
            if let Some(cwd) = r.cwd
                && here.as_deref().map(str::trim) != Some(cwd.as_str())
                && let Some(line) = ssh_cd_line(&cwd)
            {
                self.runtime.spawn(async move {
                    let _ = sess.send_input(&line).await;
                });
            }
        }
        if let Some(c) = &self.egui_ctx {
            c.request_repaint_after(Duration::from_millis(250));
        }
    }

    /// A tab's layout for saving: panes that can't be reopened and editor tiles drop out.
    fn saved_tab(&self, tab: &TabWorkspace) -> Option<ams_core::SavedTab> {
        /// `editors`: whether the editor tiles are written (only in `panels`, see `SavedTile`).
        fn walk(
            app: &AmsTermApp,
            tab: &TabWorkspace,
            node: &TileNode,
            panes: &mut Vec<(PaneId, ams_core::WorkspaceEntry)>,
            editors: bool,
        ) -> Option<ams_core::SavedTile> {
            use ams_core::SavedTile;
            match node {
                TileNode::Leaf(TileKind::Terminal(pid)) => {
                    if let Some(idx) = panes.iter().position(|(p, _)| p == pid) {
                        return Some(SavedTile::Pane { idx });
                    }
                    let sid = tab.find_session(*pid)?;
                    let entry = app.workspace_entry_for(&sid)?;
                    panes.push((*pid, entry));
                    Some(SavedTile::Pane { idx: panes.len() - 1 })
                }
                TileNode::Leaf(TileKind::Sessions) => Some(SavedTile::Sessions),
                TileNode::Leaf(TileKind::Files) => Some(SavedTile::Files),
                TileNode::Leaf(TileKind::Editor) => editors.then_some(SavedTile::Editor),
                TileNode::Leaf(TileKind::EditorSide) => editors.then_some(SavedTile::EditorSide),
                TileNode::Split { dir, ratio, first, second } => {
                    let a = walk(app, tab, first, panes, editors);
                    let b = walk(app, tab, second, panes, editors);
                    match (a, b) {
                        (Some(a), Some(b)) => Some(SavedTile::Split {
                            vertical: *dir == SplitDir::Vertical,
                            ratio: *ratio,
                            first: Box::new(a),
                            second: Box::new(b),
                        }),
                        (a, b) => a.or(b),
                    }
                }
            }
        }
        let mut panes = Vec::new();
        let layout = walk(self, tab, &tab.tiles, &mut panes, false)?;
        let (full, hidden) = tab.full_layout();
        // Panels that are only out of sight, or editors on screen: keep where they sit.
        let has_editor = full.contains(&TileKind::Editor) || full.contains(&TileKind::EditorSide);
        let (panels, hidden) = if hidden.is_empty() && !has_editor {
            (None, Vec::new())
        } else {
            let panels = walk(self, tab, &full, &mut panes, true);
            let hidden = hidden.iter().filter_map(|k| saved_tile_of(*k)).collect();
            (panels, hidden)
        };
        let panes: Vec<_> = panes.into_iter().map(|(_, e)| e).collect();
        (!panes.is_empty()).then_some(ams_core::SavedTab { panes, layout, panels, hidden })
    }

    /// Rebuilds a saved tab with fresh pane ids and starts its sessions into their panes.
    fn restore_saved_tab(&mut self, saved: &ams_core::SavedTab, focus: bool) -> bool {
        use ams_core::{SavedTile, WorkspaceEntry};
        fn build(
            node: &SavedTile,
            ids: &[Option<PaneId>],
        ) -> Option<TileNode> {
            match node {
                SavedTile::Pane { idx } => ids.get(*idx).copied().flatten().map(|p| TileNode::Leaf(TileKind::Terminal(p))),
                SavedTile::Sessions => Some(TileNode::Leaf(TileKind::Sessions)),
                SavedTile::Files => Some(TileNode::Leaf(TileKind::Files)),
                SavedTile::Editor => Some(TileNode::Leaf(TileKind::Editor)),
                SavedTile::EditorSide => Some(TileNode::Leaf(TileKind::EditorSide)),
                SavedTile::Split { vertical, ratio, first, second } => {
                    match (build(first, ids), build(second, ids)) {
                        (Some(a), Some(b)) => Some(TileNode::Split {
                            dir: if *vertical { SplitDir::Vertical } else { SplitDir::Horizontal },
                            ratio: ratio.clamp(0.01, 0.99),
                            first: Box::new(a),
                            second: Box::new(b),
                        }),
                        (a, b) => a.or(b),
                    }
                }
            }
        }
        // Panes whose saved SSH session was deleted are skipped.
        let ids: Vec<Option<PaneId>> = saved
            .panes
            .iter()
            .map(|e| match e {
                WorkspaceEntry::Ssh { saved_id, .. } if self.manager.get_saved_session(saved_id).is_none() => None,
                _ => Some(self.alloc_pane_id()),
            })
            .collect();
        let Some(first_pid) = ids.iter().flatten().next().copied() else { return false };
        let full = saved.panels.as_ref().and_then(|p| build(p, &ids)).filter(|t| t.terminal_count() > 0);
        let Some(tiles) = full.or_else(|| build(&saved.layout, &ids)) else { return false };
        let tab_id = self.alloc_tab_id();
        let mut tab = TabWorkspace::new(tab_id, first_pid, None);
        for pid in ids.iter().flatten() {
            tab.pane_sessions.insert(*pid, None);
        }
        tab.tiles = tiles;
        // Hide again what was hidden, in the same order, so each panel keeps its place. An
        // editor that was on screen stays, and shows once its files load.
        for kind in saved.hidden.iter().filter_map(tile_kind_of) {
            if tab.tiles.contains(&kind) {
                tab.hide_tile(kind);
            }
        }
        let has = |k: TileKind| tab.tiles.contains(&k);
        tab.panels = Some(TabPanels {
            sessions: has(TileKind::Sessions),
            files: has(TileKind::Files),
            editor: has(TileKind::Editor),
        });
        self.tabs.push(tab);
        if focus {
            self.active_tab_idx = self.tabs.len() - 1;
        }
        for (entry, pid) in saved.panes.iter().zip(ids) {
            let Some(pid) = pid else { continue };
            let target = Some((tab_id, pid));
            match entry {
                WorkspaceEntry::Local { shell, cwd } => {
                    let shell = self.saved_shell_hint(shell);
                    self.spawn_local_inner(&shell, None, target, focus && pid == first_pid, None, cwd.clone())
                }
                WorkspaceEntry::Ssh { saved_id, cwd } => {
                    self.ssh_restore_panes.insert(
                        (tab_id, pid),
                        SshRestore { saved_id: saved_id.clone(), cwd: cwd.clone(), files: Vec::new(), started: Instant::now(), connected_at: None },
                    );
                    self.launch_saved(saved_id, target)
                }
            }
        }
        true
    }

    /// Snapshot of what's open, written on exit so the next launch can restore it.
    fn save_workspace(&self) {
        use ams_core::WorkspaceEntry;
        let mut entries: Vec<WorkspaceEntry> = Vec::new();
        let mut active = 0usize;
        for (ti, tab) in self.tabs.iter().enumerate() {
            let mut sids = Vec::new();
            tab.collect_session_ids(&mut sids);
            for sid in sids {
                let Some(entry) = self.workspace_entry_for(&sid) else { continue };
                if ti == self.active_tab_idx {
                    active = entries.len();
                }
                entries.push(entry);
            }
        }
        let (mut files, mut remote_files, mut active_file) = (Vec::new(), Vec::new(), None);
        for (i, d) in self.editor.docs.iter().enumerate() {
            let Some(f) = self.saved_file_of(d) else { continue };
            if i == self.editor.active {
                active_file = Some(f.clone());
            }
            if !f.saved_id.is_empty() {
                if !remote_files.contains(&f) {
                    remote_files.push(f);
                }
            } else if !files.contains(&f.path) {
                files.push(f.path);
            }
        }
        // Files still being restored stay on the list.
        for ((sid, path), _) in self.restoring_files.iter().filter(|(_, at)| at.elapsed() < Duration::from_secs(60)) {
            let saved_id = match self.manager.get_session(sid).map(|s| s.kind.clone()) {
                _ if sid.is_empty() => String::new(),
                Some(ams_core::SessionKind::Ssh { saved_id: Some(id), .. }) => id,
                _ => continue,
            };
            let f = ams_core::SavedFile { saved_id, path: path.clone() };
            if f.saved_id.is_empty() {
                if !files.contains(&f.path) {
                    files.push(f.path);
                }
            } else if !remote_files.contains(&f) {
                remote_files.push(f);
            }
        }
        for r in self.ssh_restores.values().chain(self.ssh_restore_panes.values()) {
            for path in &r.files {
                let f = ams_core::SavedFile { saved_id: r.saved_id.clone(), path: path.clone() };
                if !remote_files.contains(&f) {
                    remote_files.push(f);
                }
            }
        }
        // The front file is still on its way: it stays the front one.
        if let Some(f) = &self.restore_active_file
            && !self.editor.docs.iter().any(|d| self.is_saved_file(f, &d.session_id, &d.path))
            && (files.contains(&f.path) && f.saved_id.is_empty() || remote_files.contains(f))
        {
            active_file = Some(f.clone());
        }
        let mut tabs = Vec::new();
        let mut tab_active = 0usize;
        for (ti, tab) in self.tabs.iter().enumerate() {
            if let Some(t) = self.saved_tab(tab) {
                if ti == self.active_tab_idx {
                    tab_active = tabs.len();
                }
                tabs.push(t);
            }
        }
        let cur = self.manager.settings();
        if cur.workspace == entries
            && cur.workspace_active == active
            && cur.workspace_files == files
            && cur.workspace_remote_files == remote_files
            && cur.workspace_active_file == active_file
            && cur.workspace_tabs == tabs
            && cur.workspace_tab_active == tab_active
        {
            return;
        }
        self.manager.update_settings(|s| {
            s.workspace = entries;
            s.workspace_active = active;
            s.workspace_files = files;
            s.workspace_remote_files = remote_files;
            s.workspace_active_file = active_file;
            s.workspace_tabs = tabs;
            s.workspace_tab_active = tab_active;
        });
    }

    /// Saves the open tabs a couple of seconds after they change, not only on a clean exit, so an
    /// update, a shutdown or a crash still reopens them. Waits while tabs are being restored or
    /// terminals are starting, so a half-open workspace never replaces the saved one.
    fn autosave_workspace(&mut self) {
        if self.workspace_autosave_at.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.workspace_autosave_at = Instant::now();
        let starting = self.tabs.iter().any(|t| t.pane_sessions.values().any(|s| s.is_none()));
        if !starting {
            self.restoring_files.retain(|_, at| at.elapsed() < Duration::from_secs(60));
            self.refresh_term_cwds();
            self.save_workspace();
        }
    }

    /// Marks the visible tab as seen and returns ids of other tabs that printed something since.
    fn update_tab_activity(&mut self) -> HashSet<u64> {
        let mut unread = HashSet::new();
        let visible = if self.show_home { None } else { Some(self.active_tab_idx) };
        for (idx, tab) in self.tabs.iter().enumerate() {
            let mut sids = Vec::new();
            tab.collect_session_ids(&mut sids);
            for sid in sids {
                let Some(sess) = self.manager.get_session(&sid) else { continue };
                let seq = sess.current_seq();
                let seen = self.seen_seq.entry(sid).or_insert(seq);
                if Some(idx) == visible {
                    *seen = seq;
                } else if seq > *seen {
                    unread.insert(tab.id);
                }
            }
        }
        unread
    }

    fn alloc_tab_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    fn alloc_pane_id(&mut self) -> PaneId {
        let id = self.next_pane_id;
        self.next_pane_id += 1;
        id
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
        self.toast_error = false;
        if let Some(ctx) = &self.egui_ctx {
            ctx.request_repaint();
        }
    }

    /// Error toasts stay on screen longer and are drawn with a warning marker.
    fn set_error_toast(&mut self, msg: impl Into<String>) {
        self.set_toast(msg);
        self.toast_error = true;
    }

    fn toast_total(&self) -> Duration {
        if self.toast_error {
            Duration::from_millis(9000)
        } else {
            Duration::from_millis(3200)
        }
    }

    fn clear_text_edit_focus(&self, ctx: &egui::Context) {
        if ctx.text_edit_focused()
            && let Some(focused_id) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(focused_id));
        }
    }

    fn copy_to_clipboard(&mut self, text: &str, toast_msg: Option<&str>) {
        if let Some(cb) = self.clipboard.as_mut() {
            let _ = cb.set_text(text.to_string());
        } else if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(text.to_string());
            self.clipboard = Some(cb);
        }
        if let Some(msg) = toast_msg {
            self.set_toast(msg);
        }
    }

    fn read_clipboard(&mut self) -> Option<String> {
        if let Some(cb) = self.clipboard.as_mut() {
            return cb.get_text().ok();
        }
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let t = cb.get_text().ok();
            self.clipboard = Some(cb);
            return t;
        }
        None
    }

    fn active_session_id(&self) -> Option<SessionId> {
        if self.show_home {
            return None;
        }
        self.tabs
            .get(self.active_tab_idx)
            .and_then(|t| t.active_session_id())
    }

    fn spawn_local_into(
        &self,
        shell: &str,
        title: Option<String>,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
    ) {
        self.spawn_local_inner(shell, title, target_pane, focus, None, None);
    }

    fn spawn_local_as_admin(&self, shell: &str, title: String, target_pane: Option<(u64, PaneId)>, cwd: Option<String>) {
        let (manager, tx, ctx) = (self.manager.clone(), self.bg_tx.clone(), self.egui_ctx.clone());
        let req = OpenLocalRequest { shell: Some(shell.to_string()), title: Some(title), cwd, elevated: true, ..Default::default() };
        self.runtime.spawn(async move {
            let _ = tx.send(match manager.open_local(req).await {
                Ok(session) => BgMessage::SessionOpened { session, target_pane, focus: true },
                Err(e) => BgMessage::ErrorToast(e.to_string()),
            });
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    /// `cwd`: the folder to start in (a Windows path, or a Linux one for WSL).
    fn spawn_local_inner(
        &self,
        shell: &str,
        title: Option<String>,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
        reconnect_of: Option<SessionId>,
        cwd: Option<String>,
    ) {
        let manager = self.manager.clone();
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        let req = OpenLocalRequest {
            shell: Some(shell.to_string()),
            title,
            cwd,
            ..Default::default()
        };
        self.runtime.spawn(async move {
            match manager.open_local(req).await {
                Ok(session) => {
                    let _ = tx.send(BgMessage::SessionOpened {
                        session,
                        target_pane,
                        focus,
                    });
                }
                Err(e) => {
                    let msg = format!("Local spawn failed: {e}");
                    if let Some(old_session_id) = reconnect_of {
                        let _ = tx.send(BgMessage::ReconnectFailed {
                            old_session_id,
                            error: msg,
                        });
                    } else {
                        let _ = tx.send(BgMessage::ErrorToast(msg));
                    }
                }
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    /// Opens a new terminal of the same kind as session `sid` (same shell, or same SSH host
    /// and profile), in `target_pane` or in a new tab. Returns false if `sid` is unknown.
    fn open_session_like(&self, sid: &SessionId, target_pane: Option<(u64, PaneId)>) -> bool {
        let Some(sess) = self.manager.get_session(sid) else { return false };
        match &sess.kind {
            ams_core::SessionKind::Local { shell, .. } => {
                let hint = shell.hint();
                self.spawn_local_into(&hint, None, target_pane, true);
            }
            ams_core::SessionKind::Ssh { host, port, username, saved_id } => {
                let req = OpenSshRequest {
                    saved_id: saved_id.clone(),
                    host: Some(host.clone()),
                    port: Some(*port),
                    username: Some(username.clone()),
                    password: None,
                    key_path: None,
                    passphrase: None,
                    auth_method: None,
                    cols: None,
                    rows: None,
                    title: None,
                    strict_host_key: None,
                    jump_host: None,
                    jump_resolved: None,
                    agent_forwarding: false,
                    x11_forwarding: saved_id.is_some(),
                };
                self.spawn_ssh_request(req, target_pane, true);
            }
        }
        true
    }

    fn spawn_ssh_request(
        &self,
        req: OpenSshRequest,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
    ) {
        self.spawn_ssh_inner(req, target_pane, focus, None);
    }

    fn spawn_ssh_inner(
        &self,
        req: OpenSshRequest,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
        reconnect_of: Option<SessionId>,
    ) {
        let manager = self.manager.clone();
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        let target = match (&req.saved_id, &req.host) {
            (Some(id), _) => manager
                .get_saved_session(id)
                .map(|s| format!("{}@{}", s.username, s.host))
                .unwrap_or_default(),
            (None, Some(h)) => format!("{}@{h}", req.username.as_deref().unwrap_or("root")),
            _ => String::new(),
        };
        self.runtime.spawn(async move {
            let attach = |session| {
                let _ = tx.send(BgMessage::SessionOpened { session, target_pane, focus });
                if let Some(c) = &ctx { c.request_repaint(); }
            };
            if let Some(old_session_id) = reconnect_of {
                match manager.open_ssh(req).await {
                    Ok(session) => attach(session),
                    Err(e) => {
                        let _ = tx.send(BgMessage::ReconnectFailed {
                            old_session_id,
                            error: e.to_string(),
                        });
                    }
                }
            } else if let Err(e) = manager.open_ssh_tab(req, attach).await {
                let _ = tx.send(BgMessage::ErrorToast(friendly_ssh_error(&e.to_string(), &target)));
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    /// Brings the terminal into view: a full-width editor steps aside, a side-by-side one just
    /// stops owning the keyboard.
    fn reveal_terminal(&mut self) {
        if self.editor_split {
            self.editor_focus = false;
        } else {
            self.editor.visible = false;
        }
    }

    /// Switches to the tab/pane showing session `sid` and reveals its terminal.
    fn goto_session_terminal(&mut self, sid: &str, ctx: &egui::Context) -> bool {
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            let mut leaves = Vec::new();
            tab.collect_leaves(&mut leaves);
            if let Some((pid, _)) = leaves.into_iter().find(|(_, s)| s.as_deref() == Some(sid)) {
                self.active_tab_idx = idx;
                self.show_home = false;
                tab.active_pane = pid;
                tab.focused_tile = TileKind::Terminal(pid);
                self.manager.set_active_session_id(Some(sid.to_string()));
                self.reveal_terminal();
                self.clear_text_edit_focus(ctx);
                return true;
            }
        }
        false
    }

    fn attach_session_to_ui(
        &mut self,
        session: Arc<SessionHandle>,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
    ) {
        let sid = session.id.clone();
        if let Some(r) = target_pane.and_then(|t| self.ssh_restore_panes.remove(&t)) {
            self.ssh_restores.insert(sid.clone(), r);
        }

        // Check if this session is already attached to any tab/pane (avoids duplicate tabs when
        // both sync_external_sessions and BgMessage::SessionOpened observe the same session).
        if let Some(existing_idx) = self.tabs.iter().position(|t| {
            let mut sids = Vec::new();
            t.collect_session_ids(&mut sids);
            sids.contains(&sid)
        }) {
            self.known_sessions.insert(sid.clone());
            self.reconnecting.remove(&sid);
            if focus {
                self.active_tab_idx = existing_idx;
                self.show_home = false;
                self.reveal_terminal();
                let pid = self.tabs[existing_idx].active_pane;
                self.tabs[existing_idx].focused_tile = TileKind::Terminal(pid);
                self.manager.set_active_session_id(Some(sid));
                if let Some(ctx) = self.egui_ctx.clone() {
                    self.clear_text_edit_focus(&ctx);
                }
            }
            return;
        }

        if let Some((tab_id, pane_id)) = target_pane
            && let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id)
        {
            let old_sid = tab.find_session(pane_id);
            if tab.set_pane_session(pane_id, sid.clone()) {
                // Replacing a dead session (reconnect): carry its editor files over and drop it.
                if let Some(old) = old_sid
                    && old != sid
                    && self
                        .manager
                        .get_session(&old)
                        .is_some_and(|s| matches!(
                            s.status(),
                            ams_core::SessionStatus::Exited(_) | ams_core::SessionStatus::Error(_)
                        ))
                {
                    self.reconnecting.remove(&old);
                    self.reconnect_at.remove(&old);
                    self.editor.remap_session(&old, &sid);
                    self.pane_views.remove(&old);
                    let mgr = self.manager.clone();
                    self.runtime.spawn(async move {
                        let _ = mgr.close_session(&old).await;
                    });
                }
            }
        }
        if let Some((tab_id, pane_id)) = target_pane
            && let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            && tab.find_session(pane_id).as_deref() == Some(sid.as_str())
        {
            self.known_sessions.insert(sid.clone());
            self.reconnecting.remove(&sid);
            self.pane_views.entry(sid.clone()).or_default();
            if focus {
                tab.active_pane = pane_id;
                tab.focused_tile = TileKind::Terminal(pane_id);
                self.show_home = false;
                self.editor_focus = false;
                self.manager.set_active_session_id(Some(sid));
                if let Some(ctx) = self.egui_ctx.clone() {
                    self.clear_text_edit_focus(&ctx);
                }
            }
            return;
        }

        if self.known_sessions.contains(&sid) {
            return;
        }

        self.known_sessions.insert(sid.clone());
        self.reconnecting.remove(&sid);
        self.pane_views.entry(sid.clone()).or_default();

        let tab_id = self.alloc_tab_id();
        let pane_id = self.alloc_pane_id();
        self.tabs.push(TabWorkspace::new(tab_id, pane_id, Some(sid.clone())));
        if focus || self.tabs.len() == 1 {
            self.active_tab_idx = self.tabs.len() - 1;
            self.show_home = false;
            self.manager.set_active_session_id(Some(sid));
            if focus && let Some(ctx) = self.egui_ctx.clone() {
                self.clear_text_edit_focus(&ctx);
            }
        }
    }

    fn drain_background(&mut self) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgMessage::SessionOpened {
                    session,
                    target_pane,
                    focus,
                } => {
                    self.attach_session_to_ui(session, target_pane, focus);
                }
                BgMessage::ErrorToast(e) => {
                    self.sidebar.sftp.loading = false;
                    self.set_error_toast(e);
                }
                BgMessage::InfoToast(m) => {
                    self.set_toast(m);
                }
                BgMessage::RecordingFailed(sid, m) => {
                    self.recordings.remove(&sid);
                    self.set_error_toast(m);
                }
                BgMessage::ShellsDetected(shells) => self.shells = shells,
                BgMessage::UpdateChecked { manual, result } => {
                    use crate::modals::UpdateUi;
                    match result {
                        Ok(r) if ams_core::update::is_newer(&r.version, env!("CARGO_PKG_VERSION")) => {
                            self.set_toast(format!(
                                "Version {} is available — Settings → About",
                                r.version
                            ));
                            self.settings_modal.update = UpdateUi::Available(r);
                        }
                        Ok(_) => {
                            self.settings_modal.update = UpdateUi::UpToDate;
                            if manual {
                                self.set_toast("You have the latest version");
                            }
                        }
                        Err(e) => {
                            self.settings_modal.update = UpdateUi::Failed(e.clone());
                            if manual {
                                self.set_error_toast(format!("Couldn't check for updates: {e}"));
                            }
                        }
                    }
                }
                BgMessage::SftpListed {
                    session_id,
                    path,
                    entries,
                    resolved_home,
                } => {
                    if self.sidebar.sftp.bound_session_id.as_deref() == Some(&session_id) {
                        if let Some(home) = resolved_home {
                            self.sidebar.sftp.home_dir = Some(home);
                        }
                        self.sidebar.sftp.loading = false;
                        self.sidebar.sftp.error = None;
                        self.sidebar.sftp.current_path = path.clone();
                        self.sidebar.sftp.path_input = path.clone();
                        self.sidebar.sftp.history.visit(&path);
                        let mut entries = entries;
                        crate::sftp_view::sort_entries(&mut entries, self.sidebar.sftp.sort, self.sidebar.sftp.sort_desc);
                        self.sidebar.sftp.entries = entries;
                        if let Some(next) = self.sidebar.sftp.pending_follow_path.take()
                            && next != path
                        {
                            self.trigger_sftp_list_inner(session_id, next, true);
                        }
                    }
                }
                BgMessage::SftpError {
                    session_id,
                    error,
                    from_follow,
                } => {
                    if self.sidebar.sftp.bound_session_id.as_deref() == Some(&session_id) {
                        self.sidebar.sftp.loading = false;
                        if !from_follow {
                            self.sidebar.sftp.error = Some(error);
                        }
                        if let Some(next) = self.sidebar.sftp.pending_follow_path.take()
                            && next != self.sidebar.sftp.current_path
                        {
                            self.trigger_sftp_list_inner(session_id, next, true);
                        }
                    }
                }
                BgMessage::EditorLoaded {
                    session_id,
                    remote_path,
                    file_name,
                    bytes,
                    stamp,
                    tail_of,
                    win_start,
                    goto_line,
                } => {
                    self.sidebar.sftp.loading = false;
                    let origin = self.session_origin(&session_id);
                    let (sid, path) = (session_id.clone(), remote_path.clone());
                    let restoring = self.begin_file_open(&sid, &path);
                    let before = self.editor.docs.len();
                    if let Some(note) = self.editor.open_remote(
                        session_id,
                        origin,
                        remote_path,
                        file_name,
                        bytes,
                        stamp,
                    ) {
                        self.set_toast(note);
                    }
                    if let Some(total) = tail_of {
                        self.editor.mark_tail(&sid, &path, total, win_start);
                        let id = self.editor.docs.iter().find(|d| d.session_id == sid && d.path == path).map(|d| d.id);
                        if let (Some(id), Some(c)) = (id, self.egui_ctx.clone()) {
                            self.editor_ensure_line_base(id, &c);
                        }
                    }
                    if let Some(id) = self
                        .editor
                        .docs
                        .iter()
                        .find(|d| d.session_id == sid && d.path == path)
                        .map(|d| d.id)
                    {
                        if let Some(line) = goto_line {
                            self.editor.goto_line(id, line);
                        } else if self.editor.docs.len() > before {
                            self.restore_position(id);
                        }
                    }
                    self.end_file_open(restoring, &sid, &path);
                }
                BgMessage::EditorLocalLoaded {
                    path,
                    file_name,
                    bytes,
                    stamp,
                    goto_line,
                } => {
                    let restoring = self.begin_file_open("", &path);
                    // A file restored beside tabs opens behind the home screen if that is up.
                    if restoring.is_none() || self.tabs.is_empty() {
                        self.show_home = false;
                    }
                    let before = self.editor.docs.len();
                    let path_cmp = path.clone();
                    if let Some(note) = self.editor.open_remote(
                        String::new(),
                        (THIS_PC.to_string(), String::new()),
                        path,
                        file_name,
                        bytes,
                        stamp,
                    ) {
                        self.set_toast(note);
                    }
                    if let Some(id) = self
                        .editor
                        .docs
                        .iter()
                        .find(|d| d.session_id.is_empty() && d.path == path_cmp)
                        .map(|d| d.id)
                    {
                        if let Some(line) = goto_line {
                            self.editor.goto_line(id, line);
                        } else if self.editor.docs.len() > before {
                            self.restore_position(id);
                        }
                    }
                    self.end_file_open(restoring, "", &path_cmp);
                    if let Some(c) = self.egui_ctx.clone() {
                        c.request_repaint();
                    }
                }
                BgMessage::EditorImageLoaded {
                    session_id,
                    path,
                    file_name,
                    size_bytes,
                    rgba,
                    width,
                    height,
                } => {
                    self.sidebar.sftp.loading = false;
                    let restoring = self.begin_file_open(&session_id, &path);
                    if restoring.is_none() || self.tabs.is_empty() {
                        self.show_home = false;
                    }
                    let (sid, path_cmp) = (session_id.clone(), path.clone());
                    let origin = if session_id.is_empty() {
                        (THIS_PC.to_string(), String::new())
                    } else {
                        self.session_origin(&session_id)
                    };
                    self.editor.open_image(
                        session_id,
                        origin,
                        path,
                        file_name,
                        size_bytes,
                        rgba,
                        width,
                        height,
                    );
                    self.end_file_open(restoring, &sid, &path_cmp);
                    if let Some(c) = self.egui_ctx.clone() {
                        c.request_repaint();
                    }
                }
                BgMessage::MarkdownImage { doc_id, src, result } => {
                    if let (Some(d), Some(ctx)) = (self.editor.doc_mut(doc_id), &self.egui_ctx) {
                        d.markdown_image(ctx, &src, result);
                    }
                }
                BgMessage::EditorViewerLoaded { session_id, path, file_name, total, payload, replace } => {
                    self.sidebar.sftp.loading = false;
                    let Some(ctx) = self.egui_ctx.clone() else { continue };
                    let restoring = self.begin_file_open(&session_id, &path);
                    if restoring.is_none() || self.tabs.is_empty() {
                        self.show_home = false;
                    }
                    use crate::viewers::{Viewer, hex::HexView, media::MediaView, pdf::PdfView};
                    let viewer = match payload {
                        ViewerPayload::Hex(bytes) => Viewer::Hex(HexView::new(bytes, total)),
                        ViewerPayload::Pdf(bytes) => Viewer::Pdf(PdfView::new(bytes, ctx.clone())),
                        ViewerPayload::Media(file, temp) => {
                            let copy = temp.then(|| crate::viewers::TempCopy(file.clone()));
                            Viewer::Media(MediaView::new(file, ctx.clone()), copy)
                        }
                    };
                    let origin = if session_id.is_empty() { (THIS_PC.to_string(), String::new()) } else { self.session_origin(&session_id) };
                    self.editor.open_viewer(session_id.clone(), origin, path.clone(), file_name, total as usize, viewer, replace);
                    self.end_file_open(restoring, &session_id, &path);
                    ctx.request_repaint();
                }
                BgMessage::TransferFinished(id) => {
                    self.transfers.retain(|t| t.id != id);
                }
                BgMessage::SessionTested { ok, message } => {
                    if let Some(ed) = self.session_editor.as_mut() {
                        ed.testing = false;
                        ed.test_result = Some((ok, message));
                    }
                }
                BgMessage::EditorConflict { doc_id, message } => {
                    if let Some(d) = self.editor.doc_mut(doc_id) {
                        d.saving = false;
                        d.poll_inflight = false;
                        d.conflict = Some(message);
                    }
                    self.editor_close_after_save.remove(&doc_id);
                }
                BgMessage::EditorPolled { doc_id } => {
                    if let Some(d) = self.editor.doc_mut(doc_id) {
                        d.poll_inflight = false;
                    }
                }
                BgMessage::EditorLineBase { doc_id, at, base } => {
                    self.editor.set_line_base(doc_id, at, base);
                    if let Some(c) = self.egui_ctx.clone() {
                        self.editor_ensure_line_base(doc_id, &c);
                    }
                }
                BgMessage::EditorSeek { doc_id, at } => {
                    if let Some(c) = self.egui_ctx.clone() {
                        self.editor_move_window(doc_id, WindowMove::Seek(at), &c);
                    }
                }
                BgMessage::EditorFiltered { name, text, capped } => {
                    self.editor.open_filtered(name, text);
                    if capped {
                        self.set_toast("Too many matches — showing the first ones. Use a more specific filter.");
                    }
                }
                BgMessage::EditorFound { doc_id, bytes, stamp, tail_of, win_start, sel } => {
                    self.editor.find.message = None;
                    let dirty = self.editor.doc_mut(doc_id).is_none_or(|d| d.dirty);
                    if !dirty {
                        self.editor.reload(doc_id, bytes.clone(), stamp, tail_of, win_start, false);
                        self.editor.select_bytes(doc_id, &bytes, sel.0, sel.1);
                        if let Some(c) = self.egui_ctx.clone() {
                            self.editor_ensure_line_base(doc_id, &c);
                        }
                        if let Some(d) = self.editor.doc_mut(doc_id) {
                            d.follow = false;
                        }
                    }
                }
                BgMessage::EditorReloaded { doc_id, bytes, stamp, tail_of, win_start, to_end, user } => {
                    if let Some(d) = self.editor.doc_mut(doc_id) {
                        d.poll_inflight = false;
                        if !user && d.dirty {
                            d.conflict = Some("changed outside the editor while you have unsaved edits".into());
                        } else {
                            let (name, follow) = (d.name.clone(), d.follow);
                            self.editor.reload(doc_id, bytes, stamp, tail_of, win_start, to_end);
                            if !user && !follow {
                                self.set_toast(format!("{name} reloaded — it changed outside the editor"));
                            }
                            if let Some(c) = self.egui_ctx.clone() {
                                self.editor_ensure_line_base(doc_id, &c);
                            }
                        }
                    }
                }
                BgMessage::EditorSaved { doc_id, hash, path, stamp, window } => {
                    self.editor.mark_saved(doc_id, hash, stamp, window);
                    if self.editor_close_after_save.remove(&doc_id) {
                        self.editor.close_doc(doc_id);
                    }
                    self.set_toast(format!("Saved {path}"));
                }
                BgMessage::EditorSaveFailed { doc_id, error } => {
                    self.editor_close_after_save.remove(&doc_id);
                    if let Some(d) = self.editor.doc_mut(doc_id) {
                        d.saving = false;
                    }
                    self.set_error_toast(format!("Save failed: {error}"));
                }
                BgMessage::TunnelStarted(info) => {
                    self.set_toast(format!(
                        "Tunnel active: {}:{} -> {}:{}",
                        info.local_bind, info.local_port, info.remote_host, info.remote_port
                    ));
                }
                BgMessage::HostKeyPrompt(pending) => {
                    self.sidebar.sftp.has_focus = false;
                    self.host_key_queue.push_back(pending);
                }
                BgMessage::RemoteSearchFinished {
                    session_id,
                    request_id,
                    query,
                    results,
                } => {
                    if self.sidebar.sftp.bound_session_id.as_deref() == Some(session_id.as_str())
                        && self.sidebar.sftp.remote_search.request_id == request_id
                        && self.sidebar.sftp.remote_search.query.trim() == query.trim()
                    {
                        self.sidebar.sftp.remote_search.searching = false;
                        match results {
                            Ok(hits) => {
                                self.sidebar.sftp.remote_search.error = None;
                                self.sidebar.sftp.remote_search.results = hits;
                            }
                            Err(e) => {
                                self.sidebar.sftp.remote_search.results.clear();
                                self.sidebar.sftp.remote_search.error = Some(e);
                            }
                        }
                    }
                }
                BgMessage::TelemetrySample { session_id, sample } => {
                    self.telemetry.in_flight.remove(&session_id);
                    match sample {
                        Ok(Some(s)) => {
                            self.telemetry.samples.insert(session_id, s);
                        }
                        Ok(None) => {
                            self.telemetry.unsupported.insert(session_id);
                        }
                        Err(_) => {}
                    }
                }
                BgMessage::ReconnectFailed {
                    old_session_id,
                    error,
                } => {
                    self.reconnecting.remove(&old_session_id);
                    let Some(sess) = self.manager.get_session(&old_session_id) else { continue };
                    // The SSH tab already shows the error and retry controls.
                    if sess.ssh_target().is_none() {
                        self.set_error_toast(error.clone());
                    }
                    sess.set_status(ams_core::SessionStatus::Error(error));
                }
            }
        }
    }

    /// Ensures sessions created externally (e.g., via AI MCP tools) automatically appear as GUI tabs,
    /// while skipping sessions currently being opened for a specific split pane.
    fn sync_external_sessions(&mut self) {
        let mut split_bound: Vec<SessionId> = Vec::new();
        for t in &self.tabs {
            t.collect_session_ids(&mut split_bound);
        }

        let live_ids: Vec<SessionId> = self.manager.session_ids();

        for sid in live_ids {
            if !self.known_sessions.contains(&sid)
                && !split_bound.contains(&sid)
                && let Some(sess) = self.manager.get_session(&sid)
                && !matches!(sess.status(), ams_core::SessionStatus::Connecting)
            {
                // Note: if open_local/open_ssh just ran from UI, BgMessage::SessionOpened
                // may arrive momentarily; only auto-attach if age > 150ms so split-pane targets win cleanly.
                if (chrono::Utc::now() - sess.created_at).num_milliseconds() > 150 {
                    self.attach_session_to_ui(sess, None, false);
                }
            }
        }
    }

    fn close_tab(&mut self, tab_idx: usize) {
        if tab_idx >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(tab_idx);
        self.tab_custom_titles.remove(&tab.id);
        self.ssh_restore_panes.retain(|(tid, _), _| *tid != tab.id);
        if self
            .renaming_tab
            .as_ref()
            .is_some_and(|(id, _)| *id == tab.id)
        {
            self.renaming_tab = None;
        }
        let mut sids = Vec::new();
        tab.collect_session_ids(&mut sids);
        let manager = self.manager.clone();
        self.runtime.spawn(async move {
            for sid in sids {
                let _ = manager.close_session(&sid).await;
            }
        });
        if self.tabs.is_empty() {
            self.active_tab_idx = 0;
            self.show_home = true;
        } else if self.active_tab_idx >= self.tabs.len() {
            self.active_tab_idx = self.tabs.len() - 1;
        }
        let active_sid = self.active_session_id();
        self.manager.set_active_session_id(active_sid);
    }

    /// (display name, `user@host:port`) of the session a remote file was opened from.
    fn session_origin(&self, session_id: &str) -> (String, String) {
        use ams_core::SessionKind;
        let Some(s) = self.manager.get_session(session_id) else {
            return ("remote host".to_string(), String::new());
        };
        match &s.kind {
            SessionKind::Ssh { host, port, username, .. } => (s.base_title(), format!("{username}@{host}:{port}")),
            SessionKind::Local { shell: ShellType::Wsl(distro), .. } => (format!("WSL \u{b7} {distro}"), String::new()),
            // The Files panel of the other local shells shows this PC's drives.
            SessionKind::Local { .. } => (THIS_PC.to_string(), String::new()),
        }
    }

    /// Opens a file from this machine in the built-in editor.
    /// Progress card for running transfers (appears only if one takes more than ~0.3 s).
    fn render_transfers(&self, ctx: &egui::Context, theme: &AppTheme) {
        use std::sync::atomic::Ordering;
        let visible: Vec<&Transfer> = self
            .transfers
            .iter()
            .filter(|t| t.started.elapsed() > Duration::from_millis(300))
            .take(3)
            .collect();
        if visible.is_empty() {
            return;
        }
        let mb = |b: u64| b as f64 / 1048576.0;
        egui::Area::new(egui::Id::NULL.with("ams_transfers"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -72.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme.bg_surface)
                    .stroke(Stroke::new(1.0, theme.border))
                    .corner_radius(CornerRadius::same(13))
                    .inner_margin(egui::Margin::symmetric(14, 11))
                    .shadow(egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(80),
                    })
                    .show(ui, |ui| {
                        ui.set_width(300.0);
                        for (i, t) in visible.iter().enumerate() {
                            if i > 0 {
                                ui.add_space(8.0);
                            }
                            let done = t.done.load(Ordering::Relaxed);
                            let total = t.total.load(Ordering::Relaxed);
                            let cancelling = t.cancel.load(Ordering::Relaxed);
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let (x_rect, x_resp) = ui.allocate_exact_size(
                                            Vec2::splat(16.0),
                                            if cancelling {
                                                egui::Sense::hover()
                                            } else {
                                                egui::Sense::click()
                                            },
                                        );
                                        if x_resp.hovered() && !cancelling {
                                            ui.ctx()
                                                .set_cursor_icon(egui::CursorIcon::PointingHand);
                                            ui.painter().rect_filled(
                                                x_rect,
                                                CornerRadius::same(4),
                                                theme.bg_hover,
                                            );
                                        }
                                        self.atlas.paint_colored(
                                            ui.painter(),
                                            PixelIcon::Close,
                                            x_rect.shrink(3.0),
                                            if cancelling {
                                                theme.fg_muted
                                            } else if x_resp.hovered() {
                                                theme.status_err
                                            } else {
                                                theme.fg_muted
                                            },
                                        );
                                        if x_resp
                                            .on_hover_text(if cancelling {
                                                "Cancelling…"
                                            } else {
                                                "Cancel transfer"
                                            })
                                            .clicked()
                                            && !cancelling
                                        {
                                            t.cancel.store(true, Ordering::Relaxed);
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&t.label)
                                                            .size(12.0)
                                                            .color(theme.fg_primary),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    },
                                );
                            });
                            ui.add_space(4.0);
                            let (frac, detail) = if cancelling {
                                (
                                    if total > 0 {
                                        (done as f32 / total as f32).clamp(0.0, 1.0)
                                    } else {
                                        0.0
                                    },
                                    "Cancelling…".to_string(),
                                )
                            } else if total > 0 {
                                let secs = t.started.elapsed().as_secs_f64().max(0.001);
                                let speed = mb(done) / secs;
                                let eta = if done > 0 && done < total && secs >= 0.3 {
                                    let rate = done as f64 / secs;
                                    if rate > 1.0 {
                                        let rem_secs = ((total - done) as f64 / rate).round() as u64;
                                        format!("  ·  ETA {}", format_eta(rem_secs))
                                    } else {
                                        String::new()
                                    }
                                } else {
                                    String::new()
                                };
                                (
                                    (done as f32 / total as f32).clamp(0.0, 1.0),
                                    format!(
                                        "{:.1} / {:.1} MB  ·  {:.1} MB/s{eta}",
                                        mb(done),
                                        mb(total),
                                        speed
                                    ),
                                )
                            } else {
                                (0.0, "Working…".to_string())
                            };
                            let bar_h = 6.0;
                            let (rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), bar_h),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(3),
                                theme.bg_rail,
                            );
                            if total > 0 {
                                let mut fill = rect;
                                fill.set_width(rect.width() * frac.max(0.02));
                                ui.painter().rect_filled(fill, CornerRadius::same(3), theme.accent);
                            } else {
                                // Indeterminate: a block sliding across the track.
                                // Eased back-and-forth sweep, repainted every frame so it glides.
                                let phase = ui.input(|i| i.time) as f32 * 1.6;
                                let t01 = 0.5 - 0.5 * phase.cos();
                                let t01 = t01 * t01 * (3.0 - 2.0 * t01);
                                ui.ctx().request_repaint_after(Duration::from_millis(16));
                                let w = rect.width() * 0.28;
                                let x = rect.left() + (rect.width() - w) * t01;
                                let block = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(w, bar_h));
                                ui.painter().rect_filled(block, CornerRadius::same(3), theme.accent);
                            }
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(detail)
                                    .size(10.5)
                                    .color(theme.fg_muted),
                            );
                        }
                    });
            });
    }

    fn begin_transfer(
        &mut self,
        label: String,
    ) -> (u64, ams_core::Progress, ams_core::Progress, ams_core::CancelFlag) {
        let id = self.next_transfer_id;
        self.next_transfer_id += 1;
        let done: ams_core::Progress = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let total: ams_core::Progress = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let cancel: ams_core::CancelFlag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.transfers.push(Transfer {
            id,
            label,
            done: done.clone(),
            total: total.clone(),
            cancel: cancel.clone(),
            started: Instant::now(),
        });
        (id, done, total, cancel)
    }

    /// Saves a document; unless `force`, refuses (with a banner) if the file changed since we read it.
    /// Lays out the workspace columns in the user's order and draws the islands, drop slots and
    /// dividers. Returns the terminal column and (in side-by-side mode) the editor column.
    fn layout_columns(
        &mut self,
        ui: &mut egui::Ui,
        body: Rect,
        theme: &AppTheme,
        settings: &ams_core::AppSettings,
        split_mode: bool,
        actions: &mut Vec<AppAction>,
    ) -> (Rect, Option<Rect>) {
        use crate::columns::{SegIn, place};
        let gap_px = crate::columns::gap();
        use ams_core::LayoutPane as P;
        enum Seg {
            Slot,
            Collapse,
            Pane(P),
        }
        const SLIDE: f32 = 0.18;
        let ctx = ui.ctx().clone();
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let order = settings.pane_order();
        let dragged = self.island_drag.as_ref().map(|d| d.kind);
        let dragged_pane = dragged.map(IslandKind::pane);
        let drag_w = self.island_drag.as_ref().map(|d| d.width).unwrap_or(0.0);
        let (sessions_on, files_on) = (self.sidebar_visible, self.sftp_visible);
        let is_present = |p: P| match p {
            P::Sessions => sessions_on,
            P::Files => files_on,
            P::Terminal => true,
            P::Editor => split_mode,
        };
        let disp: Vec<P> = order
            .iter()
            .copied()
            .filter(|p| is_present(*p) && Some(*p) != dragged_pane)
            .collect();
        // Where would a dropped column land? Count the columns whose centre is left of the pointer.
        let target_gap = match (dragged, pointer) {
            (Some(_), Some(ptr)) => disp
                .iter()
                .filter(|p| {
                    self.col_rects
                        .iter()
                        .find(|(q, _)| q == *p)
                        .is_some_and(|(_, r)| r.center().x < ptr.x)
                })
                .count(),
            _ => 0,
        };
        // How "open" each pickable column is: 0 while held, growing back to 1 once dropped.
        let open = |kind: IslandKind| {
            ctx.animate_value_with_time(
                egui::Id::NULL.with(("ams_col_open", kind.idx())),
                if dragged == Some(kind) { 0.0 } else { 1.0 },
                SLIDE,
            )
        };
        let ratio = self.editor_split_ratio.clamp(0.2, 0.8);
        let mut items: Vec<(Seg, P, f32, SegIn)> = Vec::new();
        let slot = |k: usize| {
            let g = ctx.animate_value_with_time(
                egui::Id::NULL.with(("ams_col_slot", k)),
                if dragged.is_some() && k == target_gap { 1.0 } else { 0.0 },
                SLIDE,
            );
            (g * drag_w >= 1.0)
                .then_some((Seg::Slot, P::Terminal, g, SegIn { fixed: Some(g * drag_w), weight: 0.0, gap: g * gap_px }))
        };
        let mut k = 0;
        for &p in &order {
            if !is_present(p) {
                continue;
            }
            let kind = IslandKind::of_pane(p);
            if kind.is_some() && kind == dragged {
                let f = open(kind.unwrap());
                let w = f * self.island_w[kind.unwrap().idx()];
                if w >= 1.0 {
                    items.push((Seg::Collapse, p, f, SegIn { fixed: Some(w), weight: 0.0, gap: f * gap_px }));
                }
                continue;
            }
            items.extend(slot(k));
            k += 1;
            match p {
                P::Terminal => items.push((Seg::Pane(p), p, 1.0, SegIn { fixed: None, weight: ratio, gap: gap_px })),
                P::Editor => {
                    let f = open(IslandKind::Editor);
                    items.push((Seg::Pane(p), p, f, SegIn { fixed: None, weight: (1.0 - ratio) * f, gap: f * gap_px }));
                }
                P::Sessions | P::Files => {
                    let kind = IslandKind::of_pane(p).unwrap();
                    let f = open(kind);
                    let w = f * self.island_w[kind.idx()];
                    if w >= 1.0 {
                        items.push((Seg::Pane(p), p, f, SegIn { fixed: Some(w), weight: 0.0, gap: f * gap_px }));
                    }
                }
            }
        }
        items.extend(slot(k));
        let rects = place(body, &items.iter().map(|i| i.3).collect::<Vec<_>>());

        let mut main_rect = body;
        let mut editor_rect = None;
        let mut drag_begin: Option<IslandKind> = None;
        let mut settled: Vec<(P, Rect)> = Vec::new();
        let active_sid = self.active_session_id();
        for ((seg, pane, f, _), rect) in items.iter().zip(&rects) {
            let rect = *rect;
            match seg {
                Seg::Slot => {
                    ui.painter().rect_filled(rect, CornerRadius::same(16), with_alpha(theme.accent, 0.10));
                    ui.painter().rect_stroke(
                        rect.shrink(1.0),
                        CornerRadius::same(16),
                        Stroke::new(1.5, with_alpha(theme.accent, 0.55)),
                        egui::StrokeKind::Inside,
                    );
                }
                Seg::Collapse => {
                    ui.painter().rect_filled(rect, CornerRadius::same(16), theme.bg_panel);
                }
                Seg::Pane(P::Terminal) => {
                    main_rect = rect;
                    settled.push((*pane, rect));
                }
                Seg::Pane(P::Editor) => {
                    if *f >= 0.999 {
                        editor_rect = Some(rect);
                        settled.push((*pane, rect));
                        if self.island_drag.is_none() {
                            self.island_w[IslandKind::Editor.idx()] = rect.width();
                        }
                    } else {
                        ui.painter().rect_filled(rect, CornerRadius::same(16), theme.bg_panel);
                    }
                }
                Seg::Pane(p) => {
                    let kind = IslandKind::of_pane(*p).unwrap();
                    if *f < 0.999 {
                        // Settling after a drop: an island-coloured slot that grows into place.
                        ui.painter().rect_filled(rect, CornerRadius::same(16), theme.bg_panel);
                        continue;
                    }
                    settled.push((*pane, rect));
                    let frame = island_frame(theme);
                    let m = frame.total_margin().sum();
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                        frame.show(ui, |ui| {
                            ui.set_width((rect.width() - m.x).max(0.0));
                            ui.set_height((rect.height() - m.y).max(0.0));
                            let grab_id = match kind {
                                IslandKind::Sidebar => "ams_grab_sidebar",
                                _ => "ams_grab_files",
                            };
                            if island_grab(ui, rect, grab_id, theme) {
                                drag_begin = Some(kind);
                            }
                            match kind {
                                IslandKind::Sidebar => render_sidebar_drawer(
                                    ui,
                                    &self.atlas,
                                    &mut self.sidebar,
                                    &self.manager,
                                    &self.shells,
                                    active_sid.as_deref(),
                                    self.agent_port,
                                    theme,
                                    actions,
                                ),
                                _ => render_sftp_island(
                                    ui,
                                    &self.atlas,
                                    &mut self.sidebar,
                                    &self.manager,
                                    active_sid.as_deref(),
                                    theme,
                                    actions,
                                ),
                            }
                        });
                        ui.painter().line_segment(
                            [
                                Pos2::new(rect.left() + 18.0, rect.top() + 0.5),
                                Pos2::new(rect.right() - 18.0, rect.top() + 0.5),
                            ],
                            Stroke::new(
                                1.0,
                                Color32::from_white_alpha(if theme.is_dark_ui { 22 } else { 140 }),
                            ),
                        );
                    });
                }
            }
        }

        // Dividers between neighbouring settled columns.
        if dragged.is_none() {
            for i in 0..items.len().saturating_sub(1) {
                let (Seg::Pane(a), Seg::Pane(b)) = (&items[i].0, &items[i + 1].0) else { continue };
                if items[i].2 < 0.999 || items[i + 1].2 < 0.999 {
                    continue;
                }
                let handle = Rect::from_min_max(
                    Pos2::new(rects[i].right(), body.top()),
                    Pos2::new(rects[i + 1].left(), body.bottom()),
                );
                if handle.width() < 2.0 {
                    continue;
                }
                let resp = ui.interact(handle, egui::Id::NULL.with(("ams_col_div", i)), egui::Sense::drag());
                if resp.hovered() || resp.dragged() {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    ui.painter().rect_filled(
                        Rect::from_center_size(handle.center(), Vec2::new(3.0, 48.0)),
                        CornerRadius::same(2),
                        theme.accent.gamma_multiply(0.8),
                    );
                }
                let dx = resp.drag_delta().x;
                if resp.dragged() && dx != 0.0 {
                    let limits = |p: P| match p {
                        P::Sessions => Some((0usize, 240.0, 520.0)),
                        P::Files => Some((1usize, crate::tiling::MIN_FILES_WIDTH, 900.0)),
                        _ => None,
                    };
                    if let Some((idx, lo, hi)) = limits(*a) {
                        self.island_w[idx] = (self.island_w[idx] + dx).clamp(lo, hi);
                    } else if let Some((idx, lo, hi)) = limits(*b) {
                        self.island_w[idx] = (self.island_w[idx] - dx).clamp(lo, hi);
                    } else {
                        let total = (rects[i].width() + rects[i + 1].width()).max(1.0);
                        let sign = if *a == P::Terminal { 1.0 } else { -1.0 };
                        self.editor_split_ratio = (ratio + sign * dx / total).clamp(0.2, 0.8);
                    }
                }
            }
        }
        if dragged.is_none() {
            self.col_rects = settled;
        } else {
            // Keep the old positions while dragging so the drop slot doesn't flicker; refresh the
            // columns that are still on screen.
            for (p, r) in settled {
                if let Some(e) = self.col_rects.iter_mut().find(|(q, _)| *q == p) {
                    e.1 = r;
                }
            }
        }

        if let Some(k) = drag_begin {
            self.island_drag = Some(IslandDrag { kind: k, width: self.island_w[k.idx()] });
        }
        if let Some(kind) = self.island_drag.as_ref().map(|d| d.kind) {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            // The picked-up column follows the pointer as a floating card.
            if let Some(p) = pointer {
                let w = drag_w.clamp(220.0, 360.0);
                egui::Area::new(egui::Id::NULL.with("ams_island_ghost"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(Pos2::new(p.x - w * 0.5, p.y - 22.0))
                    .interactable(false)
                    .show(&ctx, |ui| {
                        egui::Frame::new()
                            .fill(with_alpha(theme.bg_panel, 0.92))
                            .stroke(Stroke::new(1.5, theme.accent))
                            .corner_radius(CornerRadius::same(16))
                            .inner_margin(egui::Margin::symmetric(16, 14))
                            .shadow(egui::Shadow {
                                offset: [0, 14],
                                blur: 34,
                                spread: 2,
                                color: Color32::from_black_alpha(130),
                            })
                            .show(ui, |ui| {
                                ui.set_width(w - 32.0);
                                ui.set_min_height(150.0);
                                ui.label(egui::RichText::new(kind.title()).size(15.0).color(theme.fg_primary));
                                ui.add_space(10.0);
                                for i in 0..5 {
                                    let (r, _) = ui.allocate_exact_size(
                                        Vec2::new((w - 32.0) * (1.0 - 0.14 * (i % 3) as f32), 8.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(r, CornerRadius::same(4), with_alpha(theme.fg_muted, 0.22));
                                    ui.add_space(8.0);
                                }
                            });
                    });
            }
            let cancelled = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            let released = ctx.input(|i| !i.pointer.any_down());
            if cancelled || released {
                self.island_drag = None;
                if !cancelled {
                    // Land in the slot that was open: the column grows into place there.
                    let me = kind.pane();
                    let mut next: Vec<P> = order.iter().copied().filter(|q| *q != me).collect();
                    let at = if target_gap < disp.len() {
                        next.iter().position(|q| *q == disp[target_gap]).unwrap_or(next.len())
                    } else {
                        disp.last()
                            .and_then(|l| next.iter().position(|q| q == l))
                            .map_or(next.len(), |i| i + 1)
                    };
                    next.insert(at, me);
                    self.manager.update_settings(|s| s.layout = next);
                }
            }
            ctx.request_repaint();
        }
        (main_rect, editor_rect)
    }

    fn editor_save(&mut self, doc_id: u64, force: bool, ctx: &egui::Context) {
        let settings = self.manager.settings();
        let Some(doc) = self.editor.doc_mut(doc_id) else { return };
        if doc.read_only || doc.saving || !doc.dirty {
            return;
        }
        let mut rule = settings.editor_rule_for(&doc.name);
        // The window is a slice of a bigger file: never invent a final newline for it.
        let windowed = doc.tail_of.is_some();
        if windowed {
            rule.final_newline = false;
        }
        let (bytes, hash) = match prepare_save(doc, &rule) {
            Ok(v) => v,
            Err(e) => {
                self.set_error_toast(format!("Not saved: {e}"));
                return;
            }
        };
        let (sid, path, known) = (doc.session_id.clone(), doc.path.clone(), doc.stamp);
        let slice = windowed.then_some((doc.win_start, doc.size_bytes as u64));
        let sftp = if sid.is_empty() {
            None
        } else {
            match self.manager.get_session(&sid).and_then(|s| s.sftp()) {
                Some(f) => Some(f),
                None => {
                    self.set_error_toast("Save failed: the SSH session is closed".to_string());
                    return;
                }
            }
        };
        if let Some(d) = self.editor.doc_mut(doc_id) {
            d.saving = true;
        }
        // Slow saves (big files, slow links) show a "Saving…" card with a moving bar.
        let (tid, _, _, _) = self.begin_transfer(format!("Saving {path}"));
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        self.runtime.spawn(async move {
            if !force
                && let Some(known) = known
                && let Some(now) = fetch_stamp(sftp.as_ref(), &path).await
                && now != known
            {
                let _ = tx.send(BgMessage::EditorConflict {
                    doc_id,
                    message: "changed on the server since you opened it".into(),
                });
                let _ = tx.send(BgMessage::TransferFinished(tid));
                ctx2.request_repaint();
                return;
            }
            let written: Result<Option<u64>, String> = match (&sftp, slice) {
                (Some(f), Some((start, old_len))) => f
                    .splice_range(&path, start, old_len, &bytes)
                    .await
                    .map(Some)
                    .map_err(|e| e.to_string()),
                (None, Some((start, old_len))) => splice_local(&path, start, old_len, &bytes)
                    .await
                    .map(Some)
                    .map_err(|e| e.to_string()),
                (Some(f), None) => f.write_file(&path, &bytes).await.map(|_| None).map_err(|e| e.to_string()),
                (None, None) => tokio::fs::write(&path, &bytes).await.map(|_| None).map_err(|e| e.to_string()),
            };
            match written {
                Ok(new_total) => {
                    let stamp = fetch_stamp(sftp.as_ref(), &path).await;
                    let window = new_total.map(|t| (bytes.len() as u64, t));
                    let _ = tx.send(BgMessage::EditorSaved { doc_id, hash, path, stamp, window });
                }
                Err(error) => {
                    let _ = tx.send(BgMessage::EditorSaveFailed { doc_id, error });
                }
            }
            let _ = tx.send(BgMessage::TransferFinished(tid));
            ctx2.request_repaint();
        });
    }

    /// A window opened in the middle of a huge file only has an estimated line number. Count the
    /// newlines before it in the background (from the nearest known point) to make it exact.
    fn editor_ensure_line_base(&mut self, doc_id: u64, ctx: &egui::Context) {
        let Some(d) = self.editor.doc_mut(doc_id) else { return };
        if d.tail_of.is_none() || d.line_exact {
            return;
        }
        let (start, (from, line)) = (d.win_start, d.nearest_mark(d.win_start));
        let (sid, path) = (d.session_id.clone(), d.path.clone());
        let sftp = if sid.is_empty() {
            None
        } else {
            match self.manager.get_session(&sid).and_then(|s| s.sftp()) {
                Some(f) => Some(f),
                None => return,
            }
        };
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        self.runtime.spawn(async move {
            let mut count = 0u64;
            let mut at = from;
            while at < start {
                let len = ((start - at) as usize).min(crate::filesearch::CHUNK as usize);
                let chunk = match &sftp {
                    Some(f) => f.read_range(&path, at, len, None).await.ok(),
                    None => {
                        use tokio::io::{AsyncReadExt, AsyncSeekExt};
                        async {
                            let mut file = tokio::fs::File::open(&path).await.ok()?;
                            file.seek(std::io::SeekFrom::Start(at)).await.ok()?;
                            let mut buf = Vec::new();
                            file.take(len as u64).read_to_end(&mut buf).await.ok()?;
                            Some(buf)
                        }
                        .await
                    }
                };
                let Some(chunk) = chunk.filter(|c| !c.is_empty()) else { return };
                count += memchr::memchr_iter(b'\n', &chunk).count() as u64;
                at += chunk.len() as u64;
            }
            let _ = tx.send(BgMessage::EditorLineBase { doc_id, at: start, base: line + count });
            ctx2.request_repaint();
        });
    }

    /// Searches all of a huge file for `query`, then opens the window around the hit.
    /// Opens a read-only tab with every line of the file that contains `query`.
    fn editor_filter_file(&mut self, doc_id: u64, query: String, case_sensitive: bool, ctx: &egui::Context) {
        let Some(doc) = self.editor.doc_mut(doc_id) else { return };
        if query.is_empty() {
            return;
        }
        const CAP: usize = 20_000;
        let name = format!("{query} — {}", doc.name);
        if doc.tail_of.is_none() {
            // Small file: it is all in memory already.
            let mut f = crate::filesearch::LineFilter::new(&query, !case_sensitive, CAP);
            f.push(doc.content.as_bytes());
            f.finish();
            let (text, capped) = (f.render(), f.capped);
            let n = f.hits.len();
            if n == 0 {
                self.set_toast(format!("No lines contain “{query}”"));
                return;
            }
            self.editor.open_filtered(format!("{name} ({n})"), text);
            if capped {
                self.set_toast("Too many matches — showing the first ones");
            }
            return;
        }
        let (sid, path) = (doc.session_id.clone(), doc.path.clone());
        let sftp = if sid.is_empty() {
            None
        } else {
            match self.manager.get_session(&sid).and_then(|s| s.sftp()) {
                Some(f) => Some(f),
                None => {
                    self.set_error_toast("Filter failed: the SSH session is closed".to_string());
                    return;
                }
            }
        };
        let (tid, done, total, cancel) = self.begin_transfer(format!("Filtering {path}"));
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        self.runtime.spawn(async move {
            use std::sync::atomic::Ordering;
            let result: Result<(String, usize, bool), String> = async {
                let size = match &sftp {
                    Some(f) => f.stat(&path).await.map_err(|e| e.to_string())?.size,
                    None => tokio::fs::metadata(&path).await.map_err(|e| e.to_string())?.len(),
                };
                total.store(size, Ordering::Relaxed);
                let mut filter = crate::filesearch::LineFilter::new(&query, !case_sensitive, CAP);
                let mut off = 0u64;
                while off < size && !filter.capped {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(ams_core::CANCELLED_MSG.to_string());
                    }
                    let len = crate::filesearch::CHUNK.min(size - off) as usize;
                    let chunk = match &sftp {
                        Some(f) => f.read_range(&path, off, len, None).await.map_err(|e| e.to_string())?,
                        None => {
                            use tokio::io::{AsyncReadExt, AsyncSeekExt};
                            let mut file = tokio::fs::File::open(&path).await.map_err(|e| e.to_string())?;
                            file.seek(std::io::SeekFrom::Start(off)).await.map_err(|e| e.to_string())?;
                            let mut buf = Vec::new();
                            file.take(len as u64).read_to_end(&mut buf).await.map_err(|e| e.to_string())?;
                            buf
                        }
                    };
                    if chunk.is_empty() {
                        break;
                    }
                    off += chunk.len() as u64;
                    filter.push(&chunk);
                    done.store(off.min(size), Ordering::Relaxed);
                }
                filter.finish();
                Ok((filter.render(), filter.hits.len(), filter.capped))
            }
            .await;
            let _ = tx.send(BgMessage::TransferFinished(tid));
            let _ = tx.send(match result {
                Ok((_, 0, _)) => BgMessage::InfoToast(format!("No lines contain “{query}”")),
                Ok((text, n, capped)) => BgMessage::EditorFiltered { name: format!("{name} ({n}{})", if capped { "+" } else { "" }), text, capped },
                Err(e) if e == ams_core::CANCELLED_MSG => BgMessage::InfoToast("Filter cancelled".to_string()),
                Err(e) => BgMessage::ErrorToast(format!("Filter failed: {e}")),
            });
            ctx2.request_repaint();
        });
    }

    /// Jumps to a time in a log (`17/12/2026 06:55`, or `06:55` on the day the file is on).
    fn editor_seek_time(&mut self, doc_id: u64, text: String, ctx: &egui::Context) {
        let Some(doc) = self.editor.doc_mut(doc_id) else { return };
        let day = crate::logtime::first_time(doc.content.as_bytes()).map(|t| t.date());
        let Some(target) = crate::logtime::parse_target(&text, day) else {
            self.set_error_toast("Type a line number, or a time like 06:55 or 17/12/2026 06:55:30");
            return;
        };
        if doc.tail_of.is_none() {
            // Whole file in memory: find the line and select it.
            if !self.editor.goto_time(doc_id, target) {
                self.set_toast("Nothing at or after that time in this file");
            }
            return;
        }
        if doc.dirty {
            self.set_toast("Save your changes first to jump to another part of the file");
            return;
        }
        let (sid, path) = (doc.session_id.clone(), doc.path.clone());
        let total = doc.tail_of.unwrap_or(0);
        let sftp = if sid.is_empty() {
            None
        } else {
            match self.manager.get_session(&sid).and_then(|s| s.sftp()) {
                Some(f) => Some(f),
                None => {
                    self.set_error_toast("The SSH session is closed".to_string());
                    return;
                }
            }
        };
        self.set_toast("Looking for that time…");
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        self.runtime.spawn(async move {
            // Each probe is a small read; a 100 MB file takes about a dozen of them.
            let reader = |at: u64, len: usize| {
                let (sftp, path) = (sftp.clone(), path.clone());
                async move {
                    match &sftp {
                        Some(f) => f.read_range(&path, at, len, None).await.unwrap_or_default(),
                        None => {
                            use tokio::io::{AsyncReadExt, AsyncSeekExt};
                            let Ok(mut file) = tokio::fs::File::open(&path).await else { return Vec::new() };
                            if file.seek(std::io::SeekFrom::Start(at)).await.is_err() {
                                return Vec::new();
                            }
                            let mut buf = Vec::new();
                            let _ = file.take(len as u64).read_to_end(&mut buf).await;
                            buf
                        }
                    }
                }
            };
            let _ = tx.send(match crate::logtime::seek_time(total, target, reader).await {
                Some(at) => BgMessage::EditorSeek { doc_id, at },
                None => BgMessage::ErrorToast("Could not find that time".to_string()),
            });
            ctx2.request_repaint();
        });
    }

    fn editor_find_file(
        &mut self,
        doc_id: u64,
        query: String,
        case_sensitive: bool,
        forward: bool,
        from: u64,
        ctx: &egui::Context,
    ) {
        let Some(doc) = self.editor.doc_mut(doc_id) else { return };
        if doc.dirty || query.is_empty() {
            return;
        }
        let (sid, path) = (doc.session_id.clone(), doc.path.clone());
        let sftp = if sid.is_empty() {
            None
        } else {
            match self.manager.get_session(&sid).and_then(|s| s.sftp()) {
                Some(f) => Some(f),
                None => {
                    self.set_error_toast("Search failed: the SSH session is closed".to_string());
                    return;
                }
            }
        };
        let (tid, done, total, cancel) = self.begin_transfer(format!("Searching {path}"));
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        self.runtime.spawn(async move {
            use std::sync::atomic::Ordering;
            let result: Result<Option<u64>, String> = async {
                let size = match &sftp {
                    Some(f) => f.stat(&path).await.map_err(|e| e.to_string())?.size,
                    None => tokio::fs::metadata(&path).await.map_err(|e| e.to_string())?.len(),
                };
                total.store(size, Ordering::Relaxed);
                let needle = if case_sensitive { query.clone() } else { query.to_ascii_lowercase() }.into_bytes();
                let n = needle.len() as u64;
                let mut scanned = 0u64;
                for (a, b) in crate::filesearch::plan(size, from, n, forward, crate::filesearch::CHUNK) {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(ams_core::CANCELLED_MSG.to_string());
                    }
                    let len = (b - a) as usize;
                    let chunk = match &sftp {
                        Some(f) => f.read_range(&path, a, len, None).await.map_err(|e| e.to_string())?,
                        None => {
                            use tokio::io::{AsyncReadExt, AsyncSeekExt};
                            let mut file = tokio::fs::File::open(&path).await.map_err(|e| e.to_string())?;
                            file.seek(std::io::SeekFrom::Start(a)).await.map_err(|e| e.to_string())?;
                            let mut buf = Vec::new();
                            file.take(len as u64).read_to_end(&mut buf).await.map_err(|e| e.to_string())?;
                            buf
                        }
                    };
                    if let Some(p) = crate::filesearch::find_bytes(&chunk, &needle, !case_sensitive, forward) {
                        return Ok(Some(a + p as u64));
                    }
                    scanned += b - a;
                    done.store(scanned.min(size), Ordering::Relaxed);
                }
                Ok(None)
            }
            .await;
            match result {
                Ok(Some(at)) => {
                    // Open the window around the hit, a little above it so there's context.
                    match fetch_for_editor(sftp.as_ref(), &path, None, None, Some(at.saturating_sub(16 * 1024))).await {
                        Ok(f) if f.tail_of.is_some() => {
                            let rel = (at - f.win_start.min(at)) as usize;
                            let _ = tx.send(BgMessage::EditorFound {
                                doc_id,
                                sel: (rel, rel + query.len()),
                                bytes: f.bytes,
                                stamp: f.stamp,
                                tail_of: f.tail_of,
                                win_start: f.win_start,
                            });
                        }
                        Ok(_) => {}
                        Err(e) => {
                            let _ = tx.send(BgMessage::ErrorToast(format!("Search failed: {e}")));
                        }
                    }
                }
                Ok(None) => {
                    let _ = tx.send(BgMessage::InfoToast(format!("\"{query}\" is not in the file")));
                }
                Err(e) if e == ams_core::CANCELLED_MSG => {
                    let _ = tx.send(BgMessage::InfoToast("Search cancelled".to_string()));
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::ErrorToast(format!("Search failed: {e}")));
                }
            }
            let _ = tx.send(BgMessage::TransferFinished(tid));
            ctx2.request_repaint();
        });
    }

    /// Re-reads a document from its origin. `user=true` replaces unsaved edits.
    fn editor_reload(&mut self, doc_id: u64, ctx: &egui::Context) {
        if let Some(d) = self.editor.doc_mut(doc_id) {
            d.clear_chunk_cache();
        }
        // A windowed file reloads the window you're looking at.
        let start = self.editor.docs.iter().find(|d| d.id == doc_id).and_then(|d| {
            d.tail_of.map(|_| d.win_start)
        });
        self.editor_fetch(doc_id, true, ctx, start, false);
    }

    /// Moves the visible window of a huge file.
    fn editor_move_window(&mut self, doc_id: u64, mv: WindowMove, ctx: &egui::Context) {
        let step = WINDOW_BYTES as u64;
        let cached = {
            let Some(d) = self.editor.doc_mut(doc_id) else { return };
            let Some(total) = d.tail_of else { return };
            if d.dirty {
                return;
            }
            d.cache_current_window();
            if mv != WindowMove::End {
                d.follow = false;
            }
            d.find_cached_chunk(mv, step).map(|c| (c, total))
        };
        if let Some((c, total)) = cached {
            if let Some(d) = self.editor.doc_mut(doc_id) {
                d.poll_inflight = false;
            }
            let to_end = matches!(mv, WindowMove::Earlier | WindowMove::End);
            self.editor.reload(doc_id, c.bytes, c.stamp, Some(total), c.win_start, to_end);
            self.editor_ensure_line_base(doc_id, ctx);
            ctx.request_repaint();
            return;
        }
        let Some(d) = self.editor.doc_mut(doc_id) else { return };
        let cur = d.win_start;
        let (start, to_end) = match mv {
            WindowMove::Start => (Some(0), false),
            WindowMove::Earlier => (Some(cur.saturating_sub(step)), true),
            // Windows are line-aligned, so the next one begins exactly where this one ends.
            WindowMove::Later => (Some(cur + d.size_bytes as u64), false),
            WindowMove::End => (None, true),
            WindowMove::Seek(at) => (Some(at), false),
        };
        self.editor_fetch(doc_id, true, ctx, start, to_end);
    }

    fn editor_fetch(
        &mut self,
        doc_id: u64,
        user: bool,
        ctx: &egui::Context,
        start: Option<u64>,
        to_end: bool,
    ) {
        let Some(doc) = self.editor.doc_mut(doc_id) else { return };
        let (sid, path) = (doc.session_id.clone(), doc.path.clone());
        doc.poll_inflight = true;
        let sftp = if sid.is_empty() {
            None
        } else {
            match self.manager.get_session(&sid).and_then(|s| s.sftp()) {
                Some(f) => Some(f),
                None => {
                    if let Some(d) = self.editor.doc_mut(doc_id) {
                        d.poll_inflight = false;
                    }
                    if user {
                        self.set_error_toast("Reload failed: the SSH session is closed".to_string());
                    }
                    return;
                }
            }
        };
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        let progress = user.then(|| self.begin_transfer(format!("Reloading {path}")));
        let (tid, done, total) = match progress {
            Some((id, d, t, _)) => (Some(id), Some(d), Some(t)),
            None => (None, None, None),
        };
        self.runtime.spawn(async move {
            match fetch_for_editor(sftp.as_ref(), &path, done, total, start).await {
                Ok(f) => {
                    let _ = tx.send(BgMessage::EditorReloaded {
                        doc_id,
                        bytes: f.bytes,
                        stamp: f.stamp,
                        tail_of: f.tail_of,
                        win_start: f.win_start,
                        to_end,
                        user,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::EditorPolled { doc_id });
                    if user {
                        let _ = tx.send(BgMessage::ErrorToast(format!("Reload failed: {e}")));
                    }
                }
            }
            if let Some(id) = tid {
                let _ = tx.send(BgMessage::TransferFinished(id));
            }
            ctx2.request_repaint();
        });
    }

    /// Follow mode: every ~1.5 s check followed files and reload the ones that changed.
    fn editor_poll_follow(&mut self, ctx: &egui::Context) {
        let interval = Duration::from_millis(1500);
        // Files that aren't being followed are checked every few seconds while they are on screen,
        // so a change made elsewhere shows up (or raises the conflict banner) without a manual reload.
        let watch_every = Duration::from_secs(4);
        let mut any = false;
        let mut due: Vec<(u64, Option<(u64, u64)>, bool)> = Vec::new();
        let (visible, active) = (self.editor.visible, self.editor.active);
        for (idx, d) in self.editor.docs.iter_mut().enumerate() {
            let every = if d.follow {
                interval
            } else if visible && idx == active && d.tail_of.is_none() && !d.saving && d.conflict.is_none() && d.stamp.is_some() {
                watch_every
            } else {
                continue;
            };
            any = true;
            if d.poll_inflight || d.last_poll.is_some_and(|t| t.elapsed() < every) {
                continue;
            }
            d.last_poll = Some(std::time::Instant::now());
            due.push((d.id, d.stamp, d.follow));
        }
        if any {
            ctx.request_repaint_after(watch_every.min(interval));
        }
        for (doc_id, known, follow) in due {
            let Some(doc) = self.editor.doc_mut(doc_id) else { continue };
            let (sid, path) = (doc.session_id.clone(), doc.path.clone());
            doc.poll_inflight = true;
            let sftp = if sid.is_empty() {
                None
            } else {
                match self.manager.get_session(&sid).and_then(|s| s.sftp()) {
                    Some(f) => Some(f),
                    None => {
                        if let Some(d) = self.editor.doc_mut(doc_id) {
                            d.poll_inflight = false;
                            d.follow = false;
                        }
                        continue;
                    }
                }
            };
            let tx = self.bg_tx.clone();
            let ctx2 = ctx.clone();
            self.runtime.spawn(async move {
                let now = fetch_stamp(sftp.as_ref(), &path).await;
                if now.is_none() || now == known {
                    let _ = tx.send(BgMessage::EditorPolled { doc_id });
                    return;
                }
                match fetch_for_editor(sftp.as_ref(), &path, None, None, None).await {
                    Ok(f) => {
                        let _ = tx.send(BgMessage::EditorReloaded {
                            doc_id,
                            bytes: f.bytes,
                            stamp: f.stamp,
                            tail_of: f.tail_of,
                            win_start: f.win_start,
                            to_end: follow,
                            user: false,
                        });
                    }
                    Err(_) => {
                        let _ = tx.send(BgMessage::EditorPolled { doc_id });
                    }
                }
                ctx2.request_repaint();
            });
        }
    }

    /// Drops per-session bookkeeping for sessions that no longer exist (closed or reconnected),
    /// so their state never leaks across the app's lifetime.
    fn prune_dead_session_state(&mut self, live_ids: &[SessionId]) {
        self.watches.retain(|k, _| live_ids.contains(k));
        self.recordings.retain(|k, stop| {
            let alive = live_ids.contains(k);
            if !alive {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            alive
        });
        self.reconnect_at.retain(|k, _| live_ids.contains(k));
        self.reconnecting.retain(|k| live_ids.contains(k));
        self.known_sessions.retain(|k| live_ids.contains(k));
        self.seen_seq.retain(|k, _| live_ids.contains(k));
        self.pane_views.retain(|k, _| live_ids.contains(k));
        self.telemetry.samples.retain(|k, _| live_ids.contains(k));
        self.telemetry.last_poll.retain(|k, _| live_ids.contains(k));
        self.telemetry.in_flight.retain(|k| live_ids.contains(k));
        self.telemetry.unsupported.retain(|k| live_ids.contains(k));
    }

    /// Watches every session for two things: a long command finishing while you are elsewhere,
    /// and an SSH connection that dropped (reconnected a few times on its own).
    fn watch_sessions(&mut self, ctx: &egui::Context, actions: &mut Vec<AppAction>) {
        use crate::watch::{SessionWatch, human, reconnect_delay, should_auto_reconnect};
        let settings = self.manager.settings();
        let now = Instant::now();
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let active = self.active_session_id();
        let ids = self.manager.session_ids();
        self.prune_dead_session_state(&ids);
        let mut busy = false;
        for id in ids {
            let Some(sess) = self.manager.get_session(&id) else { continue };
            let status = sess.status();
            let (ran, is_busy, was_connected) = {
                let w = self.watches.entry(id.clone()).or_insert_with(|| SessionWatch::new(sess.current_seq(), now));
                let ran = w.observe(sess.current_seq(), now);
                if matches!(status, ams_core::SessionStatus::Connected) {
                    w.was_connected = true;
                }
                (ran, w.is_busy(), w.was_connected)
            };
            if let Some(ran) = ran
                && settings.notify_long_commands
                && (!focused || active.as_deref() != Some(id.as_str()) || self.show_home)
            {
                let title = sess.display_title();
                if !focused {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
                }
                self.set_toast(format!("{title}: output stopped after {}", human(ran)));
            }
            busy |= is_busy;
            // Connection dropped?
            let ams_core::SessionKind::Ssh { host, port, username, .. } = &sess.kind else { continue };
            let key = format!("{username}@{host}:{port}");
            if matches!(status, ams_core::SessionStatus::Connected) {
                // Healthy for a while: forget earlier attempts.
                if self.reconnect_tries.get(&key).is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(60)) {
                    self.reconnect_tries.remove(&key);
                }
                continue;
            }
            if !settings.auto_reconnect
                || self.reconnect_at.contains_key(&id)
                || self.reconnecting.contains(&id)
            {
                continue;
            }
            let (errored, exit) = match &status {
                ams_core::SessionStatus::Error(_) => (true, None),
                ams_core::SessionStatus::Exited(c) => (false, Some(*c)),
                _ => continue,
            };
            if !should_auto_reconnect(was_connected, errored, exit) {
                continue;
            }
            let tries = self.reconnect_tries.get(&key).map_or(0, |(n, _)| *n);
            match reconnect_delay(tries) {
                Some(delay) => {
                    self.reconnect_tries.insert(key.clone(), (tries + 1, now));
                    self.reconnect_at.insert(id.clone(), now + delay);
                    self.set_toast(format!("{key} dropped — reconnecting in {} s (try {} of 3)", delay.as_secs(), tries + 1));
                }
                None => {
                    self.reconnect_tries.remove(&key);
                    // Mark as handled so we stop trying; the tab keeps its manual Reconnect button.
                    self.reconnect_at.insert(id.clone(), now + Duration::from_secs(86_400));
                    self.set_error_toast(format!("Could not reconnect {key}. Use Reconnect on the tab to try again."));
                }
            }
        }
        let due: Vec<SessionId> = self.reconnect_at.iter().filter(|(_, at)| **at <= now).map(|(id, _)| id.clone()).collect();
        for id in due {
            self.reconnect_at.remove(&id);
            actions.push(AppAction::ReconnectSession(id));
        }
        if busy || !self.reconnect_at.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    /// Opens a path clicked in a terminal: through SFTP for SSH sessions, from disk otherwise.
    fn open_terminal_path(&mut self, sess: &Arc<SessionHandle>, raw: &str, actions: &mut Vec<AppAction>) {
        let cwd = sess.detected_cwd();
        let is_ssh = matches!(sess.kind, ams_core::SessionKind::Ssh { .. });
        if is_ssh {
            let home = self.sidebar.sftp.home_dir.clone();
            let cwd = cwd.filter(|c| c.starts_with('/'));
            match crate::terminal_widget::resolve_terminal_path(raw, cwd.as_deref(), home.as_deref()) {
                Some(path) => {
                    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                    actions.push(AppAction::SftpOpenPreview { session_id: sess.id.clone(), remote_path: path, file_name: name });
                }
                None => self.set_error_toast("Cannot tell where that relative path points yet — use the full path"),
            }
        } else {
            let p = std::path::Path::new(raw);
            let full = if p.is_absolute() {
                p.to_path_buf()
            } else {
                cwd.map(|c| std::path::Path::new(&c).join(raw)).unwrap_or_else(|| p.to_path_buf())
            };
            self.open_local_path(&full.to_string_lossy());
        }
    }

    /// Remembers where a file was left so that opening it again lands there.
    fn remember_position(&mut self, doc_id: u64) {
        let Some(d) = self.editor.docs.iter().find(|d| d.id == doc_id) else { return };
        let Some(key) = EditorState::position_key(d) else { return };
        let pos = (if d.tail_of.is_some() { d.win_start } else { 0 }, d.last_scroll_y);
        self.manager.update_settings(|s| {
            if s.editor_positions.len() > 300 {
                s.editor_positions.clear();
            }
            s.editor_positions.insert(key, pos);
        });
    }

    /// Puts a just-opened file back where it was left.
    fn restore_position(&mut self, doc_id: u64) {
        let Some(d) = self.editor.docs.iter().find(|d| d.id == doc_id) else { return };
        let Some(key) = EditorState::position_key(d) else { return };
        let Some((win, y)) = self.manager.settings().editor_positions.get(&key).copied() else { return };
        let windowed = d.tail_of.is_some();
        if windowed {
            if win > 0
                && win != d.win_start
                && let Some(c) = self.egui_ctx.clone()
            {
                self.editor_move_window(doc_id, WindowMove::Seek(win), &c);
            }
        } else if let Some(d) = self.editor.doc_mut(doc_id) {
            d.pending_scroll_y = Some(y);
        }
    }

    /// Reads a picture of rendered Markdown, from where the document is.
    fn load_markdown_image(&self, doc_id: u64, src: String) {
        let Some(d) = self.editor.docs.iter().find(|d| d.id == doc_id) else { return };
        let path = crate::viewers::markdown::resolve(&d.path, &src);
        let local = d.session_id.is_empty();
        let sftp = self.manager.get_session(&d.session_id).and_then(|s| s.sftp());
        let (tx, ctx) = (self.bg_tx.clone(), self.egui_ctx.clone());
        self.runtime.spawn(async move {
            let read = async {
                let path = path.ok_or("not a file next to the document")?;
                let bytes = if local {
                    let size = tokio::fs::metadata(&path).await.map_err(|_| "not found")?.len();
                    if size as usize > MAX_IMAGE_BYTES {
                        return Err("too large".to_string());
                    }
                    tokio::fs::read(&path).await.map_err(|e| e.to_string())?
                } else {
                    sftp.ok_or("the session is closed")?.read_file(&path, MAX_IMAGE_BYTES).await.map_err(|e| e.to_string())?
                };
                tokio::task::spawn_blocking(move || {
                    const MAX_SIDE: u32 = 2048;
                    let mut img = image::load_from_memory(&bytes).map_err(|_| "can't be shown".to_string())?;
                    if img.width().max(img.height()) > MAX_SIDE {
                        img = img.thumbnail(MAX_SIDE, MAX_SIDE);
                    }
                    let rgba = img.into_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    Ok(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
                })
                .await
                .map_err(|e| e.to_string())?
            };
            let result = read.await;
            let _ = tx.send(BgMessage::MarkdownImage { doc_id, src, result });
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn open_local_path(&mut self, path: &str) {
        let p = std::path::Path::new(path);
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        let path = path.to_string();
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        let is_img = is_image_filename(&name);
        let (is_pdf, is_media) = (crate::viewers::is_pdf(&name), crate::viewers::is_media(&name));
        self.runtime.spawn(async move {
            // Metadata is read once, off the UI thread; the size/binary checks run here too.
            let viewer = |total: u64, payload: ViewerPayload| BgMessage::EditorViewerLoaded {
                session_id: String::new(),
                path: path.clone(),
                file_name: name.clone(),
                total,
                payload,
                replace: false,
            };
            let msg = match tokio::fs::metadata(&path).await {
                Err(e) => BgMessage::ErrorToast(format!("Cannot open {name}: {e}")),
                Ok(m) if is_media => viewer(m.len(), ViewerPayload::Media(std::path::PathBuf::from(&path), false)),
                Ok(m) if is_pdf && m.len() > MAX_PDF_BYTES => BgMessage::ErrorToast(format!("{name} is too large to open")),
                Ok(m) if is_pdf => match tokio::fs::read(&path).await {
                    Ok(bytes) => viewer(m.len(), ViewerPayload::Pdf(bytes)),
                    Err(e) => BgMessage::ErrorToast(format!("Cannot open {name}: {e}")),
                },
                Ok(m) if is_img && m.len() as usize > MAX_IMAGE_BYTES => BgMessage::ErrorToast(format!("{name} is too large to open")),
                // Too big for the text editor: a binary file still shows its first bytes.
                Ok(m) if m.len() as usize > MAX_EDIT_BYTES => match read_head(None, &path, crate::viewers::hex::MAX_HEX_BYTES, None).await {
                    Ok((bytes, total)) if crate::text_encoding::looks_binary(&bytes) => viewer(total, ViewerPayload::Hex(bytes)),
                    Ok(_) => BgMessage::ErrorToast(format!("{name} is too large to open")),
                    Err(e) => BgMessage::ErrorToast(format!("Cannot open {name}: {e}")),
                },
                Ok(m) => {
                    let local_stamp = meta_stamp(&m);
                    match tokio::fs::read(&path).await {
                        Ok(bytes) if is_img => {
                            let size_bytes = bytes.len();
                            match tokio::task::spawn_blocking(move || decode_image_rgba(&bytes)).await {
                                Ok(Ok((rgba, width, height))) => BgMessage::EditorImageLoaded {
                                    session_id: String::new(),
                                    path: path.clone(),
                                    file_name: name.clone(),
                                    size_bytes,
                                    rgba,
                                    width,
                                    height,
                                },
                                Ok(Err(e)) => BgMessage::ErrorToast(format!("Cannot decode {name}: {e}")),
                                Err(e) => BgMessage::ErrorToast(format!("Cannot decode {name}: {e}")),
                            }
                        }
                        Ok(bytes) if crate::text_encoding::looks_binary(&bytes) => viewer(m.len(), ViewerPayload::Hex(bytes)),
                        Ok(bytes) => BgMessage::EditorLocalLoaded {
                            path: path.clone(),
                            file_name: name.clone(),
                            bytes,
                            stamp: local_stamp,
                            goto_line: None,
                        },
                        Err(e) => BgMessage::ErrorToast(format!("Cannot open {name}: {e}")),
                    }
                }
            };
            let _ = tx.send(msg);
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    /// Shows the bytes of the file behind text tab `doc_id` in place of its text.
    fn editor_show_hex(&mut self, doc_id: u64) {
        let Some(d) = self.editor.docs.iter().find(|d| d.id == doc_id) else { return };
        if d.dirty {
            self.set_error_toast("Save or undo your changes first");
            return;
        }
        let (sid, path, name) = (d.session_id.clone(), d.path.clone(), d.name.clone());
        let sftp = if sid.is_empty() {
            None
        } else {
            match self.manager.get_session(&sid).and_then(|s| s.sftp()) {
                Some(f) => Some(f),
                None => {
                    self.set_error_toast("The SSH session is closed");
                    return;
                }
            }
        };
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let msg = match read_head(sftp.as_ref(), &path, crate::viewers::hex::MAX_HEX_BYTES, None).await {
                Ok((bytes, total)) => BgMessage::EditorViewerLoaded { session_id: sid, path, file_name: name, total, payload: ViewerPayload::Hex(bytes), replace: true },
                Err(e) => BgMessage::ErrorToast(format!("Cannot read {name}: {e}")),
            };
            let _ = tx.send(msg);
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn spawn_open_remote_file(
        &mut self,
        ctx: &egui::Context,
        session_id: SessionId,
        remote_path: String,
        file_name: String,
        goto_line: Option<usize>,
    ) {
        self.sidebar.sftp.has_focus = false;
        if let Some(idx) = self
            .editor
            .docs
            .iter()
            .position(|d| d.session_id == session_id && d.path == remote_path)
        {
            self.editor.active = idx;
            self.editor.visible = true;
            self.show_home = false;
            if let Some(line) = goto_line {
                let doc_id = self.editor.docs[idx].id;
                self.editor.goto_line(doc_id, line);
            }
            return;
        }
        let Some(sess) = self.manager.get_session(&session_id) else {
            return;
        };
        // Media in a Windows terminal's Files panel is on this PC: play it in place, no copy.
        if crate::viewers::is_media(&file_name)
            && matches!(&sess.kind, ams_core::SessionKind::Local { shell, .. } if !matches!(shell, ShellType::Wsl(_)))
            && let Some(local) = windows_local_path(&remote_path)
        {
            self.open_local_path(&local);
            return;
        }
        let Some(sftp) = sess.sftp() else { return };
        let (tid, done, total, cancel) = self.begin_transfer(format!("Opening {file_name}"));
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        let is_img = is_image_filename(&file_name);
        let (is_pdf, is_media) = (crate::viewers::is_pdf(&file_name), crate::viewers::is_media(&file_name));
        self.runtime.spawn(async move {
            use std::sync::atomic::Ordering;
            if is_pdf || is_media {
                // Media plays from a local copy; a PDF is read into memory.
                let outcome: Result<(u64, ViewerPayload), String> = async {
                    let st = sftp.stat(&remote_path).await.map_err(|e| e.to_string())?;
                    total.store(st.size, Ordering::Relaxed);
                    if is_pdf {
                        if st.size > MAX_PDF_BYTES {
                            return Err(format!("{file_name} is too large to open"));
                        }
                        let bytes = sftp.read_range(&remote_path, 0, st.size as usize, Some(done)).await.map_err(|e| e.to_string())?;
                        return Ok((st.size, ViewerPayload::Pdf(bytes)));
                    }
                    let dir = crate::viewers::temp_dir();
                    tokio::fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
                    let local = dir.join(format!("{}-{file_name}", &uuid::Uuid::new_v4().simple().to_string()[..8]));
                    if let Err(e) = sftp.download_file_cancellable(&remote_path, &local, Some(done), Some(cancel.clone())).await {
                        let _ = tokio::fs::remove_file(&local).await;
                        return Err(e.to_string());
                    }
                    Ok((st.size, ViewerPayload::Media(local, true)))
                }
                .await;
                let _ = tx.send(match outcome {
                    Ok((size, payload)) => BgMessage::EditorViewerLoaded { session_id, path: remote_path, file_name, total: size, payload, replace: false },
                    Err(e) if e.contains(ams_core::CANCELLED_MSG) => BgMessage::InfoToast("Open cancelled".to_string()),
                    Err(e) => BgMessage::ErrorToast(e),
                });
            } else if is_img {
                let outcome: Result<(usize, Vec<u8>, u32, u32), String> = async {
                    let st = sftp.stat(&remote_path).await.map_err(|e| e.to_string())?;
                    if st.size as usize > MAX_IMAGE_BYTES {
                        return Err(format!("{file_name} is too large to preview"));
                    }
                    total.store(st.size, Ordering::Relaxed);
                    let bytes = sftp
                        .read_range(&remote_path, 0, st.size as usize, Some(done))
                        .await
                        .map_err(|e| e.to_string())?;
                    if cancel.load(Ordering::Relaxed) {
                        return Err(ams_core::CANCELLED_MSG.to_string());
                    }
                    let size_bytes = bytes.len();
                    let (rgba, width, height) =
                        tokio::task::spawn_blocking(move || decode_image_rgba(&bytes))
                            .await
                            .map_err(|e| e.to_string())??;
                    Ok((size_bytes, rgba, width, height))
                }
                .await;
                match outcome {
                    Ok((size_bytes, rgba, width, height)) => {
                        let _ = tx.send(BgMessage::EditorImageLoaded {
                            session_id,
                            path: remote_path,
                            file_name,
                            size_bytes,
                            rgba,
                            width,
                            height,
                        });
                    }
                    Err(e) if e == ams_core::CANCELLED_MSG => {
                        let _ = tx.send(BgMessage::InfoToast("Open cancelled".to_string()));
                    }
                    Err(e) => {
                        let _ = tx.send(BgMessage::ErrorToast(e));
                    }
                }
            } else {
                let outcome =
                    fetch_for_editor(Some(&sftp), &remote_path, Some(done), Some(total), None)
                        .await
                        .and_then(|f| {
                            if cancel.load(Ordering::Relaxed) {
                                Err(ams_core::CANCELLED_MSG.to_string())
                            } else {
                                Ok(f)
                            }
                        });
                // Not text: its bytes, from the start of the file.
                let outcome = match outcome {
                    Ok(f) if crate::text_encoding::looks_binary(&f.bytes) => {
                        let head = match f.tail_of {
                            Some(_) => read_head(Some(&sftp), &remote_path, crate::viewers::hex::MAX_HEX_BYTES, None).await,
                            None => Ok((f.bytes, f.tail_of.unwrap_or(0))),
                        };
                        match head {
                            Ok((bytes, size)) => {
                                let total = size.max(bytes.len() as u64);
                                let _ = tx.send(BgMessage::EditorViewerLoaded { session_id, path: remote_path, file_name, total, payload: ViewerPayload::Hex(bytes), replace: false });
                                let _ = tx.send(BgMessage::TransferFinished(tid));
                                ctx2.request_repaint();
                                return;
                            }
                            Err(e) => Err(e),
                        }
                    }
                    other => other,
                };
                match outcome {
                    Ok(f) => {
                        let _ = tx.send(BgMessage::EditorLoaded {
                            session_id,
                            remote_path,
                            file_name,
                            bytes: f.bytes,
                            stamp: f.stamp,
                            tail_of: f.tail_of,
                            win_start: f.win_start,
                            goto_line,
                        });
                    }
                    Err(e) if e == ams_core::CANCELLED_MSG => {
                        let _ = tx.send(BgMessage::InfoToast("Open cancelled".to_string()));
                    }
                    Err(error) => {
                        let _ = tx.send(BgMessage::ErrorToast(error));
                    }
                }
            }
            let _ = tx.send(BgMessage::TransferFinished(tid));
            ctx2.request_repaint();
        });
    }

    fn send_snippet_bytes(&mut self, command: String, send_enter: bool, broadcast: bool) {
        if self.tabs.is_empty() || self.show_home {
            self.set_error_toast("Open a terminal tab first");
            return;
        }
        let mut targets = Vec::new();
        let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
        if broadcast || self.multi_exec {
            self.tabs[tab_idx].collect_session_ids(&mut targets);
            let active = self.tabs[tab_idx].active_session_id();
            targets.retain(|t| !self.broadcast_skip.contains(t) || Some(t) == active.as_ref());
        } else if let Some(sid) = self.tabs[tab_idx].active_session_id() {
            targets.push(sid);
        }
        let payload = if send_enter {
            format!("{command}\r")
        } else {
            command
        };
        for sid in targets {
            if let Some(sess) = self.manager.get_session(&sid) {
                let bytes = payload.as_bytes().to_vec();
                self.runtime.spawn(async move {
                    let _ = sess.send_user_bytes(&bytes).await;
                });
            }
        }
    }

    fn poll_active_telemetry(&mut self, ctx: &egui::Context) {
        let settings = self.manager.settings();
        if !settings.ssh_telemetry || self.show_home {
            return;
        }
        let Some(sid) = self.active_session_id() else {
            return;
        };
        if self.telemetry.in_flight.contains(&sid) || self.telemetry.unsupported.contains(&sid) {
            return;
        }
        if let Some(last) = self.telemetry.last_poll.get(&sid)
            && last.elapsed() < Duration::from_secs(5)
        {
            return;
        }
        let Some(sess) = self.manager.get_session(&sid) else {
            return;
        };
        if !matches!(sess.kind, ams_core::SessionKind::Ssh { .. })
            || !matches!(sess.status(), ams_core::SessionStatus::Connected)
        {
            return;
        }
        self.telemetry.in_flight.insert(sid.clone());
        self.telemetry.last_poll.insert(sid.clone(), Instant::now());
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        self.runtime.spawn(async move {
            let sample = match sess.exec_background(TELEMETRY_CMD, Duration::from_secs(4)).await {
                Ok(out) => Ok(parse_telemetry(&out)),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(BgMessage::TelemetrySample {
                session_id: sid,
                sample,
            });
            ctx2.request_repaint();
        });
    }

    fn launch_saved(&mut self, saved_id: &str, target_pane: Option<(u64, PaneId)>) {
        let Some(saved) = self.manager.get_saved_session(saved_id) else {
            return;
        };
        if saved.protocol == SavedProtocol::Ssh && saved.username.trim().is_empty() {
            self.sidebar.sftp.has_focus = false;
            let mut editor = SessionEditorState::from_saved(&saved);
            editor.error = Some("Enter a username before connecting to this host.".to_string());
            self.session_editor = Some(editor);
            return;
        }
        self.manager.mark_saved_used(saved_id);
        if saved.protocol == SavedProtocol::Local {
            let sh = saved.shell.unwrap_or_else(|| "powershell".to_string());
            let req = OpenLocalRequest {
                shell: Some(sh),
                cwd: saved.cwd,
                title: Some(saved.name),
                ..Default::default()
            };
            let manager = self.manager.clone();
            let tx = self.bg_tx.clone();
            let ctx2 = self.egui_ctx.clone();
            self.runtime.spawn(async move {
                match manager.open_local(req).await {
                    Ok(session) => {
                        let _ = tx.send(BgMessage::SessionOpened {
                            session,
                            target_pane,
                            focus: true,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgMessage::ErrorToast(e.to_string()));
                    }
                }
                if let Some(c) = ctx2 {
                    c.request_repaint();
                }
            });
        } else {
            let req = OpenSshRequest {
                saved_id: Some(saved.id),
                host: None,
                port: None,
                username: None,
                password: None,
                key_path: None,
                passphrase: None,
                auth_method: None,
                cols: None,
                rows: None,
                title: None,
                strict_host_key: None,
                jump_host: saved.jump_host,
                jump_resolved: None,
                agent_forwarding: saved.agent_forwarding,
                x11_forwarding: saved.x11_forwarding,
            };
            self.set_toast(format!("Connecting to {}…", saved.name));
            self.spawn_ssh_request(req, target_pane, true);
        }
    }

    fn process_actions(&mut self, actions: Vec<AppAction>, ctx: &egui::Context) {
        for act in actions {
            match act {
                AppAction::OpenLocalShellAsAdmin { shell, title } => {
                    self.set_toast("Windows will ask for permission\u{2026}".to_string());
                    self.spawn_local_as_admin(&shell, title, None, None);
                }
                AppAction::OpenLocalShell { shell, title } => {
                    self.spawn_local_into(&shell, title, None, true);
                }
                AppAction::QuickConnectSsh(spec) => {
                    if let Some(req) = parse_quick_connect(&spec) {
                        self.set_toast(format!(
                            "Connecting to {}@{}:{}…",
                            req.username.as_deref().unwrap_or("root"),
                            req.host.as_deref().unwrap_or(""),
                            req.port.unwrap_or(22)
                        ));
                        self.spawn_ssh_request(req, None, true);
                    } else {
                        self.set_error_toast("Type it as user@host or user@host:port");
                    }
                }
                AppAction::LaunchSavedSession(saved_id) => {
                    // Already connected? Go straight to that terminal instead of dialling again.
                    let open = self.manager.session_ids().into_iter().find(|sid| {
                        self.manager.get_session(sid).is_some_and(|h| {
                            h.agent_view().is_none() && matches!(&h.kind, ams_core::SessionKind::Ssh { saved_id: Some(id), .. } if *id == saved_id)
                                && !matches!(
                                    h.status(),
                                    ams_core::SessionStatus::Exited(_) | ams_core::SessionStatus::Error(_)
                                )
                        })
                    });
                    // Clicking it again while you're already on that terminal opens another one.
                    let already_here = !self.show_home
                        && open.as_ref().is_some_and(|sid| self.active_session_id().as_ref() == Some(sid));
                    match open {
                        Some(sid) if !already_here && self.goto_session_terminal(&sid, ctx) => {}
                        _ => {
                            self.launch_saved(&saved_id, None);
                            self.reveal_terminal();
                            self.last_saved_launch = Some((saved_id, Instant::now()));
                        }
                    }
                }
                AppAction::LaunchSavedNew(saved_id) => {
                    // A double-click's first click already dialled this session: don't open a twin.
                    let just_dialled = self.last_saved_launch.take().is_some_and(|(id, at)| {
                        id == saved_id && at.elapsed() < std::time::Duration::from_millis(700)
                    });
                    if !just_dialled {
                        self.launch_saved(&saved_id, None);
                        self.reveal_terminal();
                    }
                }
                AppAction::LaunchSavedInSplit { saved_id, dir } => {
                    if self.tabs.is_empty() || self.show_home {
                        self.launch_saved(&saved_id, None);
                    } else {
                        let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                        let new_pane = self.alloc_pane_id();
                        let tab_id = self.tabs[tab_idx].id;
                        let target = self.tabs[tab_idx].active_pane;
                        if self.tabs[tab_idx].split_pane(target, dir, new_pane, None) {
                            self.tabs[tab_idx].active_pane = new_pane;
                            self.tabs[tab_idx].focused_tile = TileKind::Terminal(new_pane);
                            self.editor_focus = false;
                            self.launch_saved(&saved_id, Some((tab_id, new_pane)));
                        }
                    }
                }
                AppAction::DuplicateSavedSession(id) => {
                    if let Some(mut s) = self.manager.get_saved_session(&id) {
                        s.id = ams_core::storage::short_id();
                        s.name = format!("{} (Copy)", s.name);
                        let _ = self.manager.upsert_saved_session(s);
                        self.set_toast("Session duplicated");
                    }
                }
                AppAction::SetSessionColor { id, color } => {
                    if let Some(mut s) = self.manager.get_saved_session(&id) {
                        s.color = color;
                        let _ = self.manager.upsert_saved_session(s);
                    }
                }
                AppAction::MoveSessionToFolder { id, folder } => {
                    if let Some(mut s) = self.manager.get_saved_session(&id) {
                        s.folder = folder.trim().to_string();
                        let to = if s.folder.is_empty() { "Saved sessions".to_string() } else { s.folder.clone() };
                        let msg = format!("{} moved to {to}", s.name);
                        let _ = self.manager.upsert_saved_session(s);
                        self.set_toast(msg);
                    }
                }
                AppAction::ToggleFavorite(id) => {
                    if let Ok(fav) = self.manager.toggle_saved_favorite(&id) {
                        self.set_toast(if fav {
                            "Pinned to Favorites"
                        } else {
                            "Removed from Favorites"
                        });
                    }
                }
                AppAction::EditFailedSsh(sid) => {
                    if let Some(sess) = self.manager.get_session(&sid)
                        && let ams_core::SessionKind::Ssh { saved_id: Some(id), .. } = &sess.kind
                        && let Some(saved) = self.manager.get_saved_session(id)
                    {
                        let mut editor = SessionEditorState::from_saved(&saved);
                        editor.retry_session = Some(sid);
                        self.session_editor = Some(editor);
                        self.sidebar.sftp.has_focus = false;
                    } else {
                        self.set_error_toast("This saved session no longer exists");
                    }
                }
                AppAction::ToggleSessionFolder(folder) => {
                    self.manager.update_settings(|s| {
                        if s.collapsed_session_folders.contains(&folder) {
                            s.collapsed_session_folders.retain(|f| *f != folder);
                        } else {
                            s.collapsed_session_folders.push(folder.clone());
                        }
                    });
                }
                AppAction::RemoveSessionFolder(folder) => match self.manager.rename_session_folder(&folder, "") {
                    Ok(_) => self.set_toast(format!("Folder {folder} removed")),
                    Err(e) => self.set_error_toast(e.to_string()),
                },
                AppAction::NewSessionInFolder(folder) => {
                    self.sidebar.sftp.has_focus = false;
                    let mut editor = SessionEditorState::new_ssh();
                    editor.folder = folder;
                    self.session_editor = Some(editor);
                }
                AppAction::OpenSessionEditor(existing) => {
                    self.sidebar.sftp.has_focus = false;
                    self.session_editor = Some(match existing {
                        Some(s) => SessionEditorState::from_saved(&s),
                        None => SessionEditorState::new_ssh(),
                    });
                }
                AppAction::CloseSessionEditor => {
                    self.session_editor = None;
                }
                AppAction::TestSessionConnection => {
                    let Some(ed) = self.session_editor.as_mut() else { continue };
                    let port = ed.port_str.trim().parse::<u16>().unwrap_or(22);
                    if ed.host.trim().is_empty() {
                        ed.test_result = Some((false, "Enter a host first".to_string()));
                        continue;
                    }
                    if ed.username.trim().is_empty() {
                        ed.test_result = Some((false, "Enter a username first".to_string()));
                        continue;
                    }
                    ed.testing = true;
                    ed.test_result = None;
                    let password = if ed.password.is_empty() {
                        CredentialVault::get_secret(&ed.id)
                    } else {
                        Some(ed.password.clone())
                    };
                    let key = ed.key_path.trim();
                    let key_path = (!key.is_empty()).then(|| ams_core::storage::expand_tilde(key));
                    let target = format!("{}@{}", ed.username.trim(), ed.host.trim());
                    let req = OpenSshRequest {
                        saved_id: None,
                        host: Some(ed.host.trim().to_string()),
                        port: Some(port),
                        username: Some(ed.username.trim().to_string()),
                        passphrase: if key_path.is_some() { password.clone() } else { None },
                        password,
                        key_path,
                        auth_method: Some(ed.auth_method),
                        cols: None,
                        rows: None,
                        title: None,
                        strict_host_key: None,
                        jump_host: (!ed.jump_host.trim().is_empty())
                            .then(|| ed.jump_host.trim().to_string()),
                        jump_resolved: None,
                        agent_forwarding: ed.agent_forwarding,
                        x11_forwarding: ed.x11_forwarding,
                    };
                    let manager = self.manager.clone();
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        let started = Instant::now();
                        let msg = match tokio::time::timeout(
                            Duration::from_secs(20),
                            manager.test_ssh(req),
                        )
                        .await
                        {
                            Ok(Ok(())) => BgMessage::SessionTested {
                                ok: true,
                                message: format!(
                                    "Connected as {target} in {} ms",
                                    started.elapsed().as_millis()
                                ),
                            },
                            Ok(Err(e)) => BgMessage::SessionTested {
                                ok: false,
                                message: friendly_ssh_error(&e.to_string(), &target),
                            },
                            Err(_) => BgMessage::SessionTested {
                                ok: false,
                                message: format!("{target}: no response after 20 s"),
                            },
                        };
                        let _ = tx.send(msg);
                        ctx2.request_repaint();
                    });
                }
                AppAction::SaveSessionEditor { and_connect } => {
                    if let Some(mut ed) = self.session_editor.take() {
                        let (protocol, shell_opt) = match ed.wizard_proto {
                            WizardProtocol::Ssh => (SavedProtocol::Ssh, None),
                            WizardProtocol::LocalShell => (
                                SavedProtocol::Local,
                                Some(if ed.shell.trim().is_empty() {
                                    "powershell".to_string()
                                } else {
                                    ed.shell.trim().to_string()
                                }),
                            ),
                            WizardProtocol::Wsl => {
                                let d = ed.wsl_distro.trim();
                                let s = if d.is_empty() || d == "default" {
                                    "wsl".to_string()
                                } else {
                                    format!("wsl:{d}")
                                };
                                (SavedProtocol::Local, Some(s))
                            }
                        };

                        let unnamed = ed.name.trim().is_empty();
                        if unnamed {
                            ed.name = match ed.wizard_proto {
                                WizardProtocol::Ssh => {
                                    format!("{}@{}", ed.username.trim(), ed.host.trim())
                                }
                                WizardProtocol::LocalShell => {
                                    shell_opt.clone().unwrap_or_else(|| "PowerShell".to_string())
                                }
                                WizardProtocol::Wsl => format!("WSL ({})", ed.wsl_distro.trim()),
                            };
                        }
                        let mut problem: Option<String> = None;
                        let port_txt = ed.port_str.trim();
                        let port = if port_txt.is_empty() {
                            22
                        } else {
                            match port_txt.parse::<u16>() {
                                Ok(p) if p > 0 => p,
                                _ => {
                                    problem = Some("Port must be a number between 1 and 65535".to_string());
                                    22
                                }
                            }
                        };
                        if protocol == SavedProtocol::Ssh {
                            if ed.host.trim().is_empty() {
                                problem = Some("Remote host is required".to_string());
                            } else if ed.host.contains(char::is_whitespace) {
                                problem = Some("Remote host can't contain spaces".to_string());
                            } else if ed.username.trim().is_empty() {
                                problem = Some("Username is required".to_string());
                            } else if ed.auth_method == ams_core::AuthMethod::KeyFile {
                                let kp = ed.key_path.trim();
                                if kp.is_empty() {
                                    problem = Some(
                                        "Choose a private key file (use Browse…), or switch authentication to Auto or Password"
                                            .to_string(),
                                    );
                                } else if !std::path::Path::new(&ams_core::storage::expand_tilde(kp)).is_file() {
                                    problem = Some(format!("Key file not found: {kp}"));
                                }
                            } else if ed.auth_method == ams_core::AuthMethod::Password
                                && ed.password.is_empty()
                                && !CredentialVault::get_secret(&ed.id).is_some_and(|p| !p.is_empty())
                            {
                                problem = Some("Enter a password, or switch authentication to Auto or Private key".to_string());
                            }
                        }
                        if let Some(msg) = problem {
                            // The name made from the fields would stick once they are corrected.
                            if unnamed {
                                ed.name.clear();
                            }
                            ed.error = Some(msg);
                            self.session_editor = Some(ed);
                            continue;
                        }
                        ed.error = None;
                        let prev = self.manager.get_saved_session(&ed.id);
                        let saved = SavedSession {
                            id: ed.id.clone(),
                            name: ed.name.trim().to_string(),
                            folder: ed.folder.trim().to_string(),
                            protocol,
                            host: ed.host.trim().to_string(),
                            port,
                            username: ed.username.trim().to_string(),
                            auth_method: ed.auth_method,
                            key_path: if ed.key_path.trim().is_empty() {
                                None
                            } else {
                                Some(ed.key_path.trim().to_string())
                            },
                            jump_host: (!ed.jump_host.trim().is_empty())
                                .then(|| ed.jump_host.trim().to_string()),
                            agent_forwarding: ed.agent_forwarding,
                            x11_forwarding: protocol == SavedProtocol::Ssh && ed.x11_forwarding,
                            shell: shell_opt,
                            cwd: if ed.cwd.trim().is_empty() {
                                None
                            } else {
                                Some(ed.cwd.trim().to_string())
                            },
                            tags: Vec::new(),
                            startup_command: if ed.startup_command.trim().is_empty() {
                                None
                            } else {
                                Some(ed.startup_command.trim().to_string())
                            },
                            favorite: ed.favorite,
                            color: ed.color,
                            created_at: prev
                                .as_ref()
                                .map(|p| p.created_at)
                                .unwrap_or_else(chrono::Utc::now),
                            last_used: prev.as_ref().and_then(|p| p.last_used),
                            use_count: prev.as_ref().map(|p| p.use_count).unwrap_or(0),
                        };

                        if !ed.password.is_empty() && let Err(e) = CredentialVault::store_secret(&saved.id, &ed.password) {
                            ed.error = Some(format!("Windows Credential Manager could not save the credential: {e}"));
                            self.session_editor = Some(ed);
                            continue;
                        }
                        let saved_id = saved.id.clone();
                        if let Err(e) = self.manager.upsert_saved_session(saved) {
                            self.set_error_toast(format!("Failed to save: {e}"));
                        } else if and_connect && protocol == SavedProtocol::Ssh && let Some(sid) = ed.retry_session {
                            self.process_actions(vec![AppAction::ReconnectSession(sid)], ctx);
                        } else if and_connect {
                            self.launch_saved(&saved_id, None);
                        } else {
                            self.set_toast("Session saved");
                        }
                    }
                }
                AppAction::RequestDeleteSavedSession(id) => {
                    if let Some(sess) = self.manager.get_saved_session(&id) {
                        self.pending_delete_session = Some((id, sess.name));
                    }
                }
                AppAction::DeleteSavedSession(id) => {
                    let _ = CredentialVault::delete_secret(&id);
                    let _ = self.manager.delete_saved_session(&id);
                    self.set_toast("Session deleted");
                }
                AppAction::ImportSshConfig => match ams_core::import_ssh_config() {
                    Ok(entries) => {
                        let total = entries.len();
                        match self.manager.merge_imported_saved(entries) {
                            Ok(added) => {
                                self.set_toast(format!(
                                    "Imported {added} new host(s) ({total} in ~/.ssh/config)"
                                ));
                            }
                            Err(e) => self.set_error_toast(format!("Import save failed: {e}")),
                        }
                    }
                    Err(e) => self.set_error_toast(format!("Failed reading ~/.ssh/config: {e}")),
                },
                AppAction::ExportSessionsFile => {
                    let sessions = self.manager.saved_sessions();
                    if sessions.is_empty() {
                        self.set_error_toast("There are no saved sessions to export yet");
                    } else if let Some(path) = rfd::FileDialog::new()
                        .set_title("Export sessions")
                        .set_file_name("ams-term-sessions.json")
                        .add_filter("AMS Term sessions", &["json"])
                        .save_file()
                    {
                        match ams_core::export_sessions_json(&sessions)
                            .map_err(|e| e.to_string())
                            .and_then(|json| std::fs::write(&path, json).map_err(|e| e.to_string()))
                        {
                            Ok(()) => self.set_toast(format!(
                                "Exported {} session(s) to {} (passwords are not included)",
                                sessions.len(),
                                path.display()
                            )),
                            Err(e) => self.set_error_toast(format!("Export failed: {e}")),
                        }
                    }
                }
                AppAction::ImportSessionsFile => {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("Import sessions")
                        .add_filter("All supported sessions", &["json", "mxtsessions", "ini"])
                        .add_filter("AMS Term sessions", &["json"])
                        .add_filter("MobaXterm SSH bookmarks", &["mxtsessions", "ini"])
                        .pick_file()
                    {
                        let is_moba = path.extension().and_then(|s| s.to_str())
                            .is_some_and(|s| s.eq_ignore_ascii_case("mxtsessions") || s.eq_ignore_ascii_case("ini"));
                        let parsed = std::fs::read(&path)
                            .map_err(|e| format!("Cannot read {}: {e}", path.display()))
                            .and_then(|bytes| {
                                if is_moba {
                                    ams_core::mobaxterm::import_bookmarks(&bytes).map_err(|e| e.to_string())
                                } else {
                                    let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
                                    ams_core::import_sessions_json(text).map(|v| (v, 0)).map_err(|e| e.to_string())
                                }
                            });
                        match parsed {
                            Ok((entries, skipped)) => {
                                let total = entries.len();
                                match self.manager.merge_imported_saved(entries) {
                                    Ok(added) => self.set_toast(if is_moba {
                                        format!("MobaXterm: {added} SSH session(s) imported, {} duplicates, {skipped} unsupported or invalid. No passwords imported.", total - added)
                                    } else if added == 0 {
                                        format!("Nothing new: all {total} session(s) already exist")
                                    } else {
                                        format!("Imported {added} new session(s) ({} already existed)", total - added)
                                    }),
                                    Err(e) => self.set_error_toast(format!("Import save failed: {e}")),
                                }
                            }
                            Err(e) => self.set_error_toast(e),
                        }
                    }
                }
                AppAction::SftpNavigate { session_id, path } => {
                    self.sidebar.sftp.pending_follow_path = None;
                    self.trigger_sftp_list(session_id, path);
                }
                AppAction::SftpCdTerminal { session_id, path } => {
                    if let Some(sess) = self.manager.get_session(&session_id).filter(|s| !s.agent_only()) {
                        let line = terminal_cd_line(&path, &sess.shell_type);
                        self.runtime.spawn(async move {
                            let _ = sess.send_input(&line).await;
                        });
                    }
                }
                AppAction::SftpRefresh(session_id) => {
                    let p = self.sidebar.sftp.current_path.clone();
                    self.trigger_sftp_list(session_id, p);
                }
                AppAction::SetSftpFollowTerminal(val) => {
                    self.manager
                        .update_settings(|s| s.sftp_follow_terminal = val);
                    if val {
                        self.sidebar.sftp.last_followed_cwd = None;
                        self.sidebar.sftp.last_follow_at = None;
                        self.set_toast("Files now follows the terminal's folder");
                    } else {
                        self.sidebar.sftp.pending_follow_path = None;
                        self.set_toast("Files no longer follows the terminal's folder");
                    }
                }
                AppAction::SftpSyncToTerminal(sid) => {
                    if let Some(sess) = self.manager.get_session(&sid)
                        && let Some(raw_cwd) = sess.detected_cwd()
                    {
                        let target =
                            resolve_remote_cwd(&raw_cwd, self.sidebar.sftp.home_dir.as_deref())
                                .or_else(|| (raw_cwd == "~").then(|| ".".to_string()));
                        if let Some(target) = target {
                            if target != "." {
                                self.sidebar.sftp.last_followed_cwd = Some(target.clone());
                            }
                            self.sidebar.sftp.pending_follow_path = None;
                            self.trigger_sftp_list_inner(sid, target, false);
                        } else {
                            self.set_error_toast("The server's home folder is not known yet — try again in a moment");
                        }
                    }
                }
                AppAction::SftpUploadPaths {
                    session_id,
                    remote_dir,
                    paths,
                } => self.upload_paths(ctx, session_id, remote_dir, paths),
                AppAction::SftpOpenPreview {
                    session_id,
                    remote_path,
                    file_name,
                } => {
                    self.spawn_open_remote_file(ctx, session_id, remote_path, file_name, None);
                }
                AppAction::SftpOpenAtLine {
                    session_id,
                    remote_path,
                    file_name,
                    line,
                } => {
                    self.spawn_open_remote_file(
                        ctx,
                        session_id,
                        remote_path,
                        file_name,
                        Some(line),
                    );
                }
                AppAction::SftpRemoteSearch {
                    session_id,
                    dir,
                    query,
                    mode,
                } => {
                    let rid = self.sidebar.sftp.remote_search.request_id.wrapping_add(1);
                    self.sidebar.sftp.remote_search.request_id = rid;
                    let q = query.trim().to_string();
                    if q.is_empty() {
                        self.sidebar.sftp.remote_search.searching = false;
                        self.sidebar.sftp.remote_search.error = None;
                        self.sidebar.sftp.remote_search.results.clear();
                        continue;
                    }
                    let Some(sess) = self.manager.get_session(&session_id) else {
                        self.sidebar.sftp.remote_search.searching = false;
                        self.sidebar.sftp.remote_search.error =
                            Some("SSH session is not available".to_string());
                        continue;
                    };
                    self.sidebar.sftp.remote_search.searching = true;
                    self.sidebar.sftp.remote_search.error = None;
                    let cmd = build_remote_search_cmd(&dir, &q, mode);
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        let res = match sess.exec_background(&cmd, Duration::from_secs(12)).await {
                            Ok(out) => Ok(parse_remote_search_output(&out, &dir, mode)),
                            Err(e) => Err(e.to_string()),
                        };
                        let _ = tx.send(BgMessage::RemoteSearchFinished {
                            session_id,
                            request_id: rid,
                            query: q,
                            results: res,
                        });
                        ctx2.request_repaint();
                    });
                }
                AppAction::SetExplorerDensity(d) => {
                    self.manager.update_settings(|s| s.explorer_density = d);
                }
                AppAction::AdjustExplorerFontSize(delta) => {
                    self.manager.update_settings(|s| {
                        s.explorer_font_size = (s.explorer_font_size + delta).clamp(10.5, 16.0);
                    });
                }
                AppAction::SetExplorerMonoNames(v) => {
                    self.manager.update_settings(|s| s.explorer_mono_names = v);
                }
                AppAction::SetSshTelemetry(v) => {
                    self.manager.update_settings(|s| s.ssh_telemetry = v);
                    if !v {
                        self.telemetry.samples.clear();
                    }
                }
                AppAction::EditorSave(doc_id) => self.editor_save(doc_id, false, ctx),
                AppAction::EditorSaveForce(doc_id) => {
                    if let Some(d) = self.editor.doc_mut(doc_id) {
                        d.conflict = None;
                    }
                    self.editor_save(doc_id, true, ctx);
                }
                AppAction::EditorReload(doc_id) => self.editor_reload(doc_id, ctx),
                AppAction::EditorShowHex(doc_id) => self.editor_show_hex(doc_id),
                AppAction::EditorEncoding { doc_id, encoding, reopen } => {
                    let Some(d) = self.editor.doc_mut(doc_id) else { continue };
                    if reopen {
                        if d.dirty {
                            self.set_error_toast("Save or undo your changes first");
                            continue;
                        }
                        d.encoding = encoding;
                        d.read_only = false;
                        self.editor_reload(doc_id, ctx);
                    } else {
                        let text = if d.crlf { d.content.replace('\n', "\r\n") } else { d.content.clone() };
                        if let Err(e) = crate::text_encoding::encode(&text, encoding, false) {
                            self.set_error_toast(e);
                            continue;
                        }
                        d.encoding = encoding;
                        d.dirty = true;
                        self.editor_save(doc_id, false, ctx);
                    }
                }
                AppAction::EditorWindow(doc_id, mv) => self.editor_move_window(doc_id, mv, ctx),
                AppAction::EditorFindFile { doc_id, query, case_sensitive, forward, from } => {
                    self.editor_find_file(doc_id, query, case_sensitive, forward, from, ctx)
                }
                AppAction::EditorFilterFile { doc_id, query, case_sensitive } => {
                    self.editor_filter_file(doc_id, query, case_sensitive, ctx)
                }
                AppAction::EditorSeekTime { doc_id, text } => self.editor_seek_time(doc_id, text, ctx),
                AppAction::EditorCloseOthers { keep, right_only } => {
                    let pos = self.editor.docs.iter().position(|d| d.id == keep).unwrap_or(0);
                    let victims: Vec<u64> = self
                        .editor
                        .docs
                        .iter()
                        .enumerate()
                        .filter(|(i, d)| d.id != keep && (!right_only || *i > pos))
                        .map(|(_, d)| d.id)
                        .collect();
                    let mut kept_dirty = 0;
                    for id in victims {
                        if self.editor.docs.iter().any(|d| d.id == id && d.dirty) {
                            kept_dirty += 1;
                        } else {
                            self.remember_position(id);
                            self.editor.close_doc(id);
                        }
                    }
                    if let Some(i) = self.editor.docs.iter().position(|d| d.id == keep) {
                        self.editor.active = i;
                    }
                    if kept_dirty > 0 {
                        self.set_toast(format!("{kept_dirty} file(s) with unsaved changes were left open"));
                    }
                }
                AppAction::EditorToggleFollow(doc_id) => {
                    if let Some(d) = self.editor.doc_mut(doc_id) {
                        d.follow = !d.follow;
                        d.last_poll = None;
                    }
                }
                AppAction::EditorDismissConflict(doc_id) => {
                    if let Some(d) = self.editor.doc_mut(doc_id) {
                        d.conflict = None;
                        // Accept the new on-disk version as the baseline so we stop nagging.
                        d.stamp = None;
                    }
                }
                AppAction::EditorActivate(doc_id) => {
                    self.sidebar.sftp.has_focus = false;
                    if let Some(idx) = self.editor.docs.iter().position(|d| d.id == doc_id) {
                        self.editor.active = idx;
                        self.editor.visible = true;
                        self.show_home = false;
                    }
                }
                AppAction::EditorClose(doc_id) => {
                    self.editor_close_after_save.remove(&doc_id);
                    self.remember_position(doc_id);
                    self.editor.close_doc(doc_id);
                }
                AppAction::EditorCloseAfterSave(doc_id) => {
                    self.editor_close_after_save.insert(doc_id);
                }
                AppAction::EditorOpenLocalDialog => {
                    if let Some(p) = rfd::FileDialog::new().pick_file() {
                        self.open_local_path(&p.to_string_lossy());
                    }
                }
                AppAction::EditorOpenLocal(path) => {
                    self.open_local_path(&path);
                }
                AppAction::MarkdownLink { doc_id, target } => {
                    let lower = target.to_ascii_lowercase();
                    if ["http://", "https://", "mailto:"].iter().any(|p| lower.starts_with(p)) {
                        ctx.open_url(egui::OpenUrl::new_tab(target));
                        continue;
                    }
                    let Some(d) = self.editor.docs.iter().find(|d| d.id == doc_id) else { continue };
                    let Some(path) = crate::viewers::markdown::resolve(&d.path, &target) else {
                        self.set_error_toast(format!("Can't open {target}"));
                        continue;
                    };
                    let sid = d.session_id.clone();
                    if sid.is_empty() {
                        self.open_local_path(&path);
                    } else if self.manager.get_session(&sid).is_some() {
                        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                        self.spawn_open_remote_file(ctx, sid, path, name, None);
                    } else {
                        self.set_error_toast("The session of this file is closed");
                    }
                }
                AppAction::MarkdownImage { doc_id, src } => self.load_markdown_image(doc_id, src),
                AppAction::EditorHide => {
                    self.editor.visible = false;
                }
                AppAction::EditorShow => {
                    self.sidebar.sftp.has_focus = false;
                    if !self.editor.docs.is_empty() {
                        self.editor.visible = true;
                        self.show_home = false;
                    }
                }
                AppAction::EditorSetRule(rule) => {
                    self.manager.update_settings(|st| {
                        if let Some(r) = st.editor_rules.iter_mut().find(|r| r.ext == rule.ext) {
                            *r = rule.clone();
                        } else {
                            st.editor_rules.push(rule.clone());
                        }
                    });
                }
                AppAction::SftpMkdir { session_id, path } => {
                    let Some(sess) = self.manager.get_session(&session_id) else {
                        continue;
                    };
                    let Some(sftp) = sess.sftp() else { continue };
                    let cur = self.sidebar.sftp.current_path.clone();
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        match sftp.mkdir(&path).await {
                            Ok(()) => {
                                if let Ok(entries) = sftp.list_dir(&cur).await {
                                    let _ = tx.send(BgMessage::SftpListed {
                                        session_id,
                                        path: cur,
                                        entries,
                                        resolved_home: None,
                                    });
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::SftpError {
                                    session_id,
                                    error: e.to_string(),
                                    from_follow: false,
                                });
                            }
                        }
                        ctx2.request_repaint();
                    });
                }
                AppAction::SftpRename { session_id, from, to } => {
                    let Some(sess) = self.manager.get_session(&session_id) else {
                        continue;
                    };
                    let Some(sftp) = sess.sftp() else { continue };
                    let cur = self.sidebar.sftp.current_path.clone();
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        match sftp.rename(&from, &to).await {
                            Ok(()) => {
                                if let Ok(entries) = sftp.list_dir(&cur).await {
                                    let _ = tx.send(BgMessage::SftpListed {
                                        session_id,
                                        path: cur,
                                        entries,
                                        resolved_home: None,
                                    });
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::SftpError {
                                    session_id,
                                    error: format!("Rename failed: {e}"),
                                    from_follow: false,
                                });
                            }
                        }
                        ctx2.request_repaint();
                    });
                }
                AppAction::SftpOp { session_id, op } => self.run_sftp_op(ctx, session_id, op),
                AppAction::SftpToggleBookmark { host, path } => {
                    self.manager.update_settings(|s| {
                        let list = s.sftp_bookmarks.entry(host).or_default();
                        if let Some(i) = list.iter().position(|p| *p == path) {
                            list.remove(i);
                        } else {
                            list.push(path);
                        }
                    });
                }
                AppAction::RunSnippet {
                    command,
                    send_enter,
                    broadcast,
                } => {
                    if self.tabs.is_empty() || self.show_home {
                        self.set_error_toast("Open a terminal tab first");
                        continue;
                    }
                    let params = ams_core::extract_snippet_params(&command);
                    if params.is_empty() {
                        self.send_snippet_bytes(command, send_enter, broadcast);
                        continue;
                    }
                    let active_sid = self.active_session_id();
                    let active_sess = active_sid
                        .as_deref()
                        .and_then(|sid| self.manager.get_session(sid));
                    let mut values = std::collections::BTreeMap::new();
                    for p in &params {
                        let builtin = match p.name.as_str() {
                            "host" => active_sess
                                .as_ref()
                                .and_then(|s| s.ssh_target().map(|(h, _, _)| h.to_string())),
                            "user" => active_sess
                                .as_ref()
                                .and_then(|s| s.ssh_target().map(|(_, _, u)| u.to_string())),
                            "cwd" => (self.sidebar.sftp.bound_session_id == active_sid
                                && !self.sidebar.sftp.current_path.is_empty())
                            .then(|| self.sidebar.sftp.current_path.clone()),
                            _ => None,
                        };
                        let v = builtin
                            .filter(|s| !s.is_empty())
                            .or_else(|| p.default_value.clone())
                            .unwrap_or_default();
                        values.insert(p.name.clone(), v);
                    }
                    let all_builtin_resolved = params.iter().all(|p| {
                        matches!(p.name.as_str(), "host" | "user" | "cwd")
                            && values.get(&p.name).is_some_and(|v| !v.is_empty())
                    });
                    if all_builtin_resolved {
                        let rendered = ams_core::render_snippet_template(&command, &values);
                        self.send_snippet_bytes(rendered, send_enter, broadcast);
                    } else {
                        self.sidebar.sftp.has_focus = false;
                        self.snippet_prompt = Some(SnippetPromptState {
                            title: "Run Snippet".to_string(),
                            template: command,
                            send_enter,
                            broadcast,
                            params,
                            values,
                            focus_first: true,
                        });
                    }
                }
                AppAction::RunSnippetResolved {
                    command,
                    send_enter,
                    broadcast,
                } => {
                    self.snippet_prompt = None;
                    self.send_snippet_bytes(command, send_enter, broadcast);
                }
                AppAction::OpenSnippetEditor(existing) => {
                    self.sidebar.sftp.has_focus = false;
                    self.snippet_editor = Some(match existing {
                        Some(s) => SnippetEditorState::from_saved(&s),
                        None => SnippetEditorState::new_empty(),
                    });
                }
                AppAction::CloseSnippetEditor => {
                    self.snippet_editor = None;
                }
                AppAction::SaveSnippetEditor => {
                    if let Some(mut ed) = self.snippet_editor.take() {
                        if ed.name.trim().is_empty() || ed.command.trim().is_empty() {
                            ed.error = Some("Name and Command are required".to_string());
                            self.snippet_editor = Some(ed);
                            continue;
                        }
                        let sn = SavedSnippet {
                            id: ed.id,
                            name: ed.name.trim().to_string(),
                            category: if ed.category.trim().is_empty() {
                                "Custom".to_string()
                            } else {
                                ed.category.trim().to_string()
                            },
                            command: ed.command,
                            send_enter: ed.send_enter,
                            description: ed.description.trim().to_string(),
                        };
                        if let Err(e) = self.manager.upsert_snippet(sn) {
                            self.set_error_toast(format!("Save snippet failed: {e}"));
                        } else {
                            self.set_toast("Snippet saved");
                        }
                    }
                }
                AppAction::DeleteSnippet(id) => {
                    let _ = self.manager.delete_snippet(&id);
                    self.set_toast("Snippet deleted");
                }
                AppAction::StartTunnel {
                    session_id,
                    local_bind,
                    local_port,
                    remote_host,
                    remote_port,
                } => {
                    let Some(sess) = self.manager.get_session(&session_id) else {
                        continue;
                    };
                    let Some(ctrl) = sess.tunnels() else { continue };
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        match ctrl
                            .start_local_forward(&local_bind, local_port, &remote_host, remote_port)
                            .await
                        {
                            Ok(info) => {
                                let _ = tx.send(BgMessage::TunnelStarted(info));
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::ErrorToast(format!(
                                    "Tunnel failed: {e}"
                                )));
                            }
                        }
                        ctx2.request_repaint();
                    });
                }
                AppAction::StopTunnel {
                    session_id,
                    tunnel_id,
                } => {
                    if let Some(sess) = self.manager.get_session(&session_id)
                        && let Some(ctrl) = sess.tunnels()
                    {
                        let tx = self.bg_tx.clone();
                        let ctx2 = ctx.clone();
                        self.runtime.spawn(async move {
                            let _ = ctrl.stop_tunnel(&tunnel_id).await;
                            let _ = tx.send(BgMessage::InfoToast("Tunnel stopped".to_string()));
                            ctx2.request_repaint();
                        });
                    }
                }
                AppAction::ApplyLayoutPreset(preset) => {
                    if self.tabs.is_empty() || self.show_home {
                        self.spawn_local_into("powershell", None, None, true);
                        continue;
                    }
                    let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                    let mut next_id = self.next_pane_id;
                    let tab_id = self.tabs[tab_idx].id;
                    let (need_spawn, removed, _focus_pane) = self.tabs[tab_idx].apply_preset(
                        preset,
                        &mut || {
                            let id = next_id;
                            next_id += 1;
                            id
                        },
                    );
                    self.next_pane_id = next_id;
                    let mgr = self.manager.clone();
                    if !removed.is_empty() {
                        self.runtime.spawn(async move {
                            for sid in removed {
                                let _ = mgr.close_session(&sid).await;
                            }
                        });
                    }
                    for pid in need_spawn {
                        self.spawn_local_into("powershell", None, Some((tab_id, pid)), false);
                    }
                }
                AppAction::SplitActivePane(dir) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab_idx) {
                        self.show_home = false;
                        let tab_id = tab.id;
                        let target_pane = tab.active_pane;
                        let new_pane = self.next_pane_id;
                        self.next_pane_id += 1;
                        if tab.split_pane(target_pane, dir, new_pane, None) {
                            tab.active_pane = new_pane;
                            tab.focused_tile = TileKind::Terminal(new_pane);
                            self.editor_focus = false;
                            // Same kind of terminal as the one being split: SSH stays on its host.
                            let source = tab.find_session(target_pane);
                            let opened = source.is_some_and(|sid| self.open_session_like(&sid, Some((tab_id, new_pane))));
                            if !opened {
                                self.spawn_local_into("powershell", None, Some((tab_id, new_pane)), true);
                            }
                        }
                    }
                }
                AppAction::PaneToNewTab(pid) => {
                    if !self.tabs.is_empty() {
                        let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                        // `MAX` (from the palette) means the focused terminal.
                        let pid = if pid == PaneId::MAX { self.tabs[tab_idx].active_pane } else { pid };
                        if self.tabs[tab_idx].leaf_count() <= 1 {
                            self.set_toast("This terminal is already alone in its tab");
                        }
                        self.pane_to_new_tab(tab_idx, pid);
                    }
                }
                AppAction::ClosePane(pid) => {
                    if !self.tabs.is_empty() {
                        let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                        if self.tabs[tab_idx].leaf_count() <= 1 {
                            self.close_tab(tab_idx);
                        } else {
                            let sid_opt = self.tabs[tab_idx].find_session(pid);
                            if self.tabs[tab_idx].close_pane(pid)
                                && let Some(sid) = sid_opt
                            {
                                let mgr = self.manager.clone();
                                self.runtime.spawn(async move {
                                    let _ = mgr.close_session(&sid).await;
                                });
                            }
                        }
                    }
                }
                AppAction::EqualizeTiles => {
                    if !self.tabs.is_empty() && !self.show_home {
                        let idx = self.active_tab_idx.min(self.tabs.len() - 1);
                        self.tabs[idx].tiles.equalize_ratios();
                        self.set_toast("Tiles resized equally");
                    }
                }
                AppAction::ResetTilingLayout => {
                    if !self.tabs.is_empty() && !self.show_home {
                        let idx = self.active_tab_idx.min(self.tabs.len() - 1);
                        let editor_shown = self.editor.is_active() && self.editor_split;
                        let body_w = ctx.content_rect().width();
                        let default_r = self.editor_split_ratio.clamp(0.25, 0.75);
                        self.tabs[idx].reset_layout(
                            self.sidebar_visible,
                            self.sftp_visible,
                            editor_shown,
                            body_w,
                            &self.island_w,
                            default_r,
                        );
                        self.set_toast("Layout reset");
                    }
                }
                AppAction::ToggleMultiExec => {
                    self.multi_exec = !self.multi_exec;
                    if !self.multi_exec {
                        self.broadcast_skip.clear();
                    }
                }
                AppAction::ToggleBroadcastPane(sid) => {
                    if !self.broadcast_skip.remove(&sid) {
                        self.broadcast_skip.insert(sid);
                        self.set_toast("This pane no longer gets broadcast typing — click its broadcast icon to include it again");
                    } else {
                        self.set_toast("This pane gets broadcast typing again");
                    }
                }
                AppAction::ToggleZoomTile(kind) => {
                    if !self.tabs.is_empty() && !self.show_home {
                        let idx = self.active_tab_idx.min(self.tabs.len() - 1);
                        let tab = &mut self.tabs[idx];
                        let target = kind.unwrap_or(tab.focused_tile);
                        if tab.zoomed.is_some() {
                            tab.zoomed = None;
                        } else if tab.tiles.leaf_kinds_len() > 1 {
                            tab.zoomed = Some(target);
                            tab.focused_tile = target;
                            if let TileKind::Terminal(pid) = target {
                                tab.active_pane = pid;
                            }
                            self.set_toast("Tile maximized — Ctrl+Shift+M to restore the layout");
                        }
                    }
                }
                AppAction::SetDockMode(mode) => {
                    self.manager.update_settings(|s| s.dock_mode = mode);
                    self.set_toast(format!("Dock: {}", dock_mode_label(mode)));
                }
                AppAction::CycleDockMode => {
                    use ams_core::DockMode as D;
                    let next = match self.manager.settings().dock_mode {
                        D::Floating => D::Top,
                        D::Top => D::Rail,
                        D::Rail => D::Hidden,
                        D::Hidden => D::Floating,
                    };
                    self.manager.update_settings(|s| s.dock_mode = next);
                    self.set_toast(format!("Dock: {} · Ctrl+Shift+J to cycle", dock_mode_label(next)));
                }
                AppAction::EditorMirrorToOtherGroup(id) => {
                    if self.editor.mirror_to_other_group(id) {
                        self.editor.visible = true;
                        self.show_home = false;
                        self.editor_split = true;
                    }
                }
                AppAction::EditorToggleTimeSync => {
                    self.editor.sync_time = !self.editor.sync_time;
                    self.editor.sync_last = None;
                    self.set_toast(if self.editor.sync_time {
                        "Editors synced by timestamp — moving in one scrolls the other"
                    } else {
                        "Editor time sync off"
                    });
                }
                AppAction::ToggleSidebar => {
                    self.sidebar_visible = !self.sidebar_visible;
                    let v = self.sidebar_visible;
                    self.manager.update_settings(|s| s.sidebar_visible = v);
                }
                AppAction::SelectSidebarTab(tab) => {
                    if tab == SidebarTab::Sftp {
                        self.sftp_visible = true;
                    } else {
                        self.sidebar.active_tab = tab;
                        if !self.sidebar_visible {
                            self.sidebar_visible = true;
                            self.manager.update_settings(|s| s.sidebar_visible = true);
                        }
                    }
                }
                AppAction::ToggleSftpPanel => {
                    self.sftp_visible = !self.sftp_visible;
                }
                AppAction::ToggleHomeView(val) => {
                    self.show_home = val;
                    if !val {
                        self.clear_text_edit_focus(ctx);
                    }
                }
                AppAction::ReconnectSession(old_sid) => {
                    if self.reconnecting.contains(&old_sid) {
                        continue;
                    }
                    self.reconnect_at.remove(&old_sid);
                    let dead = self.manager.get_session(&old_sid).filter(|s| {
                        matches!(
                            s.status(),
                            ams_core::SessionStatus::Exited(_) | ams_core::SessionStatus::Error(_)
                        )
                    });
                    if let Some(sess) = dead {
                        let target = self
                            .tabs
                            .iter()
                            .find_map(|t| t.pane_of_session(&old_sid).map(|p| (t.id, p)));
                        match &sess.kind {
                            ams_core::SessionKind::Ssh {
                                host,
                                port,
                                username,
                                saved_id,
                            } => {
                                self.reconnecting.insert(old_sid.clone());
                                let req = OpenSshRequest {
                                    saved_id: saved_id.clone(),
                                    // A retry uses the latest saved address and username, including edits from the error card.
                                    host: saved_id.is_none().then(|| host.clone()),
                                    port: saved_id.is_none().then_some(*port),
                                    username: saved_id.is_none().then(|| username.clone()),
                                    password: None,
                                    key_path: None,
                                    passphrase: None,
                                    auth_method: None,
                                    cols: None,
                                    rows: None,
                                    title: None,
                                    strict_host_key: None,
                                    jump_host: None,
                                    jump_resolved: None,
                                    agent_forwarding: false,
                                    x11_forwarding: saved_id.is_some(),
                                };
                                self.spawn_ssh_inner(req, target, true, Some(old_sid));
                            }
                            ams_core::SessionKind::Local { shell, .. } => {
                                self.reconnecting.insert(old_sid.clone());
                                let hint = shell.hint();
                                let cwd = self.term_cwds.get(&old_sid).cloned();
                                if let Some(old) = self.manager.get_session(&old_sid).filter(|s| s.elevated()) {
                                    self.reconnecting.remove(&old_sid);
                                    self.spawn_local_as_admin(&hint, old.base_title(), target, cwd);
                                    continue;
                                }
                                self.spawn_local_inner(&hint, None, target, true, Some(old_sid), cwd);
                            }
                        }
                    }
                }
                AppAction::SetDockPos(pos) => {
                    if pos.is_none() {
                        self.dock_place = true;
                    }
                    self.manager.update_settings(|s| s.dock_pos = pos);
                }
                AppAction::DuplicateTab(idx) => {
                    if let Some(sid) = self.tabs.get(idx).and_then(|t| t.active_session_id()) {
                        self.open_session_like(&sid, None);
                    }
                }
                AppAction::CloseOtherTabs(keep_idx) => {
                    if keep_idx < self.tabs.len() {
                        let keep = self.tabs.remove(keep_idx);
                        let mut to_close = Vec::new();
                        let mut closed_tab_ids = Vec::new();
                        for t in self.tabs.drain(..) {
                            closed_tab_ids.push(t.id);
                            t.collect_session_ids(&mut to_close);
                        }
                        for id in closed_tab_ids {
                            self.tab_custom_titles.remove(&id);
                            if self
                                .renaming_tab
                                .as_ref()
                                .is_some_and(|(rid, _)| *rid == id)
                            {
                                self.renaming_tab = None;
                            }
                        }
                        self.tabs.push(keep);
                        self.active_tab_idx = 0;
                        let mgr = self.manager.clone();
                        self.runtime.spawn(async move {
                            for sid in to_close {
                                let _ = mgr.close_session(&sid).await;
                            }
                        });
                    }
                }
                AppAction::FocusSession(sid) => {
                    self.goto_session_terminal(&sid, ctx);
                }
                AppAction::CloseSession(sid) => {
                    if let Some(tab_idx) = self.tabs.iter().position(|t| {
                        let mut sids = Vec::new();
                        t.collect_session_ids(&mut sids);
                        sids.contains(&sid)
                    }) {
                        let tab = &mut self.tabs[tab_idx];
                        if tab.leaf_count() <= 1 {
                            self.close_tab(tab_idx);
                        } else {
                            let mut leaves = Vec::new();
                            tab.collect_leaves(&mut leaves);
                            if let Some((pid, _)) = leaves
                                .into_iter()
                                .find(|(_, s)| s.as_deref() == Some(&sid))
                            {
                                tab.close_pane(pid);
                                let mgr = self.manager.clone();
                                self.runtime.spawn(async move {
                                    let _ = mgr.close_session(&sid).await;
                                });
                            }
                        }
                    }
                }
                AppAction::TakeControl(sid) => {
                    let (manager, tx, ctx) = (self.manager.clone(), self.bg_tx.clone(), ctx.clone());
                    self.runtime.spawn(async move {
                        if let Err(err) = manager.take_control(&sid).await {
                            let _ = tx.send(BgMessage::ErrorToast(err.to_string()));
                            ctx.request_repaint();
                        }
                    });
                }
                AppAction::ClearTerminal(sid) => {
                    if let Some(sess) = self.manager.get_session(&sid) {
                        let clear_cmd = match sess.shell_type {
                            ShellType::Cmd => b"cls\r".as_slice(),
                            ShellType::PowerShell | ShellType::Pwsh => b"Clear-Host\r".as_slice(),
                            _ => b"\x0c".as_slice(),
                        };
                        let bytes = clear_cmd.to_vec();
                        self.runtime.spawn(async move {
                            let _ = sess.send_user_bytes(&bytes).await;
                        });
                    }
                }
                AppAction::ForgetKnownHost(id) => {
                    match ams_ssh::KnownHostsStore::load_default().forget(&id) {
                        Ok(true) => self.set_toast(format!("Forgot {id}. Its key will be trusted again on the next connection.")),
                        Ok(false) => {}
                        Err(e) => self.set_error_toast(format!("Could not update the trusted servers: {e}")),
                    }
                }
                AppAction::ToggleSessionLog(sid) => {
                    if let Some(stop) = self.recordings.remove(&sid) {
                        stop.store(true, std::sync::atomic::Ordering::Relaxed);
                        self.set_toast("Stopped recording the session");
                        continue;
                    }
                    let Some(sess) = self.manager.get_session(&sid) else { continue };
                    let title = sess.display_title();
                    let safe: String = title.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
                    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
                    let Some(path) = rfd::FileDialog::new()
                        .set_title("Record this session to…")
                        .set_file_name(format!("{safe}-{stamp}.log"))
                        .save_file()
                    else {
                        continue;
                    };
                    let path_buf = std::path::PathBuf::from(&path);
                    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    self.recordings.insert(sid.clone(), stop.clone());
                    let mut seq = sess.current_seq();
                    let header = format!(
                        "# AMS Term session log — {title} — {}\n",
                        chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
                    );
                    let tx = self.bg_tx.clone();
                    let sid_for_task = sid.clone();
                    self.runtime.spawn(async move {
                        use tokio::io::AsyncWriteExt;
                        let mut file = match tokio::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&path_buf)
                            .await
                        {
                            Ok(f) => f,
                            Err(e) => {
                                let _ = tx.send(BgMessage::RecordingFailed(
                                    sid_for_task,
                                    format!("Cannot write {}: {e}", path_buf.display()),
                                ));
                                return;
                            }
                        };
                        let _ = file.write_all(header.as_bytes()).await;
                        loop {
                            tokio::time::sleep(Duration::from_millis(400)).await;
                            let done = stop.load(std::sync::atomic::Ordering::Relaxed);
                            let slice = sess.read_output_since(seq, 4 * 1024 * 1024, true);
                            seq = slice.next_seq;
                            if !slice.text.is_empty() {
                                let _ = file.write_all(slice.text.as_bytes()).await;
                            }
                            if done {
                                break;
                            }
                        }
                    });
                    self.set_toast(format!("Recording this session to {}", path.display()));
                }
                AppAction::ExportTerminalLog(sid) => {
                    if let Some(sess) = self.manager.get_session(&sid) {
                        let snap = sess.read_screen(10_000);
                        let mut text = String::new();
                        if let Some(ref tail) = snap.scrollback_tail {
                            for line in tail {
                                text.push_str(line);
                                text.push('\n');
                            }
                        }
                        for line in &snap.lines {
                            text.push_str(line);
                            text.push('\n');
                        }
                        let default_name = format!(
                            "ams-term-{}.log",
                            sess.display_title()
                                .chars()
                                .map(|c| if c.is_alphanumeric() { c } else { '_' })
                                .collect::<String>()
                        );
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name(&default_name)
                            .save_file()
                        {
                            match std::fs::write(&path, text) {
                                Ok(()) => self.set_toast(format!(
                                    "Exported log to {}",
                                    path.display()
                                )),
                                Err(e) => self.set_error_toast(format!("Export failed: {e}")),
                            }
                        }
                    }
                }
                AppAction::CopyText { text, toast } => {
                    self.copy_to_clipboard(&text, Some(&toast));
                }
                AppAction::SetPermissionMode(mode) => {
                    self.manager.set_permission_mode(mode);
                    self.set_toast(format!("AI mode: {}", mode.label()));
                }
                AppAction::SetRequireToken(req) => {
                    self.manager
                        .update_settings(|s| s.agent_require_token = req);
                }
                AppAction::SwitchTheme(th) => {
                    self.theme_override = None;
                    self.manager.update_settings(|s| s.theme = th);
                    let app_theme = AppTheme::from_name(th);
                    app_theme.apply_egui_visuals(ctx);
                    self.last_theme = Some(th);
                }
                AppAction::CycleTheme => {
                    let cur = self.theme_override.unwrap_or(self.manager.settings().theme);
                    let next = cur.next();
                    self.theme_override = None;
                    self.manager.update_settings(|s| s.theme = next);
                    AppTheme::from_name(next).apply_egui_visuals(ctx);
                    self.last_theme = Some(next);
                    self.set_toast(format!("Theme: {}", next.label()));
                }
                AppAction::SwitchIconPack(pack) => {
                    self.icon_override = None;
                    self.manager.update_settings(|s| s.icon_pack = pack);
                    self.atlas.ensure_loaded_pack(ctx, pack);
                    self.set_toast(format!("Icons: {}", pack.label()));
                }
                AppAction::AdjustFontSize(delta) => {
                    self.manager.update_settings(|s| {
                        s.font_size = (s.font_size + delta).clamp(9.0, 32.0);
                    });
                    let size = self.manager.settings().font_size;
                    self.set_toast(format!("Font size {size:.0} pt"));
                }
                AppAction::AdjustEditorFontSize(delta) => {
                    self.manager.update_settings(|s| {
                        s.editor_font_size = (s.editor_font_size + delta).clamp(9.0, 28.0);
                    });
                    let size = self.manager.settings().editor_font_size;
                    self.set_toast(format!("Editor font size {size:.0} pt"));
                }
                AppAction::ResetEditorFontSize => {
                    self.manager.update_settings(|s| s.editor_font_size = 13.0);
                    self.set_toast("Editor font size 13 pt");
                }
                AppAction::EditorGotoSession(sid) => {
                    let found = self.tabs.iter().position(|t| {
                        let mut ids = Vec::new();
                        t.collect_session_ids(&mut ids);
                        ids.contains(&sid)
                    });
                    match found {
                        Some(idx) => {
                            self.active_tab_idx = idx;
                            self.show_home = false;
                            let pid = self.tabs[idx]
                                .pane_of_session(&sid)
                                .unwrap_or(self.tabs[idx].active_pane);
                            self.tabs[idx].active_pane = pid;
                            self.tabs[idx].focused_tile = TileKind::Terminal(pid);
                            if !self.editor_split {
                                self.editor.visible = false;
                            } else {
                                self.editor_focus = false;
                            }
                            self.manager.set_active_session_id(Some(sid));
                            self.clear_text_edit_focus(ctx);
                        }
                        None => self.set_error_toast("That session is no longer open"),
                    }
                }
                AppAction::EditorMoveToOtherGroup(id) => {
                    self.editor.move_to_other_group(id);
                    self.editor.visible = true;
                    self.show_home = false;
                    self.editor_focus = true;
                    if !self.tabs.is_empty() {
                        let idx = self.active_tab_idx.min(self.tabs.len() - 1);
                        if self.editor_split {
                            self.tabs[idx].focused_tile = if self.editor.focus_group == 1 {
                                TileKind::EditorSide
                            } else {
                                TileKind::Editor
                            };
                        }
                    }
                }
                AppAction::EditorToggleSplit => {
                    self.editor_split = !self.editor_split;
                    if !self.editor.docs.is_empty() {
                        self.editor.visible = true;
                        self.show_home = false;
                        self.editor_focus = true;
                        if !self.tabs.is_empty() {
                            let idx = self.active_tab_idx.min(self.tabs.len() - 1);
                            self.tabs[idx].focused_tile = if self.editor_split {
                                TileKind::Editor
                            } else {
                                TileKind::Terminal(self.tabs[idx].active_pane)
                            };
                        }
                    }
                    if self.editor_split && self.tabs.is_empty() {
                        self.set_toast("Open a terminal to see it next to the editor");
                    }
                }
                AppAction::ResetFontSize => {
                    self.manager.update_settings(|s| s.font_size = 14.0);
                    self.set_toast("Font size 14 pt".to_string());
                }
                AppAction::OpenSearchOverlay => {
                    self.sidebar.sftp.has_focus = false;
                    self.search_overlay.open = true;
                    self.search_overlay.just_opened = true;
                }
                AppAction::GuideDone => {
                    let v = env!("CARGO_PKG_VERSION").to_string();
                    self.manager.update_settings(|s| {
                        s.onboarded = true;
                        s.last_seen_version = v.clone();
                    });
                }
                AppAction::ClearCommandHistory => match self.command_history.clear() {
                    Ok(()) => self.set_toast("Remembered commands deleted".to_string()),
                    Err(e) => self.set_toast(format!("Could not delete the remembered commands: {e}")),
                },
                AppAction::TourDone => {
                    // The tour leads to "What's new", so that one doesn't come up as well.
                    let v = env!("CARGO_PKG_VERSION").to_string();
                    self.manager.update_settings(|s| {
                        s.onboarded = true;
                        s.last_seen_version = v.clone();
                        s.tour_seen = crate::tour::TOUR_VERSION;
                    });
                }
                AppAction::OpenGuide(kind) => {
                    self.settings_modal.open = false;
                    self.sidebar.sftp.has_focus = false;
                    match kind {
                        crate::welcome::GuideKind::Tour => self.tour = Some(crate::tour::TourState::new(false)),
                        crate::welcome::GuideKind::WhatsNew => self.whats_new = true,
                    }
                }
                AppAction::CheckForUpdates => self.check_for_updates(true),
                AppAction::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
                AppAction::OpenFolder(path) => {
                    let _ = std::fs::create_dir_all(&path);
                    let _ = std::process::Command::new("explorer.exe").arg(&path).spawn();
                }
                AppAction::OpenSettingsModal => {
                    self.sidebar.sftp.has_focus = false;
                    self.settings_modal.open = true;
                }
                AppAction::OpenAgentSettings => {
                    self.sidebar.sftp.has_focus = false;
                    self.settings_modal.open = true;
                    self.settings_modal.tab = crate::modals::SettingsTab::Agents;
                    self.settings_modal.search.clear();
                }
                AppAction::ReloadConfig => match self.manager.reload_config() {
                    Ok(r) if r.partly_read.is_empty() => self.set_toast(format!("Reloaded settings, {} sessions and {} snippets", r.saved_sessions, r.snippets)),
                    Ok(r) => self.set_error_toast(format!("Reloaded, but some values could not be read in {}", r.partly_read.join(", "))),
                    Err(e) => self.set_error_toast(e.to_string()),
                },
                AppAction::OpenCommandPalette => {
                    self.sidebar.sftp.has_focus = false;
                    self.command_palette.open = !self.command_palette.open;
                    self.command_palette.just_opened = self.command_palette.open;
                    self.command_palette.query.clear();
                }
                AppAction::CloseModals => {
                    self.session_editor = None;
                    self.snippet_editor = None;
                    self.snippet_prompt = None;
                    self.command_palette.open = false;
                    self.settings_modal.open = false;
                    self.search_overlay.open = false;
                }
            }
        }
    }

    fn trigger_sftp_list(&mut self, session_id: SessionId, path: String) {
        self.trigger_sftp_list_inner(session_id, path, false);
    }

    fn trigger_sftp_list_inner(&mut self, session_id: SessionId, path: String, from_follow: bool) {
        let Some(sess) = self.manager.get_session(&session_id) else {
            return;
        };
        let Some(sftp) = sess.sftp() else {
            return;
        };
        self.sidebar.sftp.loading = true;
        if !from_follow {
            self.sidebar.sftp.error = None;
        }
        let is_dot = path == ".";
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let (resolved, resolved_home) = match sftp.canonicalize(&path).await {
                Ok(p) => (p.clone(), if is_dot { Some(p) } else { None }),
                Err(_) => (path.clone(), None),
            };
            match sftp.list_dir(&resolved).await {
                Ok(entries) => {
                    let _ = tx.send(BgMessage::SftpListed {
                        session_id,
                        path: resolved,
                        entries,
                        resolved_home,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::SftpError {
                        session_id,
                        error: e.to_string(),
                        from_follow,
                    });
                }
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn sync_sftp_follow(&mut self, ctx: &egui::Context) {
        if !self.sftp_visible
            || !self.manager.settings().sftp_follow_terminal
            || self.sidebar.is_sftp_editing_path()
        {
            return;
        }
        let Some(sid) = self.active_session_id() else {
            return;
        };
        if self.sidebar.sftp.bound_session_id.as_deref() != Some(sid.as_str()) {
            return;
        }
        let Some(sess) = self.manager.get_session(&sid) else {
            return;
        };
        if sess.sftp().is_none() {
            return;
        }
        let Some(raw_cwd) = sess.detected_cwd() else {
            return;
        };
        let Some(target) = resolve_remote_cwd(&raw_cwd, self.sidebar.sftp.home_dir.as_deref())
        else {
            return;
        };
        if self.sidebar.sftp.last_followed_cwd.as_deref() == Some(target.as_str()) {
            return;
        }
        if target == self.sidebar.sftp.current_path {
            self.sidebar.sftp.last_followed_cwd = Some(target);
            return;
        }
        if self.sidebar.sftp.loading {
            self.sidebar.sftp.pending_follow_path = Some(target.clone());
            self.sidebar.sftp.last_followed_cwd = Some(target);
            return;
        }
        if self
            .sidebar
            .sftp
            .last_follow_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(120))
        {
            ctx.request_repaint_after(Duration::from_millis(120));
            return;
        }
        self.sidebar.sftp.last_followed_cwd = Some(target.clone());
        self.sidebar.sftp.last_follow_at = Some(Instant::now());
        self.trigger_sftp_list_inner(sid, target, true);
    }

    fn handle_global_shortcuts(&mut self, ctx: &egui::Context, actions: &mut Vec<AppAction>) {
        // While Settings is waiting for a new shortcut, or a blocking modal is open, skip globals.
        if self.settings_modal.capturing.is_some()
            || !self.host_key_queue.is_empty()
            || self.snippet_prompt.is_some()
            || self.tour.is_some()
            || self.whats_new
        {
            return;
        }
        // An open menu takes the Escape for itself.
        let escape_closes = ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && !egui::Popup::is_any_open(ctx)
            && (self.session_editor.is_some()
                || self.snippet_editor.is_some()
                || self.settings_modal.open
                || self.command_palette.open
                || self.search_overlay.open);
        if escape_closes {
            actions.push(AppAction::CloseModals);
            return;
        }

        let editor_on = self.editor.is_active()
            && !self.show_home
            && (!self.editor_split || self.tabs.is_empty() || self.editor_focus);

        // Zoom keys act on whichever surface has focus (fixed, not rebindable).
        ctx.input(|i| {
            let m = i.modifiers;
            if m.ctrl && !m.alt && !m.shift {
                if i.key_pressed(egui::Key::Equals) || i.key_pressed(egui::Key::Plus) {
                    actions.push(if editor_on {
                        AppAction::AdjustEditorFontSize(1.0)
                    } else {
                        AppAction::AdjustFontSize(1.0)
                    });
                } else if i.key_pressed(egui::Key::Minus) {
                    actions.push(if editor_on {
                        AppAction::AdjustEditorFontSize(-1.0)
                    } else {
                        AppAction::AdjustFontSize(-1.0)
                    });
                } else if i.key_pressed(egui::Key::Num0) {
                    actions.push(if editor_on {
                        AppAction::ResetEditorFontSize
                    } else {
                        AppAction::ResetFontSize
                    });
                }
            }
        });

        // While the editor has focus it owns its own Ctrl+ keys (save, find, close…).
        if editor_on {
            let owned = ctx.input(|i| {
                i.modifiers.ctrl
                    && !i.modifiers.alt
                    && [
                        egui::Key::W,
                        egui::Key::F,
                        egui::Key::S,
                        egui::Key::H,
                        egui::Key::G,
                        egui::Key::D,
                        egui::Key::Slash,
                    ]
                    .iter()
                    .any(|k| i.key_pressed(*k))
            });
            if owned {
                return;
            }
        }

        let hits = crate::keymap::poll(ctx, &self.manager.settings().keybindings);
        let mut tab_switched = false;
        for id in hits {
            tab_switched |= self.run_command(&id, actions);
        }
        if tab_switched {
            let sid = self.active_session_id();
            self.manager.set_active_session_id(sid);
            self.clear_text_edit_focus(ctx);
        }
    }

    /// Executes a bound command. Returns true when the active tab changed.
    fn run_command(&mut self, id: &str, actions: &mut Vec<AppAction>) -> bool {
        let n = self.tabs.len();
        if let Some(digit) = id.strip_prefix("tab.").and_then(|d| d.parse::<usize>().ok()) {
            if n == 0 {
                return false;
            }
            let idx = if digit == 9 { n - 1 } else { digit - 1 };
            if idx < n {
                self.active_tab_idx = idx;
                self.show_home = false;
                return true;
            }
            return false;
        }
        if let Some(sn_id) = id.strip_prefix("snippet:") {
            if let Some(sn) = self.manager.snippets().into_iter().find(|s| s.id == sn_id) {
                actions.push(AppAction::RunSnippet {
                    command: sn.command,
                    send_enter: sn.send_enter,
                    broadcast: false,
                });
            }
            return false;
        }
        match id {
            "tab.next" if n > 1 => {
                self.active_tab_idx = (self.active_tab_idx + 1) % n;
                self.show_home = false;
                return true;
            }
            "tab.prev" if n > 1 => {
                self.active_tab_idx = if self.active_tab_idx == 0 { n - 1 } else { self.active_tab_idx - 1 };
                self.show_home = false;
                return true;
            }
            "tab.new" => actions.push(AppAction::OpenLocalShell {
                shell: "powershell".to_string(),
                title: None,
            }),
            "session.reconnect" => {
                if let Some(sid) = self.active_session_id() {
                    actions.push(AppAction::ReconnectSession(sid));
                }
            }
            "tab.duplicate" if n > 0 => actions.push(AppAction::DuplicateTab(self.active_tab_idx)),
            "tab.close" => {
                if let Some(sid) = self.active_session_id() {
                    actions.push(AppAction::CloseSession(sid));
                }
            }
            "home" => actions.push(AppAction::ToggleHomeView(!self.show_home)),
            "pane.split_h" => actions.push(AppAction::SplitActivePane(SplitDir::Horizontal)),
            "pane.split_v" => actions.push(AppAction::SplitActivePane(SplitDir::Vertical)),
            "broadcast" => actions.push(AppAction::ToggleMultiExec),
            "panel.sessions" | "panel.snippets" | "panel.tunnels" | "panel.ai" => {
                let tab = match id {
                    "panel.sessions" => SidebarTab::Sessions,
                    "panel.snippets" => SidebarTab::Snippets,
                    "panel.tunnels" => SidebarTab::Tunnels,
                    _ => SidebarTab::AiHub,
                };
                let showing = self.sidebar_visible && self.sidebar.active_tab == tab;
                actions.push(if showing {
                    AppAction::ToggleSidebar
                } else {
                    AppAction::SelectSidebarTab(tab)
                });
            }
            "palette" => actions.push(AppAction::OpenCommandPalette),
            "sidebar.toggle" => actions.push(AppAction::ToggleSidebar),
            "sftp.toggle" => actions.push(AppAction::ToggleSftpPanel),
            "find.terminal" => actions.push(AppAction::OpenSearchOverlay),
            "settings" => actions.push(AppAction::OpenSettingsModal),
            "file.open" => actions.push(AppAction::EditorOpenLocalDialog),
            "editor.toggle" => {
                if self.editor.docs.is_empty() {
                    self.set_toast("No files open in the editor");
                } else {
                    actions.push(if self.editor.is_active() && !self.show_home {
                        AppAction::EditorHide
                    } else {
                        AppAction::EditorShow
                    });
                }
            }
            "tile.zoom" => {
                actions.push(AppAction::ToggleZoomTile(None));
            }
            "pane.to_tab" => {
                if let Some(tab) = self.tabs.get(self.active_tab_idx) {
                    actions.push(AppAction::PaneToNewTab(tab.active_pane));
                }
            }
            "dock.cycle" => {
                actions.push(AppAction::CycleDockMode);
            }
            "editor.side" => {
                if let Some(d) = self.editor.docs.get(self.editor.active) {
                    actions.push(AppAction::EditorMoveToOtherGroup(d.id));
                } else {
                    self.set_toast("No files open in the editor");
                }
            }
            "editor.split" => {
                if self.editor.docs.is_empty() {
                    self.set_toast("No files open in the editor");
                } else {
                    actions.push(AppAction::EditorToggleSplit);
                }
            }
            "tile.focus_left" | "tile.focus_right" | "tile.focus_up" | "tile.focus_down" => {
                if !self.show_home && n > 0 {
                    let (dx, dy) = match id {
                        "tile.focus_left" => (-1, 0),
                        "tile.focus_right" => (1, 0),
                        "tile.focus_up" => (0, -1),
                        _ => (0, 1),
                    };
                    let idx = self.active_tab_idx.min(n - 1);
                    let cur = self.tabs[idx].focused_tile;
                    if let Some(next) = spatial_neighbor(&self.last_tile_rects, &cur, dx, dy) {
                        self.tabs[idx].focused_tile = next;
                        match next {
                            TileKind::Terminal(pid) => {
                                self.tabs[idx].active_pane = pid;
                                self.editor_focus = false;
                                self.sidebar.sftp.has_focus = false;
                                return true;
                            }
                            TileKind::Editor | TileKind::EditorSide => {
                                self.editor_focus = true;
                                self.sidebar.sftp.has_focus = false;
                                self.editor.focus_group_tab(u8::from(next == TileKind::EditorSide));
                                if let Some(d) = self.editor.docs.get_mut(self.editor.active) {
                                    d.want_focus = true;
                                }
                            }
                            TileKind::Files => {
                                self.editor_focus = false;
                                self.sidebar.sftp.has_focus = true;
                            }
                            TileKind::Sessions => {
                                self.editor_focus = false;
                                self.sidebar.sftp.has_focus = false;
                            }
                        }
                    }
                }
            }
            "tile.swap_left" | "tile.swap_right" | "tile.swap_up" | "tile.swap_down" => {
                if !self.show_home && n > 0 {
                    let (dx, dy) = match id {
                        "tile.swap_left" => (-1, 0),
                        "tile.swap_right" => (1, 0),
                        "tile.swap_up" => (0, -1),
                        _ => (0, 1),
                    };
                    let idx = self.active_tab_idx.min(n - 1);
                    let cur = self.tabs[idx].focused_tile;
                    if let Some(next) = spatial_neighbor(&self.last_tile_rects, &cur, dx, dy) {
                        let _ = self.tabs[idx].tiles.swap_tiles(&cur, &next);
                    }
                }
            }
            _ => {}
        }
        false
    }
}

impl AmsTermApp {
    /// Per-tab panels: the visibility flags are global for the rest of the
    /// code, so record them into the active tab every frame and swap them in
    /// from the tab's record when the active tab changes. A brand-new tab
    /// inherits whatever is open at the moment.
    fn sync_tab_panels(&mut self) {
        if self.tabs.is_empty() {
            self.panels_tab_id = None;
            return;
        }
        let idx = self.active_tab_idx.min(self.tabs.len() - 1);
        let id = self.tabs[idx].id;
        if self.panels_tab_id != Some(id) {
            if let Some(p) = self.tabs[idx].panels {
                self.sidebar_visible = p.sessions;
                self.sftp_visible = p.files;
                self.editor.visible = p.editor;
            }
            self.panels_tab_id = Some(id);
        }
        self.tabs[idx].panels = Some(TabPanels {
            sessions: self.sidebar_visible,
            files: self.sftp_visible,
            editor: self.editor.visible,
        });
    }

    /// Moves every terminal of tab `from` into tab `into`, beside its terminals,
    /// and closes the emptied tab (its sessions keep running in the joined tab).
    fn join_tabs(&mut self, from: usize, into: usize) {
        if from == into || from >= self.tabs.len() || into >= self.tabs.len() {
            return;
        }
        let Some(group) = self.tabs[from].tiles.terminals_only() else { return };
        let (n_from, n_into) = (group.terminal_count(), self.tabs[into].tiles.terminal_count());
        let src = self.tabs.remove(from);
        let into = if from < into { into - 1 } else { into };
        self.tab_custom_titles.remove(&src.id);
        let tab = &mut self.tabs[into];
        tab.zoomed = None;
        let ratio = n_into as f32 / (n_into + n_from).max(1) as f32;
        tab.tiles.attach_beside_terminals(group, SplitDir::Horizontal, ratio);
        tab.pane_sessions.extend(src.pane_sessions);
        tab.active_pane = src.active_pane;
        tab.focused_tile = TileKind::Terminal(src.active_pane);
        self.active_tab_idx = into;
        self.show_home = false;
        self.editor_focus = false;
        let sid = self.active_session_id();
        self.manager.set_active_session_id(sid);
        self.set_toast(format!(
            "Joined {n_from} terminal{} into this tab — drag a pane header out to rearrange",
            if n_from == 1 { "" } else { "s" }
        ));
    }

    /// Takes terminal `pid` out of tab `tab_idx` into a new tab right after it
    /// (its session keeps running). The opposite of joining tabs.
    fn pane_to_new_tab(&mut self, tab_idx: usize, pid: PaneId) {
        if tab_idx >= self.tabs.len() || self.tabs[tab_idx].leaf_count() <= 1 {
            return;
        }
        let sid = self.tabs[tab_idx].find_session(pid);
        if !self.tabs[tab_idx].close_pane(pid) {
            return;
        }
        let id = self.alloc_tab_id();
        let mut tab = TabWorkspace::new(id, pid, sid.clone());
        // The new tab opens with just its terminal; panels can be shown there later.
        tab.panels = Some(TabPanels { sessions: self.sidebar_visible, files: false, editor: false });
        self.tabs.insert(tab_idx + 1, tab);
        self.active_tab_idx = tab_idx + 1;
        self.show_home = false;
        self.editor_focus = false;
        self.manager.set_active_session_id(sid);
        self.set_toast("Moved to a new tab — drop its tab on another to join them again");
    }

    /// Panes whose session no longer exists (closed from the sidebar, by an agent, …)
    /// leave the layout instead of staying as empty islands; a tab left without
    /// terminals closes. Panes still waiting for a session (`None`) are kept.
    fn prune_gone_panes(&mut self) {
        let mut i = 0;
        while i < self.tabs.len() {
            let mut leaves = Vec::new();
            self.tabs[i].collect_leaves(&mut leaves);
            let gone: Vec<PaneId> = leaves
                .iter()
                .filter(|(_, s)| {
                    s.as_ref().is_some_and(|sid| {
                        self.manager.get_session(sid).is_none() && !self.reconnecting.contains(sid)
                    })
                })
                .map(|(p, _)| *p)
                .collect();
            if gone.is_empty() {
                i += 1;
                continue;
            }
            if gone.len() >= leaves.len() {
                self.close_tab(i);
                continue;
            }
            for pid in gone {
                self.tabs[i].close_pane(pid);
            }
            i += 1;
        }
    }

    /// A tab dragged out of an editor and dropped on the workspace: onto an
    /// editor's centre it joins that editor; anywhere else it becomes the side
    /// editor docked there (or, if it's the main editor's only tab, the main
    /// editor itself moves there).
    fn dock_torn_tab(&mut self, tab_idx: usize, doc_id: u64, drop: DropTarget) {
        use crate::tiling::DropZone;
        let Some(group) = self.editor.docs.iter().find(|d| d.id == doc_id).map(|d| d.group) else {
            return;
        };
        self.editor_focus = true;
        match drop {
            DropTarget::OnTile { target: TileKind::Editor, zone: DropZone::Swap } => {
                if group == 1 {
                    self.editor.move_to_other_group(doc_id);
                }
                return;
            }
            DropTarget::OnTile { target: TileKind::EditorSide, zone: DropZone::Swap } => {
                if group == 0 {
                    self.editor.move_to_other_group(doc_id);
                }
                return;
            }
            _ => {}
        }
        let main_alone = group == 0 && self.editor.docs.iter().filter(|d| d.group == 0).count() == 1;
        let tile = if main_alone {
            TileKind::Editor
        } else {
            if group == 0 {
                self.editor.move_to_other_group(doc_id);
            }
            let tiles = &mut self.tabs[tab_idx].tiles;
            if !tiles.contains(&TileKind::EditorSide)
                && !tiles.split_tile(&TileKind::Editor, SplitDir::Horizontal, TileKind::EditorSide, false, 0.5)
            {
                tiles.dock_at_root(SplitDir::Horizontal, TileKind::EditorSide, false, 0.5);
            }
            TileKind::EditorSide
        };
        if self.tabs[tab_idx].tiles.move_tile(&tile, &drop, 0.4) {
            self.tabs[tab_idx].focused_tile = tile;
        }
        self.editor.focus_group_tab(u8::from(tile == TileKind::EditorSide));
    }

    fn dock_state(&self, settings: &ams_core::AppSettings, place: bool) -> DockState {
        DockState {
            sidebar_visible: self.sidebar_visible,
            sidebar_tab: self.sidebar.active_tab,
            sftp_visible: self.sftp_visible,
            editor_docs: self.editor.docs.len(),
            editor_visible: self.editor.is_active(),
            multi_exec: self.multi_exec,
            has_ssh: !self.show_home
                && self
                    .active_session_id()
                    .and_then(|sid| self.manager.get_session(&sid))
                    .is_some_and(|s| matches!(s.kind, ams_core::SessionKind::Ssh { .. })),
            pane_count: if self.show_home {
                0
            } else {
                self.tabs
                    .get(self.active_tab_idx)
                    .map(|t| t.leaf_count())
                    .unwrap_or(0)
            },
            opacity: 1.0,
            scale: bar_scale(settings.dock_scale),
            saved_pos: settings.dock_pos,
            place,
        }
    }

    fn render_ui(&mut self, ui: &mut egui::Ui) {
        let _cpu = CpuTimer(Instant::now());
        let ctx = ui.ctx().clone();
        self.sync_tab_panels();
        if let Some((target, last, dts)) = &mut self.bench {
            dts.push(last.elapsed().as_secs_f32() * 1000.0);
            *last = Instant::now();
            ctx.request_repaint();
            if dts.len() >= *target {
                let mut v: Vec<f32> = dts.iter().skip(30).copied().collect();
                if !v.is_empty() {
                    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    let p = |q: f32| v[((v.len() - 1) as f32 * q) as usize];
                    eprintln!(
                        "AMS_BENCH frames={} p50={:.1}ms p95={:.1}ms max={:.1}ms",
                        v.len(), p(0.5), p(0.95), v[v.len() - 1]
                    );
                }
                let mut c: Vec<f32> = CPU_MS.with(|c| c.borrow().iter().skip(30).copied().collect());
                c.sort_by(|a, b| a.partial_cmp(b).unwrap());
                if !c.is_empty() {
                    let q = |f: f32| c[((c.len() - 1) as f32 * f) as usize];
                    eprintln!("AMS_BENCH ui_cpu p50={:.2}ms p95={:.2}ms max={:.2}ms", q(0.5), q(0.95), c[c.len() - 1]);
                }
                std::process::exit(0);
            }
        }
        self.drain_background();
        self.sync_external_sessions();
        self.prune_gone_panes();

        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        for (idx, tab) in self.tabs.iter().enumerate() {
            let hidden = minimized || self.show_home || idx != self.active_tab_idx;
            let mut sids = Vec::new();
            tab.collect_session_ids(&mut sids);
            for sid in sids {
                if let Some(s) = self.manager.get_session(&sid) {
                    s.terminal.set_hidden(hidden);
                    s.terminal.clear_wakeup_pending();
                }
            }
        }

        self.frame_count = self.frame_count.saturating_add(1);
        crate::fonts::atlas_generation(&ctx); // Every frame, so a reset is never missed.
        let settings = self.manager.settings();
        // Island spacing glides to a new value instead of jumping.
        crate::columns::set_gap(ctx.animate_value_with_time(
            egui::Id::NULL.with("ams_island_gap"),
            settings.island_gap.clamp(4.0, 24.0),
            0.18,
        ));
        let active_icon_pack = self.icon_override.unwrap_or(settings.icon_pack);
        self.atlas.ensure_loaded_pack(&ctx, active_icon_pack);
        // Also needed by the icon-style menu in the status bar; loaded once, then free.
        self.atlas.ensure_previews_loaded(&ctx);
        let active_theme_name = self.theme_override.unwrap_or(settings.theme);
        if self.last_theme != Some(active_theme_name) {
            let t = AppTheme::from_name(active_theme_name);
            t.apply_egui_visuals(&ctx);
            self.last_theme = Some(active_theme_name);
        }
        if self.last_font_family != settings.font_family {
            install_fonts(&ctx, &settings.font_family);
            self.last_font_family = settings.font_family.clone();
        }
        let solid_theme = AppTheme::from_name(active_theme_name);
        // Islands, terminal, editor, modals, menus and dock always stay 100% opaque;
        // only the ambient backdrop behind them blurs desktop windows or adjusts tint.
        let os_see_through = settings.backdrop_opacity < 0.995;
        let glass = os_see_through && settings.frosted_glass;
        let want_glass = (glass, solid_theme.is_dark_ui);
        if self.applied_glass != Some(want_glass) || (glass && self.frame_count <= 4) {
            if crate::winfx::set_frosted_backdrop(glass, solid_theme.is_dark_ui) {
                self.applied_glass = Some(want_glass);
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        let backdrop_alpha = if glass {
            settings.backdrop_opacity.clamp(0.18, 1.0)
        } else {
            settings.backdrop_opacity.clamp(0.20, 1.0)
        };
        let theme = solid_theme.clone();
        self.atlas.set_vector_tint(if theme.is_dark_ui {
            Color32::from_rgb(0xC9, 0xD1, 0xDE)
        } else {
            Color32::from_rgb(0x45, 0x4D, 0x5C)
        });

        if let Some((_, at)) = &self.toast
            && at.elapsed() > Duration::from_millis(3200)
        {
            self.toast = None;
        }

        self.autosave_workspace();
        let mut actions = Vec::new();
        self.run_ssh_restores(&mut actions);
        self.handle_global_shortcuts(&ctx, &mut actions);

        // Files dropped onto the window open in the built-in editor.
        let dropped: Vec<String> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_string_lossy().into_owned())
                .collect()
        });
        if !dropped.is_empty() {
            // Dropping on an SSH terminal (not the editor) asks whether to upload or open.
            let ssh_target = if self.editor.visible || self.show_home {
                None
            } else {
                self.active_session_id()
                    .and_then(|sid| self.manager.get_session(&sid))
                    .filter(|s| s.sftp().is_some())
            };
            let dir = ssh_target.as_ref().and_then(|s| {
                let sftp = &self.sidebar.sftp;
                if sftp.bound_session_id.as_deref() == Some(s.id.as_str())
                    && sftp.current_path.starts_with('/')
                {
                    Some(sftp.current_path.clone())
                } else {
                    sftp.home_dir.clone()
                }
            });
            match (ssh_target, dir) {
                (Some(sess), Some(remote_dir)) => {
                    self.pending_drop = Some(PendingDrop {
                        session_id: sess.id.clone(),
                        host: sess.display_title(),
                        remote_dir,
                        files: dropped,
                    });
                }
                _ => actions.extend(dropped.into_iter().map(AppAction::EditorOpenLocal)),
            }
        }

        // ====================================================================
        // 0. Ambient canvas backdrop (painted behind rails & floating islands)
        // ====================================================================
        let has_ambient = settings.backdrop_style != ams_core::BackdropStyle::Solid;
        if settings.backdrop_style == ams_core::BackdropStyle::Custom {
            let cb = &*crate::backdrop::for_theme(&settings.custom_backdrop, &solid_theme);
            let t = ctx.input(|i| i.time);
            crate::backdrop::paint(
                &ctx.layer_painter(egui::LayerId::background()),
                ctx.content_rect(),
                cb,
                t,
                backdrop_alpha,
            );
            // Lava-lamp motion, only while the window is in front.
            let (focused, minimized) = ctx.input(|i| {
                let v = i.viewport();
                (v.focused.unwrap_or(true), v.minimized.unwrap_or(false))
            });
            if cb.motion > 0.001 && focused && !minimized {
                ctx.request_repaint_after(crate::backdrop::frame_time(cb));
            }
        } else if has_ambient {
            let need_tex = self.backdrop_tex.as_ref().is_none_or(|(st, dark, _)| {
                *st != settings.backdrop_style || *dark != solid_theme.is_dark_ui
            });
            if need_tex {
                let img = crate::theme::generate_backdrop_image(
                    settings.backdrop_style,
                    solid_theme.is_dark_ui,
                );
                let tex = ctx.load_texture(
                    "ams_ambient_backdrop",
                    img,
                    egui::TextureOptions::LINEAR,
                );
                self.backdrop_tex = Some((settings.backdrop_style, solid_theme.is_dark_ui, tex));
            }
            if let Some((_, _, tex)) = &self.backdrop_tex {
                let a = backdrop_alpha;
                // The light images are cool grey: tint them with the theme's own background.
                let tint = if solid_theme.is_dark_ui {
                    Color32::WHITE
                } else {
                    let c = solid_theme.bg_rail;
                    let top = f32::from(c.r().max(c.g()).max(c.b()));
                    let k = |v: u8| (f32::from(v) / top * 255.0) as u8;
                    Color32::from_rgb(k(c.r()), k(c.g()), k(c.b()))
                };
                ctx.layer_painter(egui::LayerId::background()).image(
                    tex.id(),
                    ctx.content_rect(),
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    tint.gamma_multiply(a),
                );
            }
        }
        // The islands' drop shadows darken the gaps of the workspace, which left the
        // backdrop under the tab bar (and just below it) as a lighter band. Dim that
        // strip by the same amount and fade it out where the shadows take over.
        if has_ambient && solid_theme.is_dark_ui && !self.show_home {
            let top_h = top_bar_height(&settings);
            let screen = ctx.content_rect();
            let dim = Color32::from_black_alpha((92.0 * backdrop_alpha) as u8);
            let solid_end = screen.top() + top_h + 18.0;
            let fade_end = solid_end + 24.0;
            let painter = ctx.layer_painter(egui::LayerId::background());
            painter.rect_filled(
                Rect::from_min_max(screen.min, Pos2::new(screen.right(), solid_end)),
                CornerRadius::ZERO,
                dim,
            );
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(Pos2::new(screen.left(), solid_end), dim);
            mesh.colored_vertex(Pos2::new(screen.right(), solid_end), dim);
            mesh.colored_vertex(Pos2::new(screen.right(), fade_end), Color32::TRANSPARENT);
            mesh.colored_vertex(Pos2::new(screen.left(), fade_end), Color32::TRANSPARENT);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(egui::Shape::mesh(mesh));
        }
        let rail_fill = if has_ambient {
            Color32::TRANSPARENT
        } else {
            with_alpha(solid_theme.bg_rail, backdrop_alpha)
        };

        // ====================================================================
        // 1. Top bar: brand · tabs · layout · command
        // ====================================================================
        let dock_mode = settings.dock_mode;
        let compact_chrome = dock_mode != ams_core::DockMode::Floating;
        let tab_strip_h = top_bar_height(&settings);
        let ds = bar_scale(settings.dock_scale);
        let ts = bar_scale(settings.top_bar_scale);
        let rail_size = (46.0 * ds).round();
        let dock_st = self.dock_state(&settings, false);
        let cur_preset = if !self.tabs.is_empty() && !self.show_home {
            let idx = self.active_tab_idx.min(self.tabs.len() - 1);
            Some(self.tabs[idx].current_preset())
        } else {
            None
        };

        // The window has no native frame: the top ribbon is the title bar, so we provide the
        // resize borders ourselves (thin hit zones along every edge while not maximized).
        handle_window_resize_edges(ui.ctx());

        egui::Panel::top("ams_top_ribbon")
            .show_separator_line(false)
            .exact_size(tab_strip_h)
            .frame(
                egui::Frame::new()
                    .fill(rail_fill)
                    .inner_margin(egui::Margin::symmetric(10, 0)),
            )
            .show(ui, |ui| {
                let bar_rect = ui.max_rect();
                // Title-bar behaviour on the empty parts of the ribbon: drag to move the window,
                // double-click to maximize / restore. Registered first so every widget drawn
                // afterwards (tabs, buttons) takes precedence over it.
                title_bar_drag(ui, "ams_titlebar_caption");
                // Window controls (minimize / maximize / close), flush with the window's edge.
                let win_btn_w = (46.0 * ts).round();
                let win_w = win_btn_w * 3.0;
                window_controls(ui, &theme, bar_rect.right() + 10.0 - win_w, win_btn_w, "bar");
                let bar_rect = Rect::from_min_max(
                    bar_rect.min,
                    Pos2::new(bar_rect.right() - win_w + 4.0, bar_rect.bottom()),
                );
                // Right cluster: layout menu + command trigger.
                let wide = bar_rect.width() > 760.0;
                let cmd_w = if wide { 232.0 * ts } else { 4.0 + 32.0 * ts };
                let dock_slot_w = if dock_mode == ams_core::DockMode::Top {
                    dock_item_count(&dock_st) as f32 * ((28.0 * ds).round() + 2.0) + 22.0
                } else {
                    0.0
                };
                // Without the bottom bar (dock in the tab bar or on the rail), the live
                // server telemetry moves up here, next to the layout button.
                let tele = (!matches!(dock_mode, ams_core::DockMode::Floating | ams_core::DockMode::Hidden)
                    && settings.ssh_telemetry
                    && !self.show_home
                    && wide)
                    .then(|| self.active_session_id())
                    .flatten()
                    .and_then(|sid| self.telemetry.samples.get(&sid).cloned());
                let tele_text = tele.as_ref().map(|t| {
                    format!("load {:.2} · RAM {}% · / {}%", t.load_1m, t.mem_pct, t.disk_pct)
                });
                let tele_w = tele_text.as_ref().map_or(0.0, |t| {
                    ui.painter()
                        .layout_no_wrap(t.clone(), FontId::proportional(11.0 * ts), theme.fg_muted)
                        .size()
                        .x
                        + 22.0
                        + 8.0
                });
                // The wide search box isn't part of the cluster: it sits over the middle of the
                // workspace, and gives way to the right as the tabs need the room.
                let right_w = tele_w + dock_slot_w + 2.0 + 32.0 * ts + if wide { 0.0 } else { 8.0 + cmd_w };
                let screen = ui.ctx().content_rect();
                let rail_w = if dock_mode == ams_core::DockMode::Rail { rail_size } else { 0.0 };
                let island_left = screen.left() + rail_w + crate::columns::edge();
                let tabs_end_id = egui::Id::unique("ams_tabs_end");
                let tabs_end: f32 = ui.ctx().data(|d| d.get_temp(tabs_end_id)).unwrap_or(0.0);
                let search_rect = wide.then(|| {
                    let mid = (island_left + screen.right() - crate::columns::edge()) * 0.5;
                    let h = ((if compact_chrome { 26.0 } else { 32.0 }) * ts).round();
                    let x = (mid - cmd_w * 0.5).max(tabs_end + 18.0 + 28.0 * ts + 12.0).min(bar_rect.right() - right_w - 8.0 - cmd_w);
                    Rect::from_min_size(Pos2::new(x.round(), (bar_rect.center().y - h * 0.5).round()), Vec2::new(cmd_w, h))
                });
                let right_rect = Rect::from_min_max(
                    Pos2::new(bar_rect.right() - right_w, bar_rect.top()),
                    bar_rect.right_bottom(),
                );
                {
                    let mut rui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(right_rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    if let (Some(t), Some(text)) = (&tele, &tele_text) {
                        let warn = t.mem_pct >= 85 || t.disk_pct >= 90;
                        let col = if warn { theme.status_warn } else { theme.fg_muted };
                        let (r, resp) = rui.allocate_exact_size(Vec2::new(tele_w - 8.0, 24.0 * ts), egui::Sense::hover());
                        rui.painter().rect_filled(r, CornerRadius::same(7), with_alpha(theme.fg_primary, 0.05));
                        rui.painter().circle_filled(
                            Pos2::new(r.left() + 10.0, r.center().y),
                            2.5,
                            if warn { theme.status_warn } else { theme.status_ok },
                        );
                        rui.painter().text(
                            Pos2::new(r.left() + 18.0, r.center().y),
                            egui::Align2::LEFT_CENTER,
                            text,
                            FontId::proportional(11.0 * ts),
                            col,
                        );
                        resp.on_hover_text(format!(
                            "Server: CPU 1m load {:.2}\nMemory: {} / {} MB ({}%)\nRoot /: {}% used\nUptime: {}\nUpdated {}s ago",
                            t.load_1m,
                            t.mem_used_mb,
                            t.mem_total_mb,
                            t.mem_pct,
                            t.disk_pct,
                            format_uptime(t.uptime_secs),
                            t.updated.elapsed().as_secs()
                        ));
                        rui.add_space(8.0);
                    }
                    if dock_slot_w > 0.0 {
                        rui.spacing_mut().item_spacing.x = 2.0;
                        dock_items(
                            &mut rui,
                            &self.atlas,
                            &dock_st,
                            &settings.keybindings,
                            &theme,
                            &mut actions,
                            DockStyle::Bar,
                        );
                        rui.add_space(6.0);
                    }
                    rui.spacing_mut().item_spacing.x = 8.0;
                    let layout_active = self.multi_exec
                        || cur_preset.is_some_and(|p| p != LayoutPreset::Single);
                    let layout_resp = chrome_icon_button(
                        &mut rui,
                        &self.atlas,
                        PixelIcon::SplitQuad,
                        "Layout",
                        layout_active,
                        ts,
                        &theme,
                    );
                    egui::Popup::menu(&layout_resp).show(|ui| {
                        ui.set_min_width(228.0);
                        menu_section_label(ui, "Layout", &theme);
                        for (preset, icon, label) in [
                            (LayoutPreset::Single, PixelIcon::SplitSingle, "Single pane"),
                            (LayoutPreset::TwoCols, PixelIcon::SplitH, "Two columns"),
                            (LayoutPreset::TwoRows, PixelIcon::SplitV, "Two rows"),
                            (LayoutPreset::FourGrid, PixelIcon::SplitQuad, "Four-pane grid"),
                        ] {
                            if menu_check_item(
                                ui,
                                &self.atlas,
                                icon,
                                label,
                                cur_preset == Some(preset),
                                &theme,
                            ) {
                                actions.push(AppAction::ApplyLayoutPreset(preset));
                                ui.close();
                            }
                        }
                        ui.separator();
                        if menu_item(
                            ui,
                            &self.atlas,
                            PixelIcon::SplitH,
                            "Split right",
                            Some("Ctrl+Shift+D"),
                            &theme,
                        ) {
                            actions.push(AppAction::SplitActivePane(SplitDir::Horizontal));
                            ui.close();
                        }
                        if menu_item(
                            ui,
                            &self.atlas,
                            PixelIcon::SplitV,
                            "Split down",
                            Some("Ctrl+Shift+E"),
                            &theme,
                        ) {
                            actions.push(AppAction::SplitActivePane(SplitDir::Vertical));
                            ui.close();
                        }
                        ui.separator();
                        let zoomed_now = !self.tabs.is_empty()
                            && self.tabs[self.active_tab_idx.min(self.tabs.len() - 1)].zoomed.is_some();
                        if menu_item(
                            ui,
                            &self.atlas,
                            PixelIcon::SplitSingle,
                            if zoomed_now { "Restore tiles" } else { "Maximize focused tile" },
                            Some("Ctrl+Shift+M"),
                            &theme,
                        ) {
                            actions.push(AppAction::ToggleZoomTile(None));
                            ui.close();
                        }
                        if menu_item(
                            ui,
                            &self.atlas,
                            PixelIcon::SplitQuad,
                            "Equalize tile sizes",
                            None,
                            &theme,
                        ) {
                            actions.push(AppAction::EqualizeTiles);
                            ui.close();
                        }
                        if menu_item(
                            ui,
                            &self.atlas,
                            PixelIcon::SplitSingle,
                            "Reset tiling layout",
                            None,
                            &theme,
                        ) {
                            actions.push(AppAction::ResetTilingLayout);
                            ui.close();
                        }
                        ui.separator();
                        if menu_check_item(
                            ui,
                            &self.atlas,
                            PixelIcon::MultiExec,
                            "Broadcast to all panes",
                            self.multi_exec,
                            &theme,
                        ) {
                            actions.push(AppAction::ToggleMultiExec);
                            ui.close();
                        }
                    });
                    if let Some(rect) = search_rect {
                        if command_bar_button(ui, &self.atlas, rect, ts, &theme).clicked() {
                            actions.push(AppAction::OpenCommandPalette);
                        }
                    } else if chrome_icon_button(
                        &mut rui,
                        &self.atlas,
                        PixelIcon::Search,
                        "Search or run a command (Ctrl+K)",
                        false,
                        ts,
                        &theme,
                    )
                    .clicked()
                    {
                        actions.push(AppAction::OpenCommandPalette);
                    }
                }

                // Tabs live in the bar itself.
                // With the left rail, the Home pill sits exactly above the rail's column
                // (flush with the window edge; the bar has a 10 px inner margin).
                let home_left = if dock_mode == ams_core::DockMode::Rail {
                    (bar_rect.left() - 10.0 + (rail_size - 36.0 * ts) * 0.5).max(bar_rect.left() - 8.0)
                } else {
                    island_left
                };
                let tab_strip_rect = Rect::from_min_max(
                    Pos2::new(home_left, bar_rect.top()),
                    Pos2::new(search_rect.map_or(bar_rect.right() - right_w, |r| r.left()) - 12.0, bar_rect.bottom()),
                );
                {
                    let mut strip_ui = ui
                        .new_child(egui::UiBuilder::new().max_rect(tab_strip_rect));
                    let strip_painter = strip_ui.painter().with_clip_rect(tab_strip_rect);
                    let pill_h = ((if compact_chrome { 26.0 } else { 30.0 }) * ts).round();
                    let pill_radius = CornerRadius::same(9);

                    // ---- Home pill ----
                    let home_w = 36.0 * ts;
                    let home_rect = Rect::from_min_size(
                        Pos2::new(
                            tab_strip_rect.left().round(),
                            (tab_strip_rect.center().y - pill_h * 0.5).round(),
                        ),
                        Vec2::new(home_w, pill_h),
                    );
                    let home_resp = strip_ui
                        .interact(
                            home_rect,
                            egui::Id::unique("ams_home_tab"),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Home");
                    let home_hovered = home_resp.hovered();
                    let home_fill = if self.show_home {
                        theme.bg_panel
                    } else if home_hovered {
                        theme.bg_hover
                    } else {
                        Color32::TRANSPARENT
                    };
                    if home_fill != Color32::TRANSPARENT {
                        strip_painter.rect_filled(home_rect, pill_radius, home_fill);
                    }
                    if self.show_home {
                        strip_painter.rect_filled(
                            Rect::from_min_max(
                                Pos2::new(home_rect.left() + 10.0, home_rect.bottom() + 4.0),
                                Pos2::new(home_rect.right() - 10.0, home_rect.bottom() + 6.0),
                            ),
                            CornerRadius::same(2),
                            theme.accent,
                        );
                    }
                    let home_icon_rect = Rect::from_center_size(home_rect.center(), Vec2::splat(15.0 * ts));
                    self.atlas.paint_colored(
                        &strip_painter,
                        PixelIcon::Home,
                        home_icon_rect,
                        if self.show_home {
                            theme.fg_primary
                        } else if home_hovered {
                            theme.fg_primary
                        } else {
                            theme.fg_muted
                        },
                    );
                    if home_resp.clicked() {
                        actions.push(AppAction::ToggleHomeView(!self.show_home));
                    }

                    // Over the rail, the first tab lines up with the workspace below.
                    let scroll_left = if rail_w > 0.0 { island_left.max(home_rect.right() + 4.0) } else { home_rect.right() + 8.0 };
                    let scroll_right = (tab_strip_rect.right() - 12.0 - 28.0 * ts).max(scroll_left);
                    let mut tabs_end_x = scroll_left;
                    let scroll_rect = Rect::from_min_max(
                        Pos2::new(scroll_left, tab_strip_rect.top()),
                        Pos2::new(scroll_right, tab_strip_rect.bottom()),
                    );

                    let mut renaming = self.renaming_tab.take();
                    let mut pending_rename: Option<(u64, String)> = None;
                    let mut pending_reset_title: Option<u64> = None;
                    let unread_tabs = self.update_tab_activity();
                    let mut pending_commit_rename: Option<(u64, String)> = None;
                    let mut tab_to_focus: Option<usize> = None;
                    let mut tab_to_close: Option<usize> = None;
                    let mut tab_rects: Vec<Rect> = Vec::new();
                    let mut tab_drag_from: Option<usize> = None;
                    let mut tab_dropped: Option<usize> = None;
                    let mut pending_move: Option<(usize, usize)> = None;
                    let mut pending_join: Option<(usize, usize)> = None;

                    if scroll_rect.width() > 8.0 {
                        let mut scroll_ui =
                            strip_ui.new_child(egui::UiBuilder::new().max_rect(scroll_rect));
                        let scroll_out = egui::ScrollArea::horizontal()
                            .id_salt("ams_doc_tabs_scroll")
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                            )
                            .auto_shrink([false, false])
                            .max_width(scroll_rect.width())
                            .max_height(scroll_rect.height())
                            .show(&mut scroll_ui, |ui| {
                                ui.horizontal_centered(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for (idx, tab) in self.tabs.iter().enumerate() {
                                        let is_active =
                                            !self.show_home && idx == self.active_tab_idx;
                                        let sid_opt = tab.active_session_id();
                                        let sess_opt = sid_opt
                                            .as_deref()
                                            .and_then(|s| self.manager.get_session(s));
                                        let leaf_count = tab.leaf_count();
                                        let base_title = tab.tab_title(&self.manager);
                                        let custom_title =
                                            self.tab_custom_titles.get(&tab.id).cloned();
                                        let is_custom = custom_title.is_some();
                                        let initial_edit_title = custom_title
                                            .clone()
                                            .unwrap_or_else(|| base_title.clone());
                                        let title =
                                            custom_title.unwrap_or_else(|| base_title.clone());
                                        let display_title = if title.chars().count() > 26 {
                                            let t: String = title.chars().take(25).collect();
                                            format!("{t}…")
                                        } else {
                                            title
                                        };
                                        let proto_icon = match &sess_opt {
                                            Some(s) => icon_for_shell_type(&s.shell_type),
                                            None => PixelIcon::ShellCmd,
                                        };
                                        let ai_live = sess_opt
                                            .as_ref()
                                            .is_some_and(|s| s.is_ai_active_recently());
                                        let is_renaming = renaming
                                            .as_ref()
                                            .is_some_and(|(id, _)| *id == tab.id);

                                        let title_font = FontId::proportional(12.0 * ts);
                                        let full_title_w = ui
                                            .painter()
                                            .layout_no_wrap(
                                                display_title.clone(),
                                                title_font.clone(),
                                                theme.fg_primary,
                                            )
                                            .size()
                                            .x;
                                        let title_w = if is_renaming {
                                            132.0 * ts
                                        } else {
                                            full_title_w.clamp(22.0 * ts, 152.0 * ts)
                                        };
                                        let badge_text = if leaf_count > 1 {
                                            Some(format!("{leaf_count}×"))
                                        } else {
                                            None
                                        };
                                        let badge_galley = badge_text.as_ref().map(|b| {
                                            ui.painter().layout_no_wrap(
                                                b.clone(),
                                                FontId::proportional(9.5 * ts),
                                                theme.fg_muted,
                                            )
                                        });
                                        let badge_w = badge_galley
                                            .as_ref()
                                            .map(|g| g.size().x + 8.0)
                                            .unwrap_or(0.0);
                                        let ai_w = if ai_live { 12.0 * ts } else { 0.0 };
                                        let gap = 7.0 * ts;
                                        let pad_l = 10.0 * ts;
                                        let pad_r = 4.0 * ts;
                                        let mut tab_w =
                                            pad_l + 15.0 * ts + gap + title_w + 4.0 + 18.0 * ts + pad_r;
                                        if badge_galley.is_some() {
                                            tab_w += 5.0 + badge_w;
                                        }
                                        if ai_live {
                                            tab_w += 5.0 + ai_w;
                                        }

                                        let (alloc_rect, _) = ui.allocate_exact_size(
                                            Vec2::new(tab_w, tab_strip_h),
                                            egui::Sense::hover(),
                                        );
                                        let tab_rect = Rect::from_min_size(
                                            Pos2::new(
                                                alloc_rect.left().round(),
                                                (alloc_rect.center().y - pill_h * 0.5).round(),
                                            ),
                                            Vec2::new(tab_w, pill_h),
                                        );
                                        let tab_resp = ui
                                            .interact(
                                                tab_rect,
                                                egui::Id::unique(("ams_tab", tab.id)),
                                                egui::Sense::click_and_drag(),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                                        tab_rects.push(tab_rect);
                                        if tab_resp.drag_started() {
                                            tab_to_focus = Some(idx);
                                        }
                                        if tab_resp.dragged() {
                                            tab_drag_from = Some(idx);
                                        }
                                        if tab_resp.drag_stopped() {
                                            tab_dropped = Some(idx);
                                        }
                                        let hovered = tab_resp.hovered();
                                        let painter = ui.painter().with_clip_rect(
                                            ui.clip_rect().intersect(scroll_rect),
                                        );

                                        let tab_fill = if is_active {
                                            theme.bg_panel
                                        } else if hovered {
                                            theme.bg_hover
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        if tab_fill != Color32::TRANSPARENT {
                                            painter.rect_filled(
                                                tab_rect,
                                                pill_radius,
                                                tab_fill,
                                            );
                                        }
                                        let label_col = match sess_opt.as_ref().map(|s| &s.kind) {
                                            Some(ams_core::SessionKind::Ssh {
                                                saved_id: Some(id),
                                                ..
                                            }) => self
                                                .manager
                                                .get_saved_session(id)
                                                .and_then(|s| crate::sidebar::session_color(s.color)),
                                            _ => None,
                                        };
                                        if let Some(col) = label_col {
                                            painter.rect_filled(
                                                Rect::from_min_size(
                                                    Pos2::new(tab_rect.left() + 8.0, tab_rect.top() + 2.0),
                                                    Vec2::new((tab_rect.width() - 16.0).max(4.0), 2.5),
                                                ),
                                                egui::CornerRadius::same(2),
                                                col,
                                            );
                                        }
                                        if is_active {
                                            painter.rect_filled(
                                                Rect::from_min_max(
                                                    Pos2::new(
                                                        tab_rect.left() + 12.0,
                                                        tab_rect.bottom() + 4.0,
                                                    ),
                                                    Pos2::new(
                                                        tab_rect.right() - 12.0,
                                                        tab_rect.bottom() + 6.0,
                                                    ),
                                                ),
                                                CornerRadius::same(2),
                                                theme.accent,
                                            );
                                        }

                                        let content_cy = tab_rect.center().y;
                                        let title_col = if is_active || hovered {
                                            theme.fg_primary
                                        } else {
                                            theme.fg_muted
                                        };

                                        let icon_rect = Rect::from_min_size(
                                            Pos2::new(
                                                (tab_rect.left() + pad_l).round(),
                                                (content_cy - 7.5 * ts).round(),
                                            ),
                                            Vec2::splat(15.0 * ts),
                                        );
                                        // SSH tabs wear their session colour; files opened from the
                                        // session carry the same colour in the editor.
                                        let icon_col = match (&sess_opt, &sid_opt) {
                                            (Some(s), Some(sid))
                                                if matches!(
                                                    s.kind,
                                                    ams_core::SessionKind::Ssh { .. }
                                                ) =>
                                            {
                                                theme.session_color(sid)
                                            }
                                            _ if is_active => theme.fg_primary,
                                            _ => theme.fg_muted,
                                        };
                                        self.atlas.paint_colored(&painter, proto_icon, icon_rect, icon_col);
                                        if !is_active && unread_tabs.contains(&tab.id) {
                                            let c = icon_rect.right_top() + Vec2::new(1.0, 1.0);
                                            painter.circle_filled(c, 4.5, theme.bg_rail);
                                            painter.circle_filled(c, 3.0, theme.accent);
                                        }
                                        let mut x = icon_rect.right() + gap;

                                        if is_renaming {
                                            let edit_id = tab_rename_id(tab.id);
                                            let edit_w = (title_w + 8.0).min(
                                                tab_rect.right() - x - 4.0 - 22.0 * ts,
                                            );
                                            let edit_rect = Rect::from_min_size(
                                                Pos2::new(
                                                    x.round(),
                                                    (content_cy - 11.0 * ts).round(),
                                                ),
                                                Vec2::new(edit_w.max(72.0), 22.0 * ts),
                                            );
                                            let mut commit_now: Option<String> = None;
                                            let mut cancel_now = false;
                                            if let Some((_, buf)) = renaming.as_mut() {
                                                let edit_frame = egui::Frame::new()
                                                    .fill(theme.bg_rail)
                                                    .stroke(Stroke::new(1.0, theme.accent))
                                                    .corner_radius(CornerRadius::same(7))
                                                    .inner_margin(egui::Margin::symmetric(6, 1));
                                                let edit_resp = ui.place(
                                                    edit_rect,
                                                    egui::TextEdit::singleline(buf)
                                                        .id(edit_id)
                                                        .font(FontId::proportional(12.0 * ts))
                                                        .text_color(theme.fg_primary)
                                                        .frame(edit_frame)
                                                        .margin(egui::Margin::symmetric(4, 1))
                                                        .desired_width(edit_w.max(72.0)),
                                                );
                                                let enter_pressed = ui.input(|i| {
                                                    i.key_pressed(egui::Key::Enter)
                                                });
                                                let escape_pressed = ui.input(|i| {
                                                    i.key_pressed(egui::Key::Escape)
                                                });
                                                if escape_pressed {
                                                    cancel_now = true;
                                                } else if enter_pressed || edit_resp.lost_focus() {
                                                    commit_now = Some(buf.trim().to_string());
                                                }
                                            }
                                            if cancel_now {
                                                ui.ctx()
                                                    .memory_mut(|m| m.surrender_focus(edit_id));
                                                renaming = None;
                                            } else if let Some(trimmed) = commit_now {
                                                pending_commit_rename =
                                                    Some((tab.id, trimmed));
                                                renaming = None;
                                            }
                                        } else {
                                            let title_galley = painter.layout_no_wrap(
                                                display_title,
                                                title_font,
                                                title_col,
                                            );
                                            let title_pos = Pos2::new(
                                                x.round(),
                                                (content_cy - title_galley.size().y * 0.5).round(),
                                            );
                                            let title_clip = Rect::from_min_max(
                                                Pos2::new(x, tab_rect.top() + 3.0),
                                                Pos2::new(x + title_w, tab_rect.bottom()),
                                            );
                                            painter
                                                .with_clip_rect(
                                                    title_clip.intersect(painter.clip_rect()),
                                                )
                                                .galley(title_pos, title_galley, title_col);
                                        }
                                        x += title_w;

                                        if let Some(badge_galley) = badge_galley {
                                            x += 5.0;
                                            let badge_pill = Rect::from_min_max(
                                                Pos2::new(
                                                    x.round(),
                                                    (content_cy - 7.0 * ts).round(),
                                                ),
                                                Pos2::new(
                                                    (x + badge_w).round(),
                                                    (content_cy + 7.0 * ts).round(),
                                                ),
                                            );
                                            painter.rect_filled(
                                                badge_pill,
                                                CornerRadius::same(6),
                                                with_alpha(theme.fg_muted, 0.16),
                                            );
                                            painter.galley(
                                                Pos2::new(
                                                    (x + 4.0).round(),
                                                    (content_cy
                                                        - badge_galley.size().y * 0.5)
                                                        .round(),
                                                ),
                                                badge_galley,
                                                theme.fg_muted,
                                            );
                                            x += badge_w;
                                        }

                                        if ai_live {
                                            x += 5.0;
                                            self.atlas.paint_colored(
                                                &painter,
                                                PixelIcon::AiSpark,
                                                Rect::from_min_size(
                                                    Pos2::new(
                                                        x.round(),
                                                        (content_cy - 6.0 * ts).round(),
                                                    ),
                                                    Vec2::splat(12.0 * ts),
                                                ),
                                                theme.accent,
                                            );
                                        }

                                        let close_rect = Rect::from_min_size(
                                            Pos2::new(
                                                (tab_rect.right() - pad_r - 18.0 * ts).round(),
                                                (content_cy - 9.0 * ts).round(),
                                            ),
                                            Vec2::splat(18.0 * ts),
                                        );
                                        let close_resp = ui
                                            .interact(
                                                close_rect,
                                                egui::Id::unique(("ams_tab_close", tab.id)),
                                                egui::Sense::click(),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                                        let over_close = close_resp.hovered();
                                        if over_close {
                                            painter.rect_filled(
                                                close_rect,
                                                CornerRadius::same(6),
                                                theme.bg_hover,
                                            );
                                        }
                                        if close_resp.clicked() {
                                            tab_to_close = Some(idx);
                                        }
                                        self.atlas.paint_colored(
                                            &painter,
                                            PixelIcon::Close,
                                            Rect::from_center_size(
                                                close_rect.center(),
                                                Vec2::splat(11.0 * ts),
                                            ),
                                            if over_close {
                                                theme.fg_primary
                                            } else if is_active {
                                                theme.fg_muted
                                            } else {
                                                with_alpha(theme.fg_muted, 0.65)
                                            },
                                        );

                                        if !over_close && !is_renaming {
                                            if tab_resp.clicked() {
                                                tab_to_focus = Some(idx);
                                            }
                                            if tab_resp.double_clicked() {
                                                tab_to_focus = Some(idx);
                                                pending_rename = Some((
                                                    tab.id,
                                                    initial_edit_title.clone(),
                                                ));
                                            }
                                            if tab_resp.middle_clicked() {
                                                tab_to_close = Some(idx);
                                            }
                                        }

                                        tab_resp.context_menu(|ui| {
                                            ui.set_width(TAB_MENU_W);
                                            ui.set_max_width(TAB_MENU_W);
                                            if tab_menu_item(ui, "Duplicate tab", None, false, &solid_theme) {
                                                actions.push(AppAction::DuplicateTab(idx));
                                                ui.close();
                                            }
                                            if tab_menu_item(ui, "Rename tab…", None, false, &solid_theme) {
                                                tab_to_focus = Some(idx);
                                                pending_rename = Some((
                                                    tab.id,
                                                    initial_edit_title.clone(),
                                                ));
                                                ui.close();
                                            }
                                            if is_custom
                                                && tab_menu_item(ui, "Reset Tab Name", None, false, &solid_theme)
                                            {
                                                pending_reset_title = Some(tab.id);
                                                ui.close();
                                            }
                                            tab_menu_divider(ui, &solid_theme);
                                            if tab_menu_item(ui, "Split right", None, false, &solid_theme) {
                                                tab_to_focus = Some(idx);
                                                actions.push(AppAction::SplitActivePane(
                                                    SplitDir::Horizontal,
                                                ));
                                                ui.close();
                                            }
                                            if tab_menu_item(ui, "Split down", None, false, &solid_theme) {
                                                tab_to_focus = Some(idx);
                                                actions.push(AppAction::SplitActivePane(
                                                    SplitDir::Vertical,
                                                ));
                                                ui.close();
                                            }
                                            tab_menu_divider(ui, &solid_theme);
                                            if tab_menu_item(ui, "Close other tabs", None, false, &solid_theme) {
                                                actions.push(AppAction::CloseOtherTabs(idx));
                                                ui.close();
                                            }
                                            if tab_menu_item(ui, "Close tab", Some("Ctrl+W"), true, &solid_theme) {
                                                tab_to_close = Some(idx);
                                                ui.close();
                                            }
                                        });
                                    }
                                    // Dragging a tab: show the drop position, then reorder on release.
                                    // Over the middle of another tab: join the two tabs instead.
                                    let join_target = match (
                                        tab_drag_from.or(tab_dropped),
                                        ui.input(|i| i.pointer.interact_pos()),
                                    ) {
                                        (Some(from), Some(pos)) => tab_rects.iter().position(|r| {
                                            r.expand2(Vec2::new(0.0, 6.0)).contains(pos)
                                                && (pos.x - r.center().x).abs() < r.width() * 0.28
                                        }).filter(|t| *t != from),
                                        _ => None,
                                    };
                                    if let Some(t) = join_target {
                                        let r = tab_rects[t];
                                        let painter = ui.painter().with_clip_rect(scroll_rect);
                                        painter.rect_filled(r, CornerRadius::same(9), with_alpha(theme.accent, 0.16));
                                        painter.rect_stroke(
                                            r,
                                            CornerRadius::same(9),
                                            Stroke::new(1.5, with_alpha(theme.accent, 0.9)),
                                            egui::StrokeKind::Inside,
                                        );
                                        if tab_drag_from.is_some() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                            let lp = ui.ctx().layer_painter(egui::LayerId::new(
                                                egui::Order::Tooltip,
                                                egui::Id::NULL.with("ams_tab_join_hint"),
                                            ));
                                            let g = lp.layout_no_wrap(
                                                "Join terminals into this tab".to_string(),
                                                egui::FontId::proportional(11.0),
                                                theme.fg_primary,
                                            );
                                            let hint = Rect::from_center_size(
                                                Pos2::new(r.center().x, r.bottom() + 18.0),
                                                g.size() + Vec2::new(18.0, 8.0),
                                            );
                                            lp.rect_filled(hint, CornerRadius::same(8), theme.bg_surface);
                                            lp.rect_stroke(
                                                hint,
                                                CornerRadius::same(8),
                                                Stroke::new(1.0, theme.accent),
                                                egui::StrokeKind::Inside,
                                            );
                                            lp.galley(hint.center() - g.size() * 0.5, g, theme.fg_primary);
                                        } else if let Some(from) = tab_dropped {
                                            pending_join = Some((from, t));
                                        }
                                    } else if let (Some(_), Some(pos)) = (
                                        tab_drag_from.or(tab_dropped),
                                        ui.input(|i| i.pointer.interact_pos()),
                                    ) && let (Some(first), Some(last)) =
                                        (tab_rects.first(), tab_rects.last())
                                    {
                                        let target = tab_rects
                                            .iter()
                                            .position(|r| pos.x < r.center().x)
                                            .unwrap_or(tab_rects.len());
                                        if tab_drag_from.is_some() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                            let x = if target < tab_rects.len() {
                                                tab_rects[target].left() - 3.0
                                            } else {
                                                last.right() + 3.0
                                            };
                                            ui.painter()
                                                .with_clip_rect(scroll_rect)
                                                .rect_filled(
                                                    Rect::from_min_max(
                                                        Pos2::new(x - 1.0, first.top() + 3.0),
                                                        Pos2::new(x + 1.0, first.bottom() - 3.0),
                                                    ),
                                                    CornerRadius::same(1),
                                                    theme.accent,
                                                );
                                        } else if let Some(from) = tab_dropped {
                                            let to = if target > from { target - 1 } else { target };
                                            if to != from {
                                                pending_move = Some((from, to));
                                            }
                                        }
                                    }
                                });
                            });
                        if scroll_out.content_size.x > scroll_rect.width() + 2.0
                            && scroll_out.state.clamped_offset().x + scroll_rect.width()
                                < scroll_out.content_size.x - 2.0
                        {
                            paint_right_edge_fade(&strip_painter, scroll_rect, theme.bg_rail);
                        }
                        let end = scroll_rect.left() + scroll_out.content_size.x;
                        if (end - tabs_end).abs() > 0.5 {
                            ui.ctx().data_mut(|d| d.insert_temp(tabs_end_id, end));
                            ui.ctx().request_repaint();
                        }
                        tabs_end_x = scroll_rect.left()
                            + scroll_out.content_size.x.min(scroll_rect.width());
                    }
                    let plus_rect = Rect::from_min_size(
                        Pos2::new(
                            (tabs_end_x + 6.0).round(),
                            (tab_strip_rect.center().y - 14.0 * ts).round(),
                        ),
                        Vec2::splat(28.0 * ts),
                    );

                    // Apply rename / reset events.
                    if let Some(id) = pending_reset_title {
                        self.tab_custom_titles.remove(&id);
                    }
                    if let Some((id, title)) = pending_commit_rename {
                        if title.is_empty() {
                            self.tab_custom_titles.remove(&id);
                        } else {
                            self.tab_custom_titles.insert(id, title);
                        }
                    }
                    self.renaming_tab = renaming;
                    if let Some((id, title)) = pending_rename {
                        self.renaming_tab = Some((id, title));
                        strip_ui
                            .ctx()
                            .memory_mut(|m| m.request_focus(tab_rename_id(id)));
                    }

                    if let Some((from, into)) = pending_join {
                        self.join_tabs(from, into);
                        tab_to_focus = None;
                        tab_to_close = None;
                    }
                    if let Some((from, to)) = pending_move
                        && from < self.tabs.len()
                    {
                        let active_id = self.tabs.get(self.active_tab_idx).map(|t| t.id);
                        let moved = self.tabs.remove(from);
                        self.tabs.insert(to.min(self.tabs.len()), moved);
                        if let Some(id) = active_id
                            && let Some(p) = self.tabs.iter().position(|t| t.id == id)
                        {
                            self.active_tab_idx = p;
                        }
                        tab_to_focus = None;
                        tab_to_close = None;
                    }
                    if let Some(idx) = tab_to_focus {
                        self.active_tab_idx = idx;
                        self.show_home = false;
                        let sid = self.active_session_id();
                        self.manager.set_active_session_id(sid);
                        if self.renaming_tab.is_none() {
                            self.clear_text_edit_focus(strip_ui.ctx());
                        }
                    }
                    if let Some(idx) = tab_to_close {
                        self.close_tab(idx);
                    }

                    // ---- '+' new tab menu trigger ----
                    let plus_resp = strip_ui
                        .interact(
                            plus_rect,
                            egui::Id::unique("ams_tab_plus_btn"),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("New tab");
                    let plus_hovered = plus_resp.hovered();
                    if plus_hovered {
                        strip_painter.rect_filled(
                            plus_rect,
                            CornerRadius::same(8),
                            theme.bg_hover,
                        );
                    }
                    let plus_col = if plus_hovered {
                        theme.fg_primary
                    } else {
                        theme.fg_muted
                    };
                    let plus_center = plus_rect.center();
                    let arm = 4.5 * ts;
                    strip_painter.line_segment(
                        [
                            Pos2::new(plus_center.x - arm, plus_center.y),
                            Pos2::new(plus_center.x + arm, plus_center.y),
                        ],
                        Stroke::new(1.5, plus_col),
                    );
                    strip_painter.line_segment(
                        [
                            Pos2::new(plus_center.x, plus_center.y - arm),
                            Pos2::new(plus_center.x, plus_center.y + arm),
                        ],
                        Stroke::new(1.5, plus_col),
                    );
                    let _ = egui::Popup::menu(&plus_resp).show(|ui| {
                        ui.set_min_width(220.0);
                        menu_section_label(ui, "New tab", &theme);
                        for sh in &self.shells {
                            if menu_item(
                                ui,
                                &self.atlas,
                                icon_for_shell_type(&sh.shell_type),
                                &sh.label,
                                None,
                                &theme,
                            ) {
                                actions.push(AppAction::OpenLocalShell {
                                    shell: sh.id.clone(),
                                    title: Some(sh.label.clone()),
                                });
                                ui.close();
                            }
                        }
                        crate::menu::submenu(ui, "Open as administrator", &theme, |ui| {
                            for sh in &self.shells {
                                if menu_item(ui, &self.atlas, icon_for_shell_type(&sh.shell_type), &sh.label, None, &theme) {
                                    actions.push(AppAction::OpenLocalShellAsAdmin { shell: sh.id.clone(), title: sh.label.clone() });
                                    ui.close();
                                }
                            }
                        });
                        ui.separator();
                        if menu_item(
                            ui,
                            &self.atlas,
                            PixelIcon::SshServer,
                            "SSH Session…",
                            None,
                            &theme,
                        ) {
                            actions.push(AppAction::OpenSessionEditor(None));
                            ui.close();
                        }
                    });
                }
            });

        // ====================================================================
        // 2. Bottom bar: readouts (left/right) + floating dock (centre)
        // ====================================================================
        if dock_mode == ams_core::DockMode::Rail {
            egui::Panel::left("ams_dock_rail")
                .show_separator_line(false)
                .resizable(false)
                .exact_size(rail_size)
                .frame(egui::Frame::new().fill(rail_fill))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(8.0);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        dock_items(
                            ui,
                            &self.atlas,
                            &dock_st,
                            &settings.keybindings,
                            &theme,
                            &mut actions,
                            DockStyle::Rail,
                        );
                    });
                });
        }

        // Rail / tab-bar docks free the bottom edge entirely; hidden keeps a thin readout strip.
        let show_status_bar = matches!(dock_mode, ams_core::DockMode::Floating | ams_core::DockMode::Hidden);
        let status_h = if dock_mode == ams_core::DockMode::Floating { (58.0 * ds).round() } else { 30.0 };
        if show_status_bar {
        egui::Panel::bottom("ams_status_bar")
            .show_separator_line(false)
            .exact_size(status_h)
            .frame(
                egui::Frame::new()
                    .fill(rail_fill)
                    .inner_margin(egui::Margin::symmetric(14, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    if let Some(sid) = self.active_session_id()
                        && let Some(sess) = self.manager.get_session(&sid)
                    {
                        let tunnel_count = sess
                            .tunnels()
                            .map(|t| t.list_tunnels().len())
                            .unwrap_or(0);
                        let (ic_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(15.0), egui::Sense::hover());
                        self.atlas.paint_colored(
                            ui.painter(),
                            icon_for_shell_type(&sess.shell_type),
                            ic_rect,
                            theme.fg_muted,
                        );
                        ui.label(
                            RichText::new(sess.shell_type.display_name())
                                .size(11.5)
                                .color(theme.fg_primary),
                        );
                        if tunnel_count > 0 {
                            status_separator(ui, &theme);
                            let (tn_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                            self.atlas.paint_colored(
                                ui.painter(),
                                PixelIcon::Tunnel,
                                tn_rect,
                                theme.status_ok,
                            );
                            ui.label(
                                RichText::new(format!("{tunnel_count} tunnel(s)"))
                                    .size(11.0)
                                    .color(theme.status_ok),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new("Home")
                                .size(11.5)
                                .color(theme.fg_muted),
                        );
                    }

                    let split_leaf_count = if self.show_home {
                        0
                    } else {
                        self.tabs
                            .get(self.active_tab_idx)
                            .map(|t| t.leaf_count())
                            .unwrap_or(0)
                    };
                    if split_leaf_count > 1 {
                        status_separator(ui, &theme);
                        ui.label(
                            RichText::new(format!("{split_leaf_count} panes"))
                                .size(11.0)
                                .color(theme.fg_muted),
                        );
                    }

                    if self.multi_exec {
                        status_separator(ui, &theme);
                        let pill = egui::Frame::new()
                            .fill(theme.status_warn.gamma_multiply(0.14))
                            .stroke(Stroke::new(1.0, theme.status_warn.gamma_multiply(0.45)))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    let (rect, _) = ui.allocate_exact_size(
                                        Vec2::new(7.0, 7.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        rect.center(),
                                        3.0,
                                        theme.status_warn,
                                    );
                                    ui.label(
                                        RichText::new("Broadcast ON")
                                            .size(11.0)
                                            .strong()
                                            .color(theme.status_warn),
                                    );
                                });
                            });
                        let resp = ui
                            .interact(
                                pill.response.rect,
                                ui.scope_id().with("ams_status_broadcast_on"),
                                egui::Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Typing is sent to every split pane — click to turn off");
                        if resp.clicked() {
                            actions.push(AppAction::ToggleMultiExec);
                        }
                    } else if split_leaf_count > 1 {
                        status_separator(ui, &theme);
                        let resp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new("Broadcast")
                                        .size(11.0)
                                        .color(theme.fg_muted),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Click to broadcast typing to all split panes");
                        if resp.clicked() {
                            actions.push(AppAction::ToggleMultiExec);
                        }
                    }

                    if settings.ssh_telemetry
                        && !self.show_home
                        && let Some(sid) = self.active_session_id()
                        && let Some(sample) = self.telemetry.samples.get(&sid)
                    {
                        status_separator(ui, &theme);
                        let col = if sample.mem_pct >= 85 || sample.disk_pct >= 90 {
                            theme.status_warn
                        } else {
                            theme.fg_muted
                        };
                        let summary = format!(
                            "load {:.2} · RAM {}% · / {}% · up {}",
                            sample.load_1m,
                            sample.mem_pct,
                            sample.disk_pct,
                            format_uptime(sample.uptime_secs)
                        );
                        ui.label(RichText::new(summary).size(11.0).color(col))
                            .on_hover_text(format!(
                                "CPU 1m load: {:.2}\nMemory: {} / {} MB ({}%)\nRoot /: {}% used\nUptime: {}\nUpdated {}s ago",
                                sample.load_1m,
                                sample.mem_used_mb,
                                sample.mem_total_mb,
                                sample.mem_pct,
                                sample.disk_pct,
                                format_uptime(sample.uptime_secs),
                                sample.updated.elapsed().as_secs()
                            ));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        // Appearance menu
                        // Just a swatch of the theme: its name is in the tooltip and the menu.
                        let appearance_resp = status_button(
                            ui,
                            Some(&self.atlas),
                            Some(PixelIcon::Settings),
                            "",
                            Some(theme.accent),
                            false,
                            &theme,
                        )
                        .on_hover_text(format!(
                            "Theme: {} — click for themes and icon packs, right-click for the next one",
                            active_theme_name.label()
                        ));
                        egui::Popup::menu(&appearance_resp).show(|ui| {
                            ui.set_min_width(236.0);
                            egui::ScrollArea::vertical()
                                .id_salt("ams_status_appearance_scroll")
                                .max_height(420.0)
                                .show(ui, |ui| {
                                    let (dark, light) = crate::theme::themes_by_brightness();
                                    for (title, group) in [("Dark themes", dark), ("Light themes", light)] {
                                        if group.is_empty() {
                                            continue;
                                        }
                                        menu_section_label(ui, &format!("{title} · {}", group.len()), &theme);
                                        for th in group {
                                            let is_cur = th == active_theme_name;
                                            if appearance_theme_item(ui, th, is_cur, &theme) {
                                                actions.push(AppAction::SwitchTheme(th));
                                                ui.close();
                                            }
                                        }
                                    }
                                    ui.add_space(4.0);
                                    ui.separator();
                                    menu_section_label(
                                        ui,
                                        &format!("Icon style · {}", IconPack::ALL.len()),
                                        &theme,
                                    );
                                    for pack in IconPack::ALL {
                                        let is_pack = active_icon_pack == pack;
                                        if menu_pack_item(ui, &self.atlas, pack, is_pack, &theme) {
                                            actions.push(AppAction::SwitchIconPack(pack));
                                            ui.close();
                                        }
                                    }
                                });
                        });
                        if appearance_resp.secondary_clicked() {
                            actions.push(AppAction::CycleTheme);
                        }

                        v_divider(ui, 14.0, theme.border);

                        // Text size: one quiet label; click for − / + / reset, or scroll on it.
                        let size_resp = status_button(
                            ui,
                            None,
                            None,
                            &format!("{:.0} pt", settings.font_size),
                            None,
                            false,
                            &theme,
                        )
                        .on_hover_text("Text size — click, or scroll on it (Ctrl + / Ctrl − anywhere)");
                        if size_resp.hovered() {
                            let wheel: f32 = ui.input(|i| {
                                i.raw.events.iter().map(|e| match e {
                                    egui::Event::MouseWheel { delta, .. } => delta.y,
                                    _ => 0.0,
                                }).sum()
                            });
                            if wheel.abs() > 0.5 {
                                actions.push(AppAction::AdjustFontSize(wheel.signum()));
                            }
                        }
                        egui::Popup::menu(&size_resp)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| {
                                use crate::menu;
                                ui.set_min_width(180.0);
                                if menu::item(ui, "Bigger", Some("Ctrl +"), &theme) {
                                    actions.push(AppAction::AdjustFontSize(1.0));
                                }
                                if menu::item(ui, "Smaller", Some("Ctrl −"), &theme) {
                                    actions.push(AppAction::AdjustFontSize(-1.0));
                                }
                                menu::divider(ui, &theme);
                                if menu::item(ui, "Default size", Some("Ctrl 0"), &theme) {
                                    actions.push(AppAction::ResetFontSize);
                                    ui.close();
                                }
                            });

                        v_divider(ui, 14.0, theme.border);

                        // MCP permission menu
                        let perm = self.manager.permission_mode();
                        let dot_col = match perm {
                            AgentPermissionMode::FullAccess => theme.status_ok,
                            AgentPermissionMode::ReadOnly => theme.status_warn,
                            AgentPermissionMode::Paused => theme.status_err,
                        };
                        // Short at rest; the port is in the tooltip.
                        let mcp_label = if self.agent_port == 0 {
                            "MCP off".to_string()
                        } else {
                            match perm {
                                AgentPermissionMode::FullAccess => "MCP".to_string(),
                                m => format!("MCP · {}", m.label()),
                            }
                        };
                        let mcp_resp = status_button(
                            ui,
                            Some(&self.atlas),
                            Some(PixelIcon::AiRobot),
                            &mcp_label,
                            Some(dot_col),
                            false,
                            &theme,
                        )
                        .on_hover_text(if self.agent_port > 0 {
                            format!("Agent server on port {} — permissions and AI Hub", self.agent_port)
                        } else {
                            "Agent server is off — permissions and AI Hub".to_string()
                        });
                        egui::Popup::menu(&mcp_resp).show(|ui| {
                            ui.set_min_width(236.0);
                            menu_section_label(ui, "Agent permissions", &theme);
                            for mode in [
                                AgentPermissionMode::FullAccess,
                                AgentPermissionMode::ReadOnly,
                                AgentPermissionMode::Paused,
                            ] {
                                if menu_check_item(
                                    ui,
                                    &self.atlas,
                                    PixelIcon::AiRobot,
                                    mode.label(),
                                    perm == mode,
                                    &theme,
                                ) {
                                    actions.push(AppAction::SetPermissionMode(mode));
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if menu_item(
                                ui,
                                &self.atlas,
                                PixelIcon::AiRobot,
                                "Open AI Hub",
                                None,
                                &theme,
                            ) {
                                actions.push(AppAction::SelectSidebarTab(SidebarTab::AiHub));
                                ui.close();
                            }
                            if menu_item(ui, &self.atlas, PixelIcon::Settings, "MCP settings", None, &theme) {
                                actions.push(AppAction::OpenAgentSettings);
                                ui.close();
                            }
                        });
                    });
                });
            });
        }

        // ====================================================================
        // 3. Workspace: sessions, terminal, editor and files in any order
        // ====================================================================
        let modal_open = self.session_editor.is_some()
            || self.snippet_editor.is_some()
            || self.snippet_prompt.is_some()
            || !self.host_key_queue.is_empty()
            || self.command_palette.open
            || self.settings_modal.open
            || self.tour.is_some()
            || self.whats_new;

        let mut toast_anchor: Option<Pos2> = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(rail_fill))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let raw_body = ui.available_rect_before_wrap();
                let body = Rect::from_min_max(
                    Pos2::new(raw_body.left(), raw_body.top() + 6.0),
                    Pos2::new(
                        raw_body.right(),
                        (raw_body.bottom() - 8.0).max(raw_body.top() + 26.0),
                    ),
                );
                toast_anchor = Some(raw_body.max - Vec2::new(24.0, 14.0));
                // Island drop shadows (offset down, ~30 px blur) spill past the
                // central panel into the status bar. Clipping them at the panel
                // edge left a hard horizontal cut, so let them fade out over the
                // bottom rail instead (the dock sits on a higher layer anyway).
                let screen = ui.ctx().content_rect();
                ui.set_clip_rect(Rect::from_min_max(
                    Pos2::new(screen.left(), raw_body.top()),
                    screen.max,
                ));

                // With no tabs, open files still show: the editor takes the whole width.
                let no_tabs = self.tabs.is_empty();
                if self.show_home || (no_tabs && !self.editor.is_active()) {
                    self.editor.can_split = false;
                    self.editor.split = false;
                    let (content_rect, _) =
                        self.layout_columns(ui, body, &theme, &settings, false, &mut actions);
                    let radius = CornerRadius::same(16);
                    ui.painter().add(
                        egui::Shadow {
                            offset: [0, 10],
                            blur: 28,
                            spread: 0,
                            color: Color32::from_black_alpha(if theme.is_dark_ui { 165 } else { 52 }),
                        }
                        .as_shape(content_rect, radius),
                    );
                    ui.painter().rect_filled(content_rect, radius, theme.bg_terminal);
                    ui.painter().line_segment(
                        [
                            Pos2::new(content_rect.left() + 18.0, content_rect.top() + 0.5),
                            Pos2::new(content_rect.right() - 18.0, content_rect.top() + 0.5),
                        ],
                        Stroke::new(
                            1.0,
                            Color32::from_white_alpha(if theme.is_dark_ui { 24 } else { 150 }),
                        ),
                    );
                    ui.painter().rect_stroke(
                        content_rect.shrink(0.5),
                        radius,
                        Stroke::new(1.0, theme.border),
                        egui::StrokeKind::Inside,
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                        render_home_dashboard(
                            ui,
                            &self.atlas,
                            &self.manager,
                            &self.shells,
                            &mut self.sidebar.quick_connect,
                            self.agent_port,
                            &theme,
                            &mut actions,
                        );
                    });
                    return;
                }

                // Active workspace tab: unified 2D BSP tiling mode (or Monocle F7 full-width editor).
                self.editor.can_split = !no_tabs;
                if std::mem::take(&mut self.editor.grab) && self.tile_drag.is_none() && !no_tabs {
                    self.editor_split = true;
                    self.tile_drag =
                        Some((TileKind::Editor, TileKind::Editor.label().to_string()));
                }
                self.editor.split = self.editor_split && !no_tabs;
                let editor_shown = self.editor.is_active();
                let split_mode = editor_shown && self.editor_split && !no_tabs;
                let tiles_rect = Rect::from_min_max(
                    Pos2::new(body.left() + crate::columns::edge(), body.top()),
                    Pos2::new(body.right() - crate::columns::edge(), body.bottom()),
                );

                if editor_shown && !split_mode {
                    if ui.input(|i| {
                        i.pointer.primary_pressed()
                            && i.pointer.interact_pos().is_some_and(|p| tiles_rect.contains(p))
                    }) {
                        self.sidebar.sftp.has_focus = false;
                        self.editor_focus = true;
                    }
                    let settings_snapshot = self.manager.settings();
                    let keys = !modal_open && !self.command_palette.open;
                    // Sessions (left) and Files (right) stay beside the full-width editor, so
                    // F8 / the dock buttons work here as they do with the terminals.
                    let mut tiles_rect = tiles_rect;
                    let gap = crate::columns::gap();
                    let max_side = (tiles_rect.width() * 0.3).max(200.0);
                    let active_sid = self.active_session_id();
                    let mut side_islands: Vec<(bool, Rect)> = Vec::new();
                    if self.sidebar_visible && tiles_rect.width() > 700.0 {
                        let w = self.island_w[0].clamp(200.0, max_side);
                        side_islands.push((true, Rect::from_min_size(tiles_rect.min, Vec2::new(w, tiles_rect.height()))));
                        tiles_rect.min.x += w + gap;
                    }
                    if self.sftp_visible && tiles_rect.width() > 600.0 {
                        let w = self.island_w[1].clamp(crate::tiling::MIN_FILES_WIDTH, max_side);
                        let divider = Rect::from_min_size(Pos2::new(tiles_rect.right() - w - gap, tiles_rect.top()), Vec2::new(gap, tiles_rect.height()));
                        let drag = ui.interact(divider, ui.scope_id().with("editor_files_divider"), egui::Sense::drag())
                            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                        if drag.dragged() {
                            self.island_w[1] = (w - drag.drag_delta().x).clamp(crate::tiling::MIN_FILES_WIDTH, max_side);
                        }
                        side_islands.push((false, Rect::from_min_max(Pos2::new(tiles_rect.right() - w, tiles_rect.top()), tiles_rect.max)));
                        tiles_rect.max.x -= w + gap;
                    }
                    for (sessions, rect) in side_islands {
                        if ui.input(|i| i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p))) {
                            self.editor_focus = false;
                        }
                        let frame = island_frame(&theme);
                        let m = frame.total_margin().sum();
                        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                            frame.show(ui, |ui| {
                                ui.set_width((rect.width() - m.x).max(0.0));
                                ui.set_height((rect.height() - m.y).max(0.0));
                                if sessions {
                                    render_sidebar_drawer(
                                        ui,
                                        &self.atlas,
                                        &mut self.sidebar,
                                        &self.manager,
                                        &self.shells,
                                        active_sid.as_deref(),
                                        self.agent_port,
                                        &theme,
                                        &mut actions,
                                    );
                                } else {
                                    render_sftp_island(
                                        ui,
                                        &self.atlas,
                                        &mut self.sidebar,
                                        &self.manager,
                                        active_sid.as_deref(),
                                        &theme,
                                        &mut actions,
                                    );
                                }
                            });
                        });
                    }
                    // Full width: with a side editor open, both groups share the width.
                    let mut groups = vec![(0u8, tiles_rect)];
                    if self.editor.has_side() {
                        let half = (tiles_rect.width() - crate::columns::gap()) * 0.5;
                        groups = vec![
                            (0, Rect::from_min_size(tiles_rect.min, Vec2::new(half, tiles_rect.height()))),
                            (1, Rect::from_min_max(Pos2::new(tiles_rect.left() + half + crate::columns::gap(), tiles_rect.top()), tiles_rect.max)),
                        ];
                    }
                    if self.editor.tear_out.is_some() && !self.tabs.is_empty() {
                        // Tearing a tab out from full width: go tiled so it can be docked.
                        self.editor_split = true;
                        ctx.request_repaint();
                    }
                    for (g, r) in groups {
                        if ui.input(|i| {
                            i.pointer.primary_pressed()
                                && i.pointer.interact_pos().is_some_and(|p| r.contains(p))
                        }) {
                            self.editor.focus_group_tab(g);
                        }
                        let focused = self.editor.focus_group == g;
                        ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                            render_editor_group(
                                ui,
                                &mut self.editor,
                                g,
                                &theme,
                                &settings_snapshot,
                                &self.atlas,
                                keys && focused,
                                &mut actions,
                            );
                        });
                    }
                    return;
                }

                let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                let default_r = self.editor_split_ratio.clamp(0.25, 0.75);
                self.tabs[tab_idx].sync_panels(
                    self.sidebar_visible,
                    self.sftp_visible,
                    split_mode,
                    tiles_rect.width(),
                    &self.island_w,
                    default_r,
                );
                {
                    // Second editor group: a tile right of the main editor while it has tabs.
                    let want_side = split_mode && self.editor.has_side();
                    let tab = &mut self.tabs[tab_idx];
                    let has = tab.tiles.contains(&TileKind::EditorSide);
                    if want_side && !has {
                        if !tab.show_tile(TileKind::EditorSide)
                            && !tab.tiles.split_tile(&TileKind::Editor, SplitDir::Horizontal, TileKind::EditorSide, false, 0.5)
                        {
                            tab.tiles.dock_at_root(SplitDir::Horizontal, TileKind::EditorSide, false, 0.5);
                        }
                    } else if !want_side && has {
                        tab.hide_tile(TileKind::EditorSide);
                        if self.tabs[tab_idx].focused_tile == TileKind::EditorSide {
                            self.tabs[tab_idx].focused_tile = TileKind::Editor;
                        }
                    }
                }

                {
                    let tab = &mut self.tabs[tab_idx];
                    if let Some(old) = tab.tiles_rect
                        && (old.size() - tiles_rect.size()).length() > 0.5
                    {
                        tab.tiles.keep_side_sizes(old, tiles_rect, crate::columns::gap());
                    }
                    tab.tiles_rect = Some(tiles_rect);
                }

                let mut tile_leaves: Vec<(TileKind, Rect)> = Vec::new();
                let mut tile_dividers = Vec::new();
                self.tabs[tab_idx].tiles.compute_layout(
                    tiles_rect,
                    crate::columns::gap(),
                    &mut tile_leaves,
                    &mut tile_dividers,
                );
                let zoomed = match self.tabs[tab_idx].zoomed {
                    Some(z) if tile_leaves.iter().any(|(k, _)| *k == z) => Some(z),
                    _ => {
                        self.tabs[tab_idx].zoomed = None;
                        None
                    }
                };
                if let Some(z) = zoomed {
                    tile_leaves = vec![(z, tiles_rect)];
                    tile_dividers.clear();
                }
                // Layout transitions: when a tile appears, closes, moves or is maximized,
                // every tile eases from where it was to its new rect (cubic ease-out, 200 ms).
                let tiles_animating = {
                    let tab_id = self.tabs[tab_idx].id;
                    let key = tile_shape_hash(&self.tabs[tab_idx].tiles, zoomed);
                    let now = ctx.input(|i| i.time);
                    let a = &mut self.tile_anim;
                    if a.tab != tab_id {
                        // Switching tabs shows the other layout at once.
                        a.tab = tab_id;
                        a.start = None;
                    } else if a.key != key && !a.shown.is_empty() {
                        a.from = std::mem::take(&mut a.shown);
                        a.start = Some(now);
                    }
                    a.key = key;
                    let mut moving = false;
                    if let Some(start) = a.start {
                        let t = (((now - start) / 0.20) as f32).clamp(0.0, 1.0);
                        if t >= 1.0 {
                            a.start = None;
                        } else {
                            let e = 1.0 - (1.0 - t).powi(3);
                            for (k, r) in tile_leaves.iter_mut() {
                                let from = a
                                    .from
                                    .iter()
                                    .find(|(fk, _)| fk == k)
                                    .map(|(_, fr)| *fr)
                                    .unwrap_or_else(|| Rect::from_center_size(r.center(), r.size() * 0.94));
                                *r = lerp_rect(from, *r, e);
                            }
                            tile_dividers.clear();
                            moving = true;
                            ctx.request_repaint();
                        }
                    }
                    a.shown = tile_leaves.clone();
                    moving
                };
                self.last_tile_rects = tile_leaves.clone();

                let active_pane_id = self.tabs[tab_idx].active_pane;
                let active_sid = self.tabs[tab_idx].active_session_id();
                let mut all_tab_sids = Vec::new();
                self.tabs[tab_idx].collect_session_ids(&mut all_tab_sids);
                let terminal_count = self.tabs[tab_idx].leaf_count();
                let is_split = terminal_count > 1;
                let can_zoom = self.tabs[tab_idx].tiles.leaf_kinds_len() > 1;
                let dragging_tile = self.tile_drag.as_ref().map(|(k, _)| *k);

                if dragging_tile.is_none()
                    && let Some(pos) = ui.input(|i| {
                        i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten()
                    })
                    && let Some((clicked_tile, _)) =
                        tile_leaves.iter().find(|(_, r)| r.contains(pos)).copied()
                {
                    self.tabs[tab_idx].focused_tile = clicked_tile;
                    match clicked_tile {
                        TileKind::Editor | TileKind::EditorSide => {
                            self.editor_focus = true;
                            self.sidebar.sftp.has_focus = false;
                            self.editor.focus_group_tab(u8::from(clicked_tile == TileKind::EditorSide));
                        }
                        TileKind::Files => {
                            self.editor_focus = false;
                            self.sidebar.sftp.has_focus = true;
                        }
                        TileKind::Sessions => {
                            self.editor_focus = false;
                            self.sidebar.sftp.has_focus = false;
                        }
                        TileKind::Terminal(_) => {
                            self.editor_focus = false;
                            self.sidebar.sftp.has_focus = false;
                            self.clear_text_edit_focus(ui.ctx());
                        }
                    }
                }

                let focused_tile = self.tabs[tab_idx].focused_tile;
                let allow_term_kbd = !modal_open
                    && !(split_mode && (self.editor_focus || focused_tile == TileKind::Editor))
                    && !self.search_overlay.open
                    && self.renaming_tab.is_none()
                    && !egui::Popup::is_any_open(ui.ctx());
                let editor_keys = (self.editor_focus || focused_tile == TileKind::Editor)
                    && !modal_open
                    && !self.command_palette.open;

                let mut newly_focused_pane = None;
                let mut active_pane_rect = tiles_rect;
                let mut drag_begin: Option<TileKind> = None;
                let mut new_sess_w: Option<f32> = None;
                let mut new_files_w: Option<f32> = None;
                let mut new_editor_w: Option<f32> = None;
                let now_inst = Instant::now();

                for (kind, rect) in &tile_leaves {
                    let rect = *rect;
                    if dragging_tile == Some(*kind) {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(16),
                            with_alpha(theme.bg_panel, 0.35),
                        );
                        ui.painter().rect_stroke(
                            rect.shrink(0.5),
                            CornerRadius::same(16),
                            Stroke::new(1.0, with_alpha(theme.border, 0.55)),
                            egui::StrokeKind::Inside,
                        );
                        continue;
                    }

                    match *kind {
                        TileKind::Sessions | TileKind::Files => {
                            if *kind == TileKind::Sessions {
                                new_sess_w = Some(rect.width());
                            } else {
                                new_files_w = Some(rect.width());
                            }
                            let frame = island_frame(&theme);
                            let m = frame.total_margin().sum();
                            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                                frame.show(ui, |ui| {
                                    ui.set_width((rect.width() - m.x).max(0.0));
                                    ui.set_height((rect.height() - m.y).max(0.0));
                                    let grab_id = if *kind == TileKind::Sessions {
                                        "ams_grab_sidebar_tile"
                                    } else {
                                        "ams_grab_files_tile"
                                    };
                                    if island_grab(ui, rect, grab_id, &theme) {
                                        drag_begin = Some(*kind);
                                    }
                                    if *kind == TileKind::Sessions {
                                        render_sidebar_drawer(
                                            ui,
                                            &self.atlas,
                                            &mut self.sidebar,
                                            &self.manager,
                                            &self.shells,
                                            active_sid.as_deref(),
                                            self.agent_port,
                                            &theme,
                                            &mut actions,
                                        );
                                    } else {
                                        render_sftp_island(
                                            ui,
                                            &self.atlas,
                                            &mut self.sidebar,
                                            &self.manager,
                                            active_sid.as_deref(),
                                            &theme,
                                            &mut actions,
                                        );
                                    }
                                });
                                ui.painter().line_segment(
                                    [
                                        Pos2::new(rect.left() + 18.0, rect.top() + 0.5),
                                        Pos2::new(rect.right() - 18.0, rect.top() + 0.5),
                                    ],
                                    Stroke::new(
                                        1.0,
                                        Color32::from_white_alpha(if theme.is_dark_ui { 22 } else { 140 }),
                                    ),
                                );
                            });
                        }
                        TileKind::Editor | TileKind::EditorSide => {
                            let group = u8::from(*kind == TileKind::EditorSide);
                            if group == 0 {
                                new_editor_w = Some(rect.width());
                            }
                            let settings_snapshot = self.manager.settings();
                            let focused = self.editor.focus_group == group;
                            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                                render_editor_group(
                                    ui,
                                    &mut self.editor,
                                    group,
                                    &theme,
                                    &settings_snapshot,
                                    &self.atlas,
                                    editor_keys && focused,
                                    &mut actions,
                                );
                            });
                            if std::mem::take(&mut self.editor.grab) {
                                drag_begin = Some(*kind);
                            }
                        }
                        TileKind::Terminal(pid) => {
                            let is_focused = pid == active_pane_id;
                            if is_focused {
                                active_pane_rect = rect;
                            }
                            let sess = self.tabs[tab_idx]
                                .find_session(pid)
                                .and_then(|sid| self.manager.get_session(&sid).map(|s| (sid, s)));
                            let Some((sid, sess)) = sess else {
                                // The pane lost its session (a restore or a connection that never
                                // came): say so, instead of leaving a black island.
                                let p = ui.painter();
                                p.rect_filled(rect, CornerRadius::same(16), theme.bg_terminal);
                                let c = rect.center();
                                p.text(
                                    c - Vec2::new(0.0, 22.0),
                                    egui::Align2::CENTER_CENTER,
                                    "Nothing is running here",
                                    FontId::proportional(13.5),
                                    theme.fg_primary,
                                );
                                p.text(
                                    c - Vec2::new(0.0, 3.0),
                                    egui::Align2::CENTER_CENTER,
                                    "The session of this pane is gone.",
                                    FontId::proportional(11.5),
                                    theme.fg_muted,
                                );
                                if terminal_count > 1 {
                                    let br = Rect::from_center_size(c + Vec2::new(0.0, 28.0), Vec2::new(96.0, 28.0));
                                    let b = ui.interact(br, egui::Id::NULL.with(("ams_empty_pane_close", pid)), egui::Sense::click());
                                    let p = ui.painter();
                                    p.rect_filled(
                                        br,
                                        CornerRadius::same(8),
                                        if b.hovered() { theme.accent.gamma_multiply(0.88) } else { theme.accent },
                                    );
                                    p.text(br.center(), egui::Align2::CENTER_CENTER, "Close pane", FontId::proportional(12.0), theme.on_accent());
                                    if b.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    if b.clicked() {
                                        actions.push(AppAction::ClosePane(pid));
                                    }
                                }
                                continue;
                            };
                            let view = self.pane_views.entry(sid.clone()).or_default();
                            let matches_slice = if is_focused && self.search_overlay.open {
                                self.search_overlay.matches.as_slice()
                            } else {
                                &[]
                            };
                            let active_match = if is_focused && self.search_overlay.open {
                                self.search_overlay.active_idx
                            } else {
                                None
                            };
                            let auto_reconnect_in_secs = self
                                .reconnect_at
                                .get(&sid)
                                .and_then(|at| {
                                    at.checked_duration_since(now_inst)
                                        .map(|d| d.as_secs().saturating_add(1))
                                })
                                .filter(|secs| *secs <= 300);

                            let opts = TerminalPaneOpts {
                                pane_id: pid,
                                is_split,
                                can_close: terminal_count > 1,
                                font_size: settings.font_size,
                                is_focused,
                                multi_exec_active: self.multi_exec && is_split,
                                broadcast_skip: self.broadcast_skip.contains(&sid),
                                can_zoom: can_zoom || zoomed.is_some(),
                                zoomed: zoomed.is_some(),
                                search_matches: matches_slice,
                                active_search_idx: active_match,
                                copy_on_select: settings.copy_on_select,
                                right_click_paste: settings.right_click_paste,
                                output_settings: settings.highlight_output.then_some(&settings),
                                allow_keyboard_capture: allow_term_kbd && !self.sidebar.sftp.has_focus,
                                cursor_style: settings.cursor_style,
                                cursor_smooth: settings.cursor_smooth,
                                command_spacing: settings.command_spacing,
                                history: settings.suggest_commands.then_some(&self.command_history),
                                suggest_with_tab: settings.suggest_with_tab,
                                recording: self.recordings.contains_key(&sid),
                                reconnecting: self.reconnecting.contains(&sid),
                                auto_reconnect_in_secs,
                                defer_resize: tiles_animating,
                                solo: !can_zoom && zoomed.is_none(),
                            };

                            let wres = render_terminal_pane(
                                ui,
                                rect,
                                &self.atlas,
                                &sess,
                                view,
                                &theme,
                                opts,
                                &mut actions,
                            );
                            if wres.tile_grabbed {
                                drag_begin = Some(TileKind::Terminal(pid));
                            }
                            if wres.clicked {
                                self.sidebar.sftp.has_focus = false;
                                self.editor_focus = false;
                                newly_focused_pane = Some((pid, sid.clone()));
                            }
                            if let Some(txt) = wres.copied_text {
                                self.copy_to_clipboard(&txt, Some("Copied to clipboard"));
                            }
                            if let Some(url) = wres.open_url {
                                if url.starts_with("http://") || url.starts_with("https://") {
                                    ctx.open_url(egui::OpenUrl::new_tab(url));
                                } else {
                                    self.open_terminal_path(&sess, &url, &mut actions);
                                }
                            }
                            if let Some((cols, rows)) = wres.resized_to {
                                let s_clone = sess.clone();
                                self.runtime.spawn(async move {
                                    let _ = s_clone.resize(cols, rows).await;
                                });
                            }
                            if wres.paste_requested
                                && let Some(clip) = self.read_clipboard()
                                && !clip.is_empty()
                            {
                                let targets = if self.multi_exec {
                                    all_tab_sids
                                        .iter()
                                        .filter(|t| **t == sid || !self.broadcast_skip.contains(*t))
                                        .cloned()
                                        .collect()
                                } else {
                                    vec![sid.clone()]
                                };
                                for target_sid in targets {
                                    if let Some(ts) = self.manager.get_session(&target_sid) {
                                        let bytes = clip.as_bytes().to_vec();
                                        self.runtime.spawn(async move {
                                            let _ = ts.send_user_bytes(&bytes).await;
                                        });
                                    }
                                }
                            }
                            if let Some(command) = &wres.command_entered {
                                self.command_history.record(&ams_core::command_history::place_of(&sess.kind), command);
                            }
                            if !wres.bytes_to_send.is_empty() {
                                let targets = if self.multi_exec {
                                    all_tab_sids
                                        .iter()
                                        .filter(|t| **t == sid || !self.broadcast_skip.contains(*t))
                                        .cloned()
                                        .collect()
                                } else {
                                    vec![sid.clone()]
                                };
                                for target_sid in targets {
                                    if let Some(ts) = self.manager.get_session(&target_sid) {
                                        let bytes = wres.bytes_to_send.clone();
                                        self.runtime.spawn(async move {
                                            let _ = ts.send_user_bytes(&bytes).await;
                                        });
                                    }
                                }
                            }
                        }
                    }
                }

                // Which tile gets the keys: with two or more terminals / editors on screen,
                // the others sit under a faint veil (it fades, so moving focus feels soft).
                {
                    let is_content = |k: &TileKind| {
                        matches!(k, TileKind::Terminal(_) | TileKind::Editor | TileKind::EditorSide)
                    };
                    let has_focus = |k: &TileKind| match (k, focused_tile) {
                        (TileKind::Terminal(pid), TileKind::Terminal(_)) => *pid == active_pane_id,
                        (k, f) => *k == f,
                    };
                    let content: Vec<&(TileKind, Rect)> =
                        tile_leaves.iter().filter(|(k, _)| is_content(k)).collect();
                    let any_focused = content.iter().any(|(k, _)| has_focus(k));
                    let veil_on = settings.dim_unfocused && content.len() > 1 && any_focused && dragging_tile.is_none();
                    // Terminals are near-black, so dark themes need a bit more to show.
                    let strength = settings.dim_strength.clamp(0.05, 0.6);
                    let max_a = 255.0 * if theme.is_dark_ui { strength } else { strength * 0.45 };
                    for (k, r) in content {
                        let t = ui.ctx().animate_bool_with_time(
                            egui::Id::NULL.with(("ams_tile_veil", *k)),
                            veil_on && !has_focus(k),
                            0.16,
                        );
                        if t > 0.01 {
                            ui.painter().rect_filled(
                                *r,
                                CornerRadius::same(16),
                                Color32::from_black_alpha((max_a * t) as u8),
                            );
                        }
                    }
                }

                // Files dragged out of the Files browser: drop on an editor to open them,
                // on a terminal to type their paths there.
                if dragging_tile.is_none()
                    && let Some(paths) = egui::DragAndDrop::payload::<Vec<String>>(&ctx)
                    && let Some(p) = ctx.pointer_latest_pos()
                    && let Some(&(kind, r)) = tile_leaves.iter().find(|(_, r)| r.contains(p))
                    && matches!(kind, TileKind::Editor | TileKind::EditorSide | TileKind::Terminal(_))
                {
                    let files_sid = self.sidebar.sftp.bound_session_id.clone();
                    let file_paths: Vec<(String, String)> = paths
                        .iter()
                        .filter(|path| {
                            !self.sidebar.sftp.entries.iter().any(|e| &e.path == *path && e.is_dir)
                        })
                        .map(|path| {
                            let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
                            (path.clone(), name)
                        })
                        .collect();
                    let is_editor = matches!(kind, TileKind::Editor | TileKind::EditorSide);
                    let hint = if is_editor {
                        match file_paths.len() {
                            0 => "Folders can't be opened in the editor".to_string(),
                            1 => format!("Open {} here", file_paths[0].1),
                            n => format!("Open {n} files here"),
                        }
                    } else if paths.len() == 1 {
                        "Type this path into the terminal".to_string()
                    } else {
                        format!("Type these {} paths into the terminal", paths.len())
                    };
                    ctx.data_mut(|d| d.insert_temp(egui::Id::NULL.with("ams_files_drop_hint"), hint));
                    let ok = !is_editor || !file_paths.is_empty();
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::NULL.with("ams_files_drop_layer"),
                    ));
                    let col = if ok { theme.accent } else { theme.status_err };
                    painter.rect_filled(r.shrink(1.0), CornerRadius::same(16), col.gamma_multiply(0.10));
                    painter.rect_stroke(
                        r.shrink(1.0),
                        CornerRadius::same(16),
                        egui::Stroke::new(2.0, col.gamma_multiply(0.85)),
                        egui::StrokeKind::Inside,
                    );
                    if ok && ctx.input(|i| i.pointer.any_released()) {
                        egui::DragAndDrop::clear_payload(&ctx);
                        match kind {
                            TileKind::Terminal(pid) => {
                                if let Some(target) = self.tabs[tab_idx].find_session(pid)
                                    && let Some(ts) = self.manager.get_session(&target)
                                {
                                    let text = paths
                                        .iter()
                                        .map(|p| terminal_path_arg(p, &ts.shell_type))
                                        .collect::<Vec<_>>()
                                        .join(" ");
                                    let bytes = format!("{text} ").into_bytes();
                                    self.runtime.spawn(async move {
                                        let _ = ts.send_user_bytes(&bytes).await;
                                    });
                                    self.tabs[tab_idx].active_pane = pid;
                                    self.tabs[tab_idx].focused_tile = kind;
                                    self.editor_focus = false;
                                    self.sidebar.sftp.has_focus = false;
                                }
                            }
                            _ => {
                                if let Some(sid) = files_sid {
                                    let group = u8::from(kind == TileKind::EditorSide);
                                    self.editor.focus_group_tab(group);
                                    self.editor.focus_group = group;
                                    self.tabs[tab_idx].focused_tile = kind;
                                    self.editor_focus = true;
                                    for (path, name) in file_paths {
                                        actions.push(AppAction::SftpOpenPreview {
                                            session_id: sid.clone(),
                                            remote_path: path,
                                            file_name: name,
                                        });
                                    }
                                }
                            }
                        }
                    }
                } else {
                    ctx.data_mut(|d| d.remove::<String>(egui::Id::NULL.with("ams_files_drop_hint")));
                }

                if let Some(z) = zoomed {
                    // Restore pill: says what is hidden and brings the layout back.
                    let hidden = self.tabs[tab_idx].tiles.leaf_kinds_len().saturating_sub(1);
                    let text = format!(
                        "Maximized · {hidden} tile{} hidden  ·  Restore  Ctrl+Shift+M",
                        if hidden == 1 { "" } else { "s" }
                    );
                    let font = egui::FontId::proportional(10.5);
                    let galley = ui.painter().layout_no_wrap(text, font, theme.fg_primary);
                    let size = galley.size() + Vec2::new(22.0, 7.0);
                    // Centred in the tile's header strip, clear of the content.
                    let header_mid = if matches!(z, TileKind::Terminal(_)) { 17.0 } else { 19.0 };
                    let pill = Rect::from_center_size(
                        Pos2::new(tiles_rect.center().x, tiles_rect.top() + header_mid),
                        size,
                    );
                    let resp = ui
                        .interact(pill, egui::Id::NULL.with("ams_zoom_restore_pill"), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::NULL.with("ams_zoom_pill_layer"),
                    ));
                    let fill = if resp.hovered() {
                        lerp_color(theme.bg_surface, theme.accent, 0.28)
                    } else {
                        lerp_color(theme.bg_surface, theme.accent, 0.14)
                    };
                    painter.rect_filled(pill, CornerRadius::same(10), fill);
                    painter.rect_stroke(
                        pill,
                        CornerRadius::same(10),
                        egui::Stroke::new(1.0, theme.accent.gamma_multiply(0.55)),
                        egui::StrokeKind::Inside,
                    );
                    painter.galley(pill.center() - galley.size() * 0.5, galley, theme.fg_primary);
                    if resp.clicked() {
                        actions.push(AppAction::ToggleZoomTile(None));
                    }
                }

                if dragging_tile.is_none() {
                    if let Some(w) = new_sess_w {
                        self.island_w[0] = w;
                    }
                    if let Some(w) = new_files_w {
                        self.island_w[1] = w;
                    }
                    if let Some(w) = new_editor_w {
                        self.island_w[2] = w;
                    }
                }

                if let Some((pid, sid)) = newly_focused_pane {
                    self.tabs[tab_idx].active_pane = pid;
                    self.tabs[tab_idx].focused_tile = TileKind::Terminal(pid);
                    self.manager.set_active_session_id(Some(sid));
                }

                // Transparent 12 px gaps between tiles: zero opaque divider at rest,
                // hover/drag accent pill, double-click resets ratio to 0.5.
                if dragging_tile.is_none() {
                    for (idx, div) in tile_dividers.iter().enumerate() {
                        if div.rect.width() < 2.0 || div.rect.height() < 2.0 {
                            continue;
                        }
                        let resp = ui.interact(
                            div.rect,
                            egui::Id::NULL.with(("ams_tile_div", idx, div.path.clone())),
                            egui::Sense::click_and_drag(),
                        );
                        if resp.hovered() || resp.dragged() {
                            let is_h = div.dir == SplitDir::Horizontal;
                            ctx.set_cursor_icon(if is_h {
                                egui::CursorIcon::ResizeHorizontal
                            } else {
                                egui::CursorIcon::ResizeVertical
                            });
                            let pill = if is_h {
                                Vec2::new(3.0, 44.0)
                            } else {
                                Vec2::new(44.0, 3.0)
                            };
                            ui.painter().rect_filled(
                                Rect::from_center_size(div.rect.center(), pill),
                                CornerRadius::same(2),
                                theme.accent.gamma_multiply(0.85),
                            );
                        }
                        if resp.double_clicked() {
                            self.tabs[tab_idx].tiles.set_ratio_by_path(&div.path, 0.5);
                        } else if resp.dragged() {
                            let delta = if div.dir == SplitDir::Horizontal {
                                resp.drag_delta().x
                            } else {
                                resp.drag_delta().y
                            };
                            if delta.abs() > 0.01 && div.avail > 1.0 {
                                let new_first = div.first_size + delta;
                                self.tabs[tab_idx]
                                    .tiles
                                    .set_ratio_by_path(&div.path, new_first / div.avail);
                            }
                        }
                    }
                }

                if self.tile_drag.is_none()
                    && let Some(kind) = drag_begin
                    && tile_leaves.len() > 1
                {
                    let label = match kind {
                        TileKind::Terminal(pid) => self.tabs[tab_idx]
                            .find_session(pid)
                            .and_then(|sid| self.manager.get_session(&sid))
                            .map(|s| shorten_windows_title(&s.display_title(), &s.base_title()))
                            .unwrap_or_else(|| "Terminal".to_string()),
                        other => other.label().to_string(),
                    };
                    self.tile_drag = Some((kind, label));
                }

                if let Some(id) = self.editor.tear_out.take()
                    && self.tile_drag.is_none()
                    && let Some(d) = self.editor.docs.iter().find(|d| d.id == id)
                {
                    self.torn_doc = Some(id);
                    self.tile_drag = Some((TileKind::Terminal(PaneId::MAX), d.name.clone()));
                }

                if let Some((drag_kind, drag_label)) = self.tile_drag.clone() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    let pointer = ctx.input(|i| i.pointer.hover_pos());
                    // An editor tab dragged out: over another editor's tab bar or middle it
                    // joins that editor; over its own editor's middle it goes nowhere; near
                    // a tile's edges it splits as usual.
                    let torn_group = self
                        .torn_doc
                        .and_then(|id| self.editor.docs.iter().find(|d| d.id == id))
                        .map(|d| d.group);
                    let resolved = pointer.and_then(|p| {
                        if let Some(group) = torn_group
                            && let Some(&(target, r)) = tile_leaves
                                .iter()
                                .find(|(k, r)| matches!(k, TileKind::Editor | TileKind::EditorSide) && r.contains(p))
                        {
                            let in_header = p.y < r.top() + 44.0;
                            let in_middle = r.shrink2(r.size() * 0.24).contains(p);
                            if in_header || in_middle {
                                let own = (target == TileKind::EditorSide) == (group == 1);
                                return (!own).then_some((
                                    DropTarget::OnTile { target, zone: crate::tiling::DropZone::Swap },
                                    r,
                                ));
                            }
                        }
                        resolve_drop_target(tiles_rect, &tile_leaves, &drag_kind, p)
                    });

                    if let Some((drop_target, preview_rect)) = resolved {
                        ui.painter().rect_filled(
                            preview_rect,
                            CornerRadius::same(14),
                            with_alpha(theme.accent, 0.14),
                        );
                        ui.painter().rect_stroke(
                            preview_rect.shrink(1.0),
                            CornerRadius::same(14),
                            Stroke::new(2.0, with_alpha(theme.accent, 0.85)),
                            egui::StrokeKind::Inside,
                        );
                        let (zone, is_edge) = match drop_target {
                            DropTarget::OnTile { zone, .. } => (zone, false),
                            DropTarget::WorkspaceEdge(zone) => (zone, true),
                        };
                        let pill_text = if torn_group.is_some() && zone == crate::tiling::DropZone::Swap {
                            "Move to this editor"
                        } else {
                            zone.label(is_edge)
                        };
                        let pill_w = ui
                            .painter()
                            .layout_no_wrap(pill_text.to_string(), egui::FontId::proportional(11.5), theme.fg_primary)
                            .size()
                            .x
                            + 28.0;
                        let pill_rect =
                            Rect::from_center_size(preview_rect.center(), Vec2::new(pill_w, 26.0));
                        ui.painter().rect_filled(
                            pill_rect,
                            CornerRadius::same(13),
                            theme.bg_surface,
                        );
                        ui.painter().rect_stroke(
                            pill_rect,
                            CornerRadius::same(13),
                            Stroke::new(1.0, theme.accent),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            pill_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            pill_text,
                            egui::FontId::proportional(11.5),
                            theme.fg_primary,
                        );
                    }

                    // A small pill with the name next to the pointer: the drop preview already
                    // says what will happen, so the ghost stays out of the way.
                    if let Some(p) = pointer {
                        egui::Area::new(egui::Id::NULL.with("ams_tile_drag_ghost"))
                            .order(egui::Order::Tooltip)
                            .fixed_pos(Pos2::new(p.x + 14.0, p.y + 10.0))
                            .interactable(false)
                            .show(&ctx, |ui| {
                                egui::Frame::new()
                                    .fill(theme.bg_panel)
                                    .stroke(Stroke::new(1.0, theme.accent))
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(egui::Margin::symmetric(10, 5))
                                    .shadow(egui::Shadow {
                                        offset: [0, 6],
                                        blur: 16,
                                        spread: 0,
                                        color: Color32::from_black_alpha(120),
                                    })
                                    .show(ui, |ui| {
                                        ui.set_max_width(240.0);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(drag_label)
                                                    .size(12.0)
                                                    .color(theme.fg_primary),
                                            )
                                            .truncate(),
                                        );
                                    });
                            });
                    }

                    // A terminal pulled up onto the tab bar becomes a tab of its own.
                    let to_new_tab = match drag_kind {
                        TileKind::Terminal(pid) if pid != PaneId::MAX && self.torn_doc.is_none() => {
                            self.tabs[tab_idx].leaf_count() > 1
                                && pointer.is_some_and(|p| p.y < tiles_rect.top() - 6.0)
                        }
                        _ => false,
                    };
                    if to_new_tab && let Some(p) = pointer {
                        let lp = ctx.layer_painter(egui::LayerId::new(
                            egui::Order::Tooltip,
                            egui::Id::NULL.with("ams_new_tab_hint"),
                        ));
                        let g = lp.layout_no_wrap(
                            "Release to open in a new tab".to_string(),
                            egui::FontId::proportional(11.5),
                            theme.fg_primary,
                        );
                        let hint = Rect::from_min_size(Pos2::new(p.x + 14.0, p.y + 38.0), g.size() + Vec2::new(20.0, 10.0));
                        lp.rect_filled(hint, CornerRadius::same(9), theme.bg_surface);
                        lp.rect_stroke(hint, CornerRadius::same(9), Stroke::new(1.0, theme.accent), egui::StrokeKind::Inside);
                        lp.galley(hint.center() - g.size() * 0.5, g, theme.fg_primary);
                    }

                    let cancelled = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                    let released = ctx.input(|i| !i.pointer.any_down());
                    if (cancelled || released)
                        && to_new_tab
                        && !cancelled
                        && let TileKind::Terminal(pid) = drag_kind
                    {
                        self.tile_drag = None;
                        self.pane_to_new_tab(tab_idx, pid);
                    } else if cancelled || released {
                        self.tile_drag = None;
                        let torn = self.torn_doc.take();
                        if let Some(doc_id) = torn
                            && !cancelled
                            && let Some((drop_target, _)) = resolved
                        {
                            self.dock_torn_tab(tab_idx, doc_id, drop_target);
                        } else if torn.is_none()
                            && !cancelled
                            && let Some((drop_target, _)) = resolved
                        {
                            let def_ratio = match drag_kind {
                                TileKind::Sessions => (self.island_w[0]
                                    / tiles_rect.width().max(600.0))
                                .clamp(0.16, 0.36),
                                TileKind::Files => (self.island_w[1]
                                    / tiles_rect.width().max(600.0))
                                .clamp(0.01, 0.38),
                                _ => 0.34,
                            };
                            self.tabs[tab_idx]
                                .tiles
                                .move_tile(&drag_kind, &drop_target, def_ratio);
                        }
                    }
                    ctx.request_repaint();
                }

                let active_sess = self
                    .active_session_id()
                    .and_then(|id| self.manager.get_session(&id));
                render_search_overlay(
                    ui,
                    active_pane_rect,
                    &mut self.search_overlay,
                    active_sess.as_ref(),
                    &solid_theme,
                );
            });

        // ====================================================================
        // 6. Floating dock
        // ====================================================================
        // Until the user moves it, the dock stays glued to the bottom; a saved spot scales with the window.
        let screen_size = ctx.content_rect().size();
        let dock_resized = (screen_size - self.dock_last_screen).abs().max_elem() > 0.5;
        self.dock_last_screen = screen_size;
        if dock_mode == ams_core::DockMode::Floating {
            let place = self.dock_place || dock_resized || settings.dock_pos.is_none();
            render_dock(
                &ctx,
                &self.atlas,
                self.dock_state(&settings, place),
                &settings.keybindings,
                &solid_theme,
                &mut actions,
            );
        }

        self.dock_place = false;

        // Floating toast pill anchored bottom-right of the workspace content.
        if let Some(anchor) = toast_anchor
            && let Some((msg, at)) = &self.toast
        {
            let elapsed = at.elapsed().as_secs_f32();
            let total = self.toast_total().as_secs_f32();
            if elapsed < total {
                let fade = 0.4_f32;
                let remaining = total - elapsed;
                let alpha = if remaining < fade {
                    (remaining / fade).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                render_toast_pill(&ctx, anchor, msg, alpha, self.toast_error, &solid_theme);
            }
        }

        // ====================================================================
        // 6. Floating Modals
        // ====================================================================
        let editor_lists = self
            .session_editor
            .as_ref()
            .map(|ed| SessionEditorLists {
                folders: self.manager.session_folders().into_keys().collect(),
                jump_hosts: self
                    .manager
                    .saved_sessions()
                    .into_iter()
                    .filter(|s| s.protocol == SavedProtocol::Ssh && s.id != ed.id)
                    .map(|s| s.name)
                    .collect(),
            })
            .unwrap_or_default();
        render_session_editor_modal(
            &ctx,
            &self.atlas,
            &mut self.session_editor,
            &self.shells,
            &editor_lists,
            &solid_theme,
            &mut actions,
        );
        render_snippet_editor_modal(
            &ctx,
            &self.atlas,
            &mut self.snippet_editor,
            &solid_theme,
            &mut actions,
        );
        render_snippet_prompt_modal(
            &ctx,
            &self.atlas,
            &mut self.snippet_prompt,
            &solid_theme,
            &mut actions,
        );
        render_host_key_modal(&ctx, &self.atlas, &mut self.host_key_queue, &solid_theme);
        let open_files: Vec<(u64, String, String)> = if self.command_palette.open {
            self.editor
                .docs
                .iter()
                .map(|d| {
                    let origin = if d.on_this_pc() { THIS_PC.to_string() } else { d.origin.clone() };
                    (d.id, d.name.clone(), origin)
                })
                .collect()
        } else {
            Vec::new()
        };
        render_command_palette(
            &ctx,
            &self.atlas,
            &mut self.command_palette,
            &self.manager,
            &self.shells,
            &open_files,
            &solid_theme,
            &mut actions,
        );
        let win_btn = Vec2::new((46.0 * bar_scale(settings.top_bar_scale)).round(), top_bar_height(&settings));
        crate::welcome::render_whats_new(&ctx, &mut self.whats_new, &self.atlas, &solid_theme, win_btn, &mut actions);
        // A question about a server's key comes first.
        if self.host_key_queue.is_empty() && self.snippet_prompt.is_none() {
            crate::tour::render_tour(
                &ctx,
                &mut self.tour,
                &self.manager.settings().keybindings,
                &self.atlas,
                &solid_theme,
                win_btn,
                &mut actions,
            );
        }
        self.settings_modal.agent_port = self.agent_port;
        render_settings_modal(
            &ctx,
            &mut self.settings_modal,
            &self.manager,
            &self.atlas,
            &mut actions,
        );

        if let Some((id, name)) = self.pending_delete_session.clone() {
            use crate::sidebar::{Part, dialog_shell, dlg_button, dlg_danger};
            let mut decision: Option<bool> = None;
            let closed = dialog_shell(&ctx, "ams_delete_session", "Delete this session?", &name, 400.0, &solid_theme, |ui, part| match part {
                Part::Body => {
                    ui.label(
                        egui::RichText::new("The saved connection and its stored password will be removed. This can't be undone.")
                            .size(12.5)
                            .color(solid_theme.fg_primary),
                    );
                }
                Part::Footer => {
                    if dlg_danger(ui, "Delete", &solid_theme).clicked() {
                        decision = Some(true);
                    }
                    if dlg_button(ui, "Cancel", false, &solid_theme).clicked() {
                        decision = Some(false);
                    }
                }
            });
            if closed && decision.is_none() {
                decision = Some(false);
            }
            match decision {
                Some(true) => {
                    actions.push(AppAction::DeleteSavedSession(id));
                    self.pending_delete_session = None;
                }
                Some(false) => self.pending_delete_session = None,
                None => {}
            }
        }

        if let Some(drop) = self.pending_drop.as_ref() {
            #[derive(PartialEq)]
            enum Choice {
                Upload,
                Open,
                Cancel,
            }
            let mut choice: Option<Choice> = None;
            let n = drop.files.len();
            let what = if n == 1 {
                std::path::Path::new(&drop.files[0])
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                format!("{n} files")
            };
            use crate::sidebar::{Part, dialog_shell, dlg_button};
            // The title of a terminal is often `user@host: folder`.
            let host = drop.host.split(": ").next().unwrap_or_default();
            let closed = dialog_shell(&ctx, "ams_dropped_files", "Upload or open?", &what, 440.0, &solid_theme, |ui, part| match part {
                Part::Body => {
                    ui.label(egui::RichText::new("Upload to").size(11.0).color(solid_theme.fg_muted));
                    ui.label(egui::RichText::new(format!("{host}  \u{b7}  {}", drop.remote_dir)).size(12.5).color(solid_theme.fg_primary));
                    ui.label(egui::RichText::new("Or open it here, in the editor.").size(12.0).color(solid_theme.fg_muted));
                }
                Part::Footer => {
                    if dlg_button(ui, "Upload", true, &solid_theme).clicked() {
                        choice = Some(Choice::Upload);
                    }
                    if dlg_button(ui, "Open", false, &solid_theme).clicked() {
                        choice = Some(Choice::Open);
                    }
                    if dlg_button(ui, "Cancel", false, &solid_theme).clicked() {
                        choice = Some(Choice::Cancel);
                    }
                }
            });
            if closed && choice.is_none() {
                choice = Some(Choice::Cancel);
            }
            if let Some(choice) = choice
                && let Some(drop) = self.pending_drop.take()
            {
                match choice {
                    Choice::Upload => actions.push(AppAction::SftpUploadPaths {
                        session_id: drop.session_id,
                        remote_dir: drop.remote_dir,
                        paths: drop.files,
                    }),
                    Choice::Open => {
                        actions.extend(drop.files.into_iter().map(AppAction::EditorOpenLocal))
                    }
                    Choice::Cancel => {}
                }
            }
        }

        self.render_transfers(&ctx, &solid_theme);

        self.watch_sessions(&ctx, &mut actions);
        self.process_actions(actions, &ctx);
        self.sync_sftp_follow(&ctx);
        self.editor_poll_follow(&ctx);
        self.poll_active_telemetry(&ctx);

        let mut next_repaint: Option<Duration> = None;
        if self.toast.is_some() || self.manager.any_ai_active() {
            next_repaint = Some(Duration::from_millis(500));
        }
        if let Some((_, at)) = &self.toast {
            let total = self.toast_total();
            let fade = Duration::from_millis(400);
            let elapsed = at.elapsed();
            if elapsed < total {
                let remaining = total - elapsed;
                let wait = if remaining <= fade {
                    Duration::from_millis(16)
                } else {
                    remaining - fade
                };
                next_repaint = Some(match next_repaint {
                    Some(current) => current.min(wait),
                    None => wait,
                });
            }
        }
        if !self.transfers.is_empty() {
            let tick = Duration::from_millis(100);
            next_repaint = Some(next_repaint.map_or(tick, |w| w.min(tick)));
        }
        if settings.ssh_telemetry
            && !self.show_home
            && let Some(sid) = self.active_session_id()
            && !self.telemetry.unsupported.contains(&sid)
            && let Some(sess) = self.manager.get_session(&sid)
            && matches!(sess.kind, ams_core::SessionKind::Ssh { .. })
            && matches!(sess.status(), ams_core::SessionStatus::Connected)
        {
            let tick = Duration::from_secs(5);
            next_repaint = Some(next_repaint.map_or(tick, |w| w.min(tick)));
        }
        if let Some(wait) = next_repaint {
            ctx.request_repaint_after(wait);
        }
    }
}

impl eframe::App for AmsTermApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        cap_window_size(ui.ctx());
        self.render_ui(ui);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // The window is transparent; every surface paints its own (possibly see-through) fill.
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self) {
        self.refresh_term_cwds();
        self.save_workspace();
        self.manager.flush_settings();
        if let Some(cb) = self.on_exit_cb.take() {
            cb();
        }
        let mgr = self.manager.clone();
        self.runtime.block_on(async move {
            // A hung SSH teardown must not freeze app shutdown.
            let _ = tokio::time::timeout(Duration::from_secs(3), mgr.close_all_sessions()).await;
        });
        ams_core::runtime_info::remove_runtime_info();
    }
}

pub(crate) fn shorten_windows_title(raw: &str, base: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.ends_with("powershell.exe") {
        return "PowerShell".to_string();
    }
    if lower.ends_with("pwsh.exe") {
        return "PowerShell 7".to_string();
    }
    if lower.ends_with("cmd.exe") {
        return "Command Prompt".to_string();
    }
    if lower.ends_with("bash.exe") || lower.starts_with("mingw64:") || lower.starts_with("mingw32:") {
        return "Git Bash".to_string();
    }
    // Shells over SSH set the title to `user@host: /current/dir`: the host part names it.
    if let Some((who, _cwd)) = raw.split_once(':')
        && who.contains('@')
        && !who.contains(char::is_whitespace)
    {
        return who.to_string();
    }
    if (raw.contains(":\\") || raw.contains('/'))
        && let Some(file_name) = raw.rsplit(['\\', '/']).next()
        && !file_name.is_empty()
    {
        return file_name.to_string();
    }
    if raw.trim().is_empty() {
        base.to_string()
    } else {
        raw.to_string()
    }
}

/// `(mtime, size)` identity of a remote file; `None` when it can't be trusted (symlink, no mtime).
fn entry_stamp(e: &ams_core::SftpEntry) -> Option<(u64, u64)> {
    if e.is_symlink {
        return None;
    }
    e.modified_unix.map(|m| (m, e.size))
}

fn meta_stamp(m: &std::fs::Metadata) -> Option<(u64, u64)> {
    let secs = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some((secs, m.len()))
}

/// Current stamp of a file: over SFTP when `sftp` is given, otherwise on the local disk.
async fn fetch_stamp(
    sftp: Option<&Arc<dyn ams_core::SftpClient>>,
    path: &str,
) -> Option<(u64, u64)> {
    match sftp {
        Some(f) => f.stat(path).await.ok().and_then(|e| entry_stamp(&e)),
        None => tokio::fs::metadata(path).await.ok().and_then(|m| meta_stamp(&m)),
    }
}

fn parse_quick_connect(spec: &str) -> Option<OpenSshRequest> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (username, host_port) = if let Some((u, rest)) = trimmed.split_once('@') {
        (u.trim().to_string(), rest.trim())
    } else {
        (
            std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .unwrap_or_else(|_| "root".to_string()),
            trimmed,
        )
    };
    let (host, port) = if let Some((h, p)) = host_port.rsplit_once(':')
        && let Ok(port_num) = p.parse::<u16>()
    {
        (h.trim().to_string(), port_num)
    } else {
        (host_port.to_string(), 22)
    };
    if host.is_empty() {
        return None;
    }
    Some(OpenSshRequest {
        saved_id: None,
        host: Some(host),
        port: Some(port),
        username: Some(username),
        password: None,
        key_path: None,
        passphrase: None,
        auth_method: None,
        cols: None,
        rows: None,
        title: None,
        strict_host_key: None,
        jump_host: None,
        jump_resolved: None,
        agent_forwarding: false,
        x11_forwarding: false,
    })
}

struct DockState {
    sidebar_visible: bool,
    sidebar_tab: SidebarTab,
    sftp_visible: bool,
    editor_docs: usize,
    editor_visible: bool,
    multi_exec: bool,
    /// The focused terminal is an SSH session (SFTP only makes sense then).
    has_ssh: bool,
    /// Panes in the active tab (broadcast typing needs at least two).
    pane_count: usize,
    opacity: f32,
    scale: f32,
    saved_pos: Option<[f32; 2]>,
    place: bool,
}

fn island_frame(theme: &AppTheme) -> egui::Frame {
    egui::Frame::new()
        .fill(theme.bg_panel)
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0, theme.border))
        .shadow(egui::Shadow {
            offset: [0, 10],
            blur: 30,
            spread: 0,
            color: Color32::from_black_alpha(if theme.is_dark_ui { 165 } else { 52 }),
        })
        .inner_margin(egui::Margin::same(12))
}

fn dock_button(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    tooltip: &str,
    active: bool,
    ds: f32,
    theme: &AppTheme,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat((42.0 * ds).round()), egui::Sense::click());
    let ctx = ui.ctx().clone();
    let id = response.id;

    // Dock magnification: icons swell towards the pointer and the hovered one lifts.
    let pointer = ctx.input(|i| i.pointer.hover_pos());
    let near = pointer
        .filter(|p| p.y > rect.top() - 26.0 && p.y < rect.bottom() + 14.0)
        .map(|p| {
            let falloff = 1.0 - ((p.x - rect.center().x).abs() / (78.0 * ds)).clamp(0.0, 1.0);
            falloff * falloff * (3.0 - 2.0 * falloff)
        })
        .unwrap_or(0.0);
    let swell = ctx.animate_value_with_time(id.with("swell"), near, 0.11);
    let hover = ctx.animate_bool_with_time(id.with("hover"), response.hovered(), 0.10);
    let press = ctx.animate_bool_with_time(
        id.with("press"),
        response.is_pointer_button_down_on(),
        0.06,
    );
    let on = ctx.animate_bool_with_time(id.with("on"), active, 0.16);

    let scale = (1.0 + 0.38 * swell) * (1.0 - 0.10 * press);
    let lift = -(7.0 * swell + 3.0 * hover);
    let center = Pos2::new(rect.center().x, rect.center().y + lift);
    let painter = ui.painter();

    // Resting plate for the active item + glow when hovered.
    if on > 0.01 {
        painter.rect_filled(
            rect,
            CornerRadius::same(14),
            with_alpha(theme.fg_primary, 0.10 * on),
        );
    }
    if hover > 0.01 {
        for (r, a) in [(26.0 * ds, 0.05), (20.0 * ds, 0.07), (15.0 * ds, 0.09)] {
            painter.circle_filled(center, r * (0.9 + 0.1 * hover), with_alpha(theme.accent, a * hover));
        }
    }
    let col = lerp_color(theme.fg_muted, theme.fg_primary, hover.max(on));
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_center_size(center, Vec2::splat(atlas.dock_icon_size(20.0 * ds) * scale)),
        col,
    );
    if on > 0.01 {
        painter.circle_filled(
            Pos2::new(rect.center().x, rect.bottom() - 3.5),
            2.0 * on,
            theme.accent,
        );
    }

    // Floating label above the hovered item.
    if hover > 0.02 {
        let layer = egui::LayerId::new(egui::Order::Tooltip, id.with("label"));
        let lp = ctx.layer_painter(layer);
        let galley = lp.layout_no_wrap(
            tooltip.to_string(),
            FontId::proportional(11.5),
            with_alpha(theme.fg_primary, hover),
        );
        let size = galley.size() + Vec2::new(18.0, 10.0);
        let mut min = Pos2::new(
            rect.center().x - size.x * 0.5,
            rect.top() - 14.0 - size.y - 6.0 * hover,
        );
        let screen = ctx.content_rect();
        min.x = min.x.clamp(screen.left() + 8.0, (screen.right() - size.x - 8.0).max(8.0));
        let pill = Rect::from_min_size(min, size);
        lp.rect_filled(
            pill.translate(Vec2::new(0.0, 4.0)).expand(1.0),
            CornerRadius::same(10),
            Color32::from_black_alpha((70.0 * hover) as u8),
        );
        lp.rect_filled(pill, CornerRadius::same(9), with_alpha(theme.bg_surface, hover));
        lp.rect_stroke(
            pill,
            CornerRadius::same(9),
            Stroke::new(1.0, with_alpha(theme.fg_primary, 0.14 * hover)),
            egui::StrokeKind::Inside,
        );
        lp.galley(pill.min + Vec2::new(9.0, 5.0), galley, theme.fg_primary);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// How the dock's buttons are drawn: the magnifying floating pill, compact
/// toggles in the tab bar, or a vertical rail on the left edge.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DockStyle {
    Floating,
    Bar,
    Rail,
}

/// Number of buttons `dock_items` will draw (for sizing the tab-bar slot).
fn dock_item_count(st: &DockState) -> usize {
    1 + usize::from(st.has_ssh || st.sftp_visible)
        + usize::from(st.editor_docs > 0)
        + 3
        + usize::from(st.pane_count > 1 || st.multi_exec)
        + 1
}

/// Compact dock toggle for the tab bar / left rail: no magnification, plain tooltip.
fn compact_dock_button(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    tooltip: &str,
    active: bool,
    theme: &AppTheme,
    rail: bool,
    ds: f32,
) -> egui::Response {
    let size = (if rail { Vec2::splat(36.0) } else { Vec2::new(28.0, 26.0) } * ds).round();
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, CornerRadius::same(8), with_alpha(theme.fg_primary, 0.11));
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(8), with_alpha(theme.fg_primary, 0.06));
    }
    // Inactive icons sit between muted and primary so they read on every backdrop.
    let col = if active || hovered {
        theme.fg_primary
    } else {
        lerp_color(theme.fg_muted, theme.fg_primary, 0.45)
    };
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_center_size(rect.center(), Vec2::splat(atlas.dock_icon_size(if rail { 20.0 } else { 17.0 } * ds).round())),
        col,
    );
    if active {
        let dot = if rail {
            Pos2::new(rect.left() + 2.0, rect.center().y)
        } else {
            Pos2::new(rect.center().x, rect.bottom() - 2.0)
        };
        painter.circle_filled(dot, 1.8, theme.accent);
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

/// The dock's buttons, laid out by the caller's `ui` (horizontal or vertical).
fn dock_items(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    st: &DockState,
    keys: &std::collections::BTreeMap<String, String>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
    style: DockStyle,
) {
    let tip = |label: &str, id: &str| {
        let k = crate::keymap::shortcut_text(keys, id);
        if k.is_empty() { label.to_string() } else { format!("{label} · {k}") }
    };
    let button = |ui: &mut egui::Ui, icon: PixelIcon, label: &str, active: bool| match style {
        DockStyle::Floating => dock_button(ui, atlas, icon, label, active, st.scale, theme),
        DockStyle::Bar => compact_dock_button(ui, atlas, icon, label, active, theme, false, st.scale),
        DockStyle::Rail => compact_dock_button(ui, atlas, icon, label, active, theme, true, st.scale),
    };
    let panel = |ui: &mut egui::Ui,
                 actions: &mut Vec<AppAction>,
                 tab: SidebarTab,
                 icon: PixelIcon,
                 label: String| {
        let active = st.sidebar_visible && st.sidebar_tab == tab;
        if button(ui, icon, &label, active).clicked() {
            actions.push(if active {
                AppAction::ToggleSidebar
            } else {
                AppAction::SelectSidebarTab(tab)
            });
        }
    };
    panel(
        ui,
        actions,
        SidebarTab::Sessions,
        PixelIcon::SshServer,
        format!(
            "Sessions & hosts · {} / {}",
            crate::keymap::shortcut_text(keys, "sidebar.toggle"),
            crate::keymap::shortcut_text(keys, "panel.sessions"),
        ),
    );
    if (st.has_ssh || st.sftp_visible)
        && button(
            ui,
            PixelIcon::Sftp,
            &tip("Files of the server, next to the terminal", "sftp.toggle"),
            st.sftp_visible,
        )
        .clicked()
    {
        actions.push(AppAction::ToggleSftpPanel);
    }
    if st.editor_docs > 0 {
        let n = st.editor_docs;
        let label = format!(
            "Editor ↔ Terminal · {n} open file{}",
            if n == 1 { "" } else { "s" }
        );
        if button(ui, PixelIcon::FileCode, &tip(&label, "editor.toggle"), st.editor_visible).clicked() {
            actions.push(if st.editor_visible {
                AppAction::EditorHide
            } else {
                AppAction::EditorShow
            });
        }
    }
    panel(ui, actions, SidebarTab::Snippets, PixelIcon::Snippets, tip("Snippets & macros", "panel.snippets"));
    panel(ui, actions, SidebarTab::Tunnels, PixelIcon::Tunnel, tip("SSH tunnels", "panel.tunnels"));
    panel(ui, actions, SidebarTab::AiHub, PixelIcon::AiRobot, tip("AI Hub & MCP", "panel.ai"));
    let div_col = theme.fg_muted.gamma_multiply(0.5);
    match style {
        DockStyle::Rail => {
            ui.add_space(2.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(18.0 * st.scale, 1.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 0.0, div_col.gamma_multiply(0.75));
            ui.add_space(2.0);
        }
        DockStyle::Bar => v_divider(ui, 16.0 * st.scale, div_col),
        DockStyle::Floating => {
            ui.add_space(2.0);
            v_divider(ui, 22.0 * st.scale, div_col);
            ui.add_space(2.0);
        }
    }
    if (st.pane_count > 1 || st.multi_exec)
        && button(
            ui,
            PixelIcon::MultiExec,
            &tip(
                if st.multi_exec {
                    "Broadcast typing: ON — typing goes to every pane"
                } else {
                    "Broadcast typing to all panes"
                },
                "broadcast",
            ),
            st.multi_exec,
        )
        .clicked()
    {
        actions.push(AppAction::ToggleMultiExec);
    }
    if button(ui, PixelIcon::Settings, &tip("Settings", "settings"), false).clicked() {
        actions.push(AppAction::OpenSettingsModal);
    }
}

fn render_dock(
    ctx: &egui::Context,
    atlas: &PixelIconAtlas,
    st: DockState,
    keys: &std::collections::BTreeMap<String, String>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    // Draggable anywhere; double-click the dock's background to bring it back.
    let screen = ctx.content_rect();
    let mut area = egui::Area::new(egui::Id::NULL.with("ams_dock"))
        .order(egui::Order::Foreground)
        .movable(true)
        .sense(egui::Sense::click_and_drag())
        .constrain(true)
        .pivot(egui::Align2::CENTER_BOTTOM);
    if st.place {
        let pos = match st.saved_pos {
            Some([fx, fy]) => egui::pos2(fx * screen.width(), fy * screen.height()),
            None => egui::pos2(screen.center().x, screen.bottom() - 10.0),
        };
        area = area.current_pos(pos);
    }
    let drag_flag = egui::Id::NULL.with("ams_dock_dragging");
    let dragging = ctx.data(|d| d.get_temp::<bool>(drag_flag)).unwrap_or(false);
    if dragging {
        area = egui::Area::new(egui::Id::NULL.with("ams_dock"))
            .order(egui::Order::Foreground)
            .movable(true)
            .sense(egui::Sense::click_and_drag())
            .constrain(true)
            .pivot(egui::Align2::CENTER_BOTTOM);
    }
    let out = area
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(with_alpha(theme.bg_surface, st.opacity))
                .corner_radius(CornerRadius::same(22))
                .stroke(Stroke::new(1.0, theme.fg_primary.gamma_multiply(0.16)))
                .shadow(egui::Shadow {
                    offset: [0, 12],
                    blur: 34,
                    spread: 0,
                    color: Color32::from_black_alpha(if theme.is_dark_ui { 170 } else { 56 }),
                })
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        dock_items(ui, atlas, &st, keys, theme, actions, DockStyle::Floating);
                    });
                });
        });
    let r = out.response;
    ctx.data_mut(|d| d.insert_temp(drag_flag, r.dragged()));
    if r.drag_stopped() && screen.width() > 1.0 && screen.height() > 1.0 {
        actions.push(AppAction::SetDockPos(Some([
            r.rect.center().x / screen.width(),
            r.rect.bottom() / screen.height(),
        ])));
    } else if r.double_clicked() {
        actions.push(AppAction::SetDockPos(None));
    }
}

fn tab_rename_id(tab_id: u64) -> egui::Id {
    egui::Id::unique(("ams_tab_rename", tab_id))
}

fn with_alpha(color: Color32, alpha: f32) -> Color32 {
    let a = (color.a() as f32 * alpha.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}

fn v_divider(ui: &mut egui::Ui, height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, height), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, color.gamma_multiply(0.75));
}

fn chrome_icon_button(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    tooltip: &str,
    active: bool,
    ts: f32,
    theme: &AppTheme,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::splat((32.0 * ts).round()), egui::Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(9);
    let painter = ui.painter();
    if active {
        painter.rect_filled(
            rect,
            radius,
            theme.accent.gamma_multiply(if theme.is_dark_ui { 0.22 } else { 0.14 }),
        );
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, theme.accent.gamma_multiply(0.45)),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        painter.rect_filled(rect, radius, theme.bg_hover);
    }
    let icon_col = if active {
        theme.accent
    } else if hovered {
        theme.fg_primary
    } else {
        theme.fg_muted
    };
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_center_size(rect.center(), Vec2::splat((17.0 * ts).round())),
        icon_col,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn command_bar_button(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    rect: Rect,
    ts: f32,
    theme: &AppTheme,
) -> egui::Response {
    let response = ui.interact(rect, egui::Id::unique("ams_command_bar"), egui::Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(9);
    let painter = ui.painter();
    let fill = if hovered { theme.bg_hover } else { theme.bg_surface };
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(
            1.0,
            if hovered {
                theme.accent.gamma_multiply(0.55)
            } else {
                theme.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    let icon_col = if hovered { theme.fg_primary } else { theme.fg_muted };
    atlas.paint_colored(
        painter,
        PixelIcon::Search,
        Rect::from_min_size(
            Pos2::new(rect.left() + 11.0, rect.center().y - 7.5 * ts),
            Vec2::splat(15.0 * ts),
        ),
        icon_col,
    );
    let key_label = "Ctrl K";
    let key_galley = painter.layout_no_wrap(
        key_label.to_string(),
        FontId::monospace(10.0 * ts),
        Color32::WHITE,
    );
    let key_w = key_galley.size().x + 12.0;
    let key_rect = Rect::from_min_size(
        Pos2::new(rect.right() - 8.0 - key_w, rect.center().y - 9.5 * ts),
        Vec2::new(key_w, 19.0 * ts),
    );
    painter.rect_filled(key_rect, CornerRadius::same(6), theme.bg_rail);
    painter.rect_stroke(
        key_rect,
        CornerRadius::same(6),
        Stroke::new(1.0, theme.border),
        egui::StrokeKind::Inside,
    );
    painter.galley_with_override_text_color(
        Pos2::new(
            (key_rect.center().x - key_galley.size().x * 0.5).round(),
            (key_rect.center().y - key_galley.size().y * 0.5).round(),
        ),
        key_galley,
        theme.fg_muted,
    );
    // The long hint only where it fits whole; a narrow pill says just "Search…".
    let avail_text = (key_rect.left() - 8.0 - (rect.left() + 19.0 + 15.0 * ts)).max(20.0);
    let long = "Search or run a command…";
    let long_w = painter.layout_no_wrap(long.to_string(), FontId::proportional(12.5 * ts), theme.fg_muted).size().x;
    let placeholder = if long_w <= avail_text { long } else { "Search…" };
    let mut job = egui::text::LayoutJob::simple_singleline(
        placeholder.to_string(),
        FontId::proportional(12.5 * ts),
        theme.fg_muted,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(avail_text);
    let galley = painter.layout_job(job);
    painter.galley(
        Pos2::new(
            (rect.left() + 19.0 + 15.0 * ts).round(),
            (rect.center().y - galley.size().y * 0.5).round(),
        ),
        galley,
        theme.fg_muted,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

const TAB_MENU_W: f32 = 212.0;

fn tab_menu_item(
    ui: &mut egui::Ui,
    label: &str,
    shortcut: Option<&str>,
    danger: bool,
    theme: &AppTheme,
) -> bool {
    crate::menu::row(ui, label, crate::menu::Opts { shortcut, danger, ..Default::default() }, theme).clicked()
}

fn tab_menu_divider(ui: &mut egui::Ui, theme: &AppTheme) {
    crate::menu::divider(ui, theme);
}

fn menu_section_label(ui: &mut egui::Ui, text: &str, theme: &AppTheme) {
    crate::menu::section(ui, text, theme);
}

fn menu_item(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    label: &str,
    shortcut: Option<&str>,
    theme: &AppTheme,
) -> bool {
    menu_item_ext(ui, atlas, icon, label, shortcut, false, theme)
}

/// A row of the icon-style menu: the pack's name plus a sample of its own icons, so you can
/// compare the styles without applying them.
fn menu_pack_item(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    pack: IconPack,
    checked: bool,
    theme: &AppTheme,
) -> bool {
    let width = ui.available_width().max(260.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), egui::Sense::click());
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(7), theme.bg_hover);
    }
    painter.text(
        Pos2::new(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        pack.label(),
        FontId::proportional(12.5),
        if checked { theme.accent } else { theme.fg_primary },
    );
    let n = PixelIconAtlas::PREVIEW_ICONS.len() as f32;
    let strip_w = n * 22.0;
    let mut x = rect.right() - 30.0 - strip_w;
    for &icon in &PixelIconAtlas::PREVIEW_ICONS {
        let r = Rect::from_min_size(Pos2::new(x, rect.center().y - 8.0), Vec2::splat(16.0));
        atlas.paint_preview(painter, pack, icon, r);
        x += 22.0;
    }
    if checked {
        painter.text(
            Pos2::new(rect.right() - 10.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            "✓",
            FontId::proportional(12.0),
            theme.accent,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn menu_check_item(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    label: &str,
    checked: bool,
    theme: &AppTheme,
) -> bool {
    menu_item_ext(ui, atlas, icon, label, None, checked, theme)
}

fn menu_item_ext(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    label: &str,
    shortcut: Option<&str>,
    checked: bool,
    theme: &AppTheme,
) -> bool {
    crate::menu::row(
        ui,
        label,
        crate::menu::Opts { shortcut, checked, icon: Some((atlas, icon)), ..Default::default() },
        theme,
    )
    .clicked()
}

fn status_separator(ui: &mut egui::Ui, theme: &AppTheme) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(3.0, 3.0), egui::Sense::hover());
    ui.painter().circle_filled(
        rect.center(),
        1.3,
        theme.fg_muted.gamma_multiply(0.55),
    );
}

#[allow(clippy::too_many_arguments)]
fn status_button(
    ui: &mut egui::Ui,
    _atlas: Option<&PixelIconAtlas>,
    icon: Option<PixelIcon>,
    label: &str,
    leading_dot: Option<Color32>,
    active: bool,
    theme: &AppTheme,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(11.5),
        Color32::WHITE,
    );
    let marker_w = if leading_dot.is_some() {
        7.0
    } else if icon.is_some() {
        14.0
    } else {
        0.0
    };
    let gap = if marker_w > 0.0 && !label.is_empty() { 5.0 } else { 0.0 };
    let width = 9.0 + marker_w + gap + galley.size().x + 9.0;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, 24.0), egui::Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(7);
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, radius, theme.accent.gamma_multiply(0.20));
    } else if hovered {
        painter.rect_filled(rect, radius, theme.bg_hover);
    }
    let start_x = rect.left() + 9.0;
    if let Some(dot_col) = leading_dot {
        let cx = start_x + 3.5;
        let cy = rect.center().y;
        painter.circle_filled(Pos2::new(cx, cy), 4.0, dot_col.gamma_multiply(0.26));
        painter.circle_filled(Pos2::new(cx, cy), 2.2, dot_col);
    } else if let Some(icon) = icon
        && let Some(atlas) = _atlas
    {
        atlas.paint_colored(
            painter,
            icon,
            Rect::from_min_size(
                Pos2::new(start_x, rect.center().y - 6.5),
                Vec2::splat(13.0),
            ),
            if active || hovered {
                theme.fg_primary
            } else {
                theme.fg_muted
            },
        );
    }
    painter.galley_with_override_text_color(
        Pos2::new(
            (start_x + marker_w + gap).round(),
            (rect.center().y - galley.size().y * 0.5).round(),
        ),
        galley,
        if active || hovered {
            theme.fg_primary
        } else {
            theme.fg_muted
        },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn appearance_theme_item(
    ui: &mut egui::Ui,
    th: ThemeName,
    selected: bool,
    current_theme: &AppTheme,
) -> bool {
    let width = ui.available_width().max(196.0);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, 30.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, CornerRadius::same(7), current_theme.bg_hover);
    }
    let preview = AppTheme::from_name(th);
    let swatch_cols = [
        preview.bg_rail,
        preview.bg_surface,
        preview.accent,
        preview.term_fg,
    ];
    let mut sx = rect.left() + 9.0;
    for col in swatch_cols {
        let sr = Rect::from_center_size(
            Pos2::new(sx + 6.0, rect.center().y),
            Vec2::new(11.0, 11.0),
        );
        painter.rect_filled(sr, CornerRadius::same(8), col);
        painter.rect_stroke(
            sr,
            CornerRadius::same(8),
            Stroke::new(1.0, current_theme.border.gamma_multiply(0.9)),
            egui::StrokeKind::Inside,
        );
        sx += 11.0 + 3.0;
    }
    painter.text(
        Pos2::new(rect.left() + 68.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        th.label(),
        FontId::proportional(12.5),
        if selected || hovered {
            current_theme.fg_primary
        } else {
            current_theme.fg_primary.gamma_multiply(0.9)
        },
    );
    if selected {
        painter.text(
            Pos2::new(rect.right() - 10.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            "✓",
            FontId::proportional(12.0),
            current_theme.accent,
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn render_toast_pill(
    ctx: &egui::Context,
    anchor: Pos2,
    msg: &str,
    alpha: f32,
    is_error: bool,
    theme: &AppTheme,
) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("ams_toast_pill"),
    ));
    let font = FontId::proportional(12.0);
    let text_color = with_alpha(theme.fg_primary, alpha);
    let pad_left = 13.0;
    let pad_right = 16.0;
    let pad_y = 9.0;
    let icon_w = 18.0;
    let icon_gap = 9.0;
    let max_text_w = (anchor.x - 28.0 - pad_left - icon_w - icon_gap - pad_right).max(140.0);
    let galley = painter.layout(msg.to_owned(), font, text_color, max_text_w);
    let text_size = galley.size();
    let w = (pad_left + icon_w + icon_gap + text_size.x + pad_right)
        .min(max_text_w + pad_left + icon_w + icon_gap + pad_right);
    let h = (text_size.y + pad_y * 2.0).max(36.0).max(icon_w + pad_y * 2.0);
    let pill_rect = Rect::from_min_max(Pos2::new(anchor.x - w, anchor.y - h), anchor);

    painter.rect_filled(
        pill_rect.translate(Vec2::new(0.0, 6.0)),
        CornerRadius::same(13),
        with_alpha(Color32::BLACK, 0.30 * alpha),
    );
    painter.rect_filled(
        pill_rect,
        CornerRadius::same(13),
        with_alpha(theme.bg_surface, alpha),
    );
    painter.rect_stroke(
        pill_rect,
        CornerRadius::same(13),
        Stroke::new(1.0, with_alpha(theme.border, alpha)),
        egui::StrokeKind::Inside,
    );
    let icon_center = Pos2::new(pill_rect.left() + pad_left + icon_w * 0.5, pill_rect.center().y);
    let mark = if is_error { theme.status_err } else { theme.accent };
    painter.circle_filled(icon_center, icon_w * 0.5, with_alpha(mark, 0.22 * alpha));
    let mark_stroke = Stroke::new(1.8, with_alpha(mark, alpha));
    if is_error {
        painter.line_segment(
            [
                Pos2::new(icon_center.x, icon_center.y - 4.2),
                Pos2::new(icon_center.x, icon_center.y + 0.8),
            ],
            mark_stroke,
        );
        painter.circle_filled(
            Pos2::new(icon_center.x, icon_center.y + 3.7),
            1.1,
            with_alpha(mark, alpha),
        );
    } else {
        painter.line_segment(
            [
                Pos2::new(icon_center.x - 4.0, icon_center.y + 0.2),
                Pos2::new(icon_center.x - 1.2, icon_center.y + 3.0),
            ],
            mark_stroke,
        );
        painter.line_segment(
            [
                Pos2::new(icon_center.x - 1.2, icon_center.y + 3.0),
                Pos2::new(icon_center.x + 4.4, icon_center.y - 3.0),
            ],
            mark_stroke,
        );
    }
    let text_pos = Pos2::new(
        (pill_rect.left() + pad_left + icon_w + icon_gap).round(),
        (pill_rect.center().y - text_size.y * 0.5).round(),
    );
    painter.galley(text_pos, galley, text_color);
}

/// Windows includes localized prose before the Winsock code. Keep it out of the UI.
pub(crate) fn friendly_ssh_error(raw: &str, target: &str) -> String {
    let who = if target.is_empty() { "the server" } else { target };
    let low = raw.to_ascii_lowercase();
    if low.contains("no key_path was provided") {
        format!("Sign-in to {who} failed: no private key file selected.")
    } else if low.contains("attempted: none.") || low.contains("attempted: no authentication methods") || low.contains("no password was provided") {
        "No credentials. Edit the session to add a password or key.".into()
    } else if low.contains("authentication failed") {
        if low.contains("password and keyboard-interactive authentication were rejected") {
            format!("{who} rejected password authentication.")
        } else if low.contains("was rejected by the server") && low.contains("key '") {
            format!("{who} rejected the SSH key.")
        } else if low.contains("failed to load ssh private key") || low.contains("could not be loaded (encrypted or invalid)") {
            "Can't read the private key. Check the path and passphrase.".into()
        } else {
            format!("Sign-in to {who} failed. Check your credentials.")
        }
    } else if low.contains("host key") || low.contains("server key mismatch") {
        "Host key not verified. Check the server fingerprint.".into()
    } else if low.contains("os error 10060") || low.contains("timed out") || low.contains("timeout") {
        format!("Connection to {who} timed out.")
    } else if low.contains("os error 10061") || low.contains("refused") {
        format!("{who} refused the connection.")
    } else if low.contains("os error 10051") || low.contains("os error 10065") || low.contains("unreachable") {
        format!("Can't reach {who}. Check your network or VPN.")
    } else if low.contains("os error 10053") || low.contains("os error 10054") || low.contains("connection reset")
        || low.contains("connection aborted") || low.contains("broken pipe") || low.contains("connection lost") {
        format!("{who} closed the connection.")
    } else if low.contains("os error 11001") || low.contains("failed to lookup") || low.contains("no such host") || low.contains("dns") {
        "Host not found. Check the address.".into()
    } else if let Some(code) = os_error_code(&low) {
        format!("Can't connect to {who} (Windows error {code}).")
    } else if low.contains("proxyjump") || low.contains("jump host") {
        format!("Check the jump host settings: {}", ssh_error_detail(raw, target))
    } else {
        format!("Can't connect to {who}: {}", ssh_error_detail(raw, target))
    }
}

/// The code of a Winsock error; the localized text before it stays out of the UI.
fn os_error_code(low: &str) -> Option<u32> {
    let rest = &low[low.rfind("os error ")? + "os error ".len()..];
    let digits = rest.find(|c: char| !c.is_ascii_digit()).map_or(rest, |end| &rest[..end]);
    digits.parse().ok()
}

/// The library's own reason, without the "Failed to connect to … user@host:port:" prefix.
fn ssh_error_detail(raw: &str, target: &str) -> String {
    let line = raw.lines().next().unwrap_or(raw).trim();
    let line = match (!target.is_empty()).then(|| line.rfind(target)).flatten() {
        Some(i) => line[i + target.len()..].trim_start_matches([':', '.', ' ']),
        None => line,
    };
    let mut detail: String = line.chars().take(160).collect();
    if detail.chars().count() < line.chars().count() {
        detail.push('…');
    }
    if detail.is_empty() { "unknown error".into() } else { detail }
}

pub(crate) fn resolve_remote_cwd(raw_cwd: &str, home_dir: Option<&str>) -> Option<String> {
    let c = raw_cwd.trim();
    if c.is_empty() {
        return None;
    }
    if c == "~" {
        return home_dir.map(normalize_abs_posix);
    }
    if let Some(rest) = c.strip_prefix("~/") {
        let home = home_dir.map(normalize_abs_posix)?;
        let sub = rest.trim_end_matches('/');
        return Some(if sub.is_empty() {
            home
        } else if home == "/" {
            format!("/{sub}")
        } else {
            format!("{home}/{sub}")
        });
    }
    if c.starts_with('/') {
        return Some(normalize_abs_posix(c));
    }
    // A Windows prompt (local shells, or OpenSSH for Windows): `C:\Users\me` is `/C:/Users/me`.
    let b = c.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || matches!(b[2], b'\\' | b'/')) {
        let drive = (b[0] as char).to_ascii_uppercase();
        return Some(normalize_abs_posix(&format!("/{drive}{}", c[1..].replace('\\', "/"))));
    }
    None
}

fn normalize_abs_posix(path: &str) -> String {
    let mut out = path.trim().to_string();
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

fn decode_image_rgba(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("Invalid image: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Ok((rgba.into_raw(), w, h))
}

const TELEMETRY_CMD: &str = "awk 'NR==1{print \"L\",$1}' /proc/loadavg 2>/dev/null; awk '/^(MemTotal|MemAvailable|MemFree):/{print $1,$2}' /proc/meminfo 2>/dev/null; awk '{print \"U\",$1}' /proc/uptime 2>/dev/null; df -P / 2>/dev/null | awk 'NR==2{print \"D\",$5}'";

fn parse_telemetry(out: &str) -> Option<ServerTelemetry> {
    let mut load_1m: Option<f32> = None;
    let mut mem_total_kb: Option<u64> = None;
    let mut mem_avail_kb: Option<u64> = None;
    let mut mem_free_kb: Option<u64> = None;
    let mut uptime_secs: u64 = 0;
    let mut disk_pct: u8 = 0;

    for raw in out.lines() {
        let line = raw.trim();
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else { continue };
        let Some(val) = parts.next() else { continue };
        match tag {
            "L" => {
                if let Ok(v) = val.parse::<f32>() {
                    load_1m = Some(v);
                }
            }
            "MemTotal:" => mem_total_kb = val.parse::<u64>().ok(),
            "MemAvailable:" => mem_avail_kb = val.parse::<u64>().ok(),
            "MemFree:" => mem_free_kb = val.parse::<u64>().ok(),
            "U" => {
                if let Ok(v) = val.parse::<f64>() {
                    uptime_secs = v.max(0.0).floor() as u64;
                }
            }
            "D" => {
                if let Ok(v) = val.trim_end_matches('%').parse::<u8>() {
                    disk_pct = v.min(100);
                }
            }
            _ => {}
        }
    }

    let load = load_1m?;
    let total_kb = mem_total_kb?;
    if total_kb == 0 {
        return None;
    }
    let avail_kb = mem_avail_kb.or(mem_free_kb).unwrap_or(total_kb).min(total_kb);
    let used_kb = total_kb.saturating_sub(avail_kb);
    let mem_pct = ((used_kb * 100) / total_kb).min(100) as u8;
    Some(ServerTelemetry {
        load_1m: load,
        mem_pct,
        mem_used_mb: used_kb / 1024,
        mem_total_mb: total_kb / 1024,
        disk_pct,
        uptime_secs,
        updated: Instant::now(),
    })
}

fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m")
    } else {
        format!("{secs}s")
    }
}

fn format_eta(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

/// The saved form of a panel that can be hidden; terminals are saved by their pane.
fn saved_tile_of(kind: TileKind) -> Option<ams_core::SavedTile> {
    use ams_core::SavedTile;
    Some(match kind {
        TileKind::Sessions => SavedTile::Sessions,
        TileKind::Files => SavedTile::Files,
        TileKind::Editor => SavedTile::Editor,
        TileKind::EditorSide => SavedTile::EditorSide,
        TileKind::Terminal(_) => return None,
    })
}

fn tile_kind_of(tile: &ams_core::SavedTile) -> Option<TileKind> {
    use ams_core::SavedTile;
    Some(match tile {
        SavedTile::Sessions => TileKind::Sessions,
        SavedTile::Files => TileKind::Files,
        SavedTile::Editor => TileKind::Editor,
        SavedTile::EditorSide => TileKind::EditorSide,
        SavedTile::Pane { .. } | SavedTile::Split { .. } => return None,
    })
}

/// A Files path as typed into a terminal: Windows shells get `C:\…`, quoted their way.
fn terminal_path_arg(path: &str, shell: &ShellType) -> String {
    let b = path.as_bytes();
    let drive = b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' && (b.len() == 3 || b[3] == b'/');
    let windows = || {
        let p = path[1..].replace('/', "\\");
        if p.len() == 2 { format!("{p}\\") } else { p }
    };
    match shell {
        ShellType::PowerShell | ShellType::Pwsh if drive => format!("'{}'", windows().replace('\'', "''")),
        // `"D:\"` would end in an escaped quote for most programs; a bare drive needs none.
        ShellType::Cmd if drive && b.len() == 3 => windows(),
        ShellType::Cmd if drive => format!("\"{}\"", windows()),
        ShellType::Bash if drive => shell_quote(&path[1..]),
        _ => shell_quote(path),
    }
}

/// What to type into a terminal to go to Files path `path`. cmd needs `/d` to change drive;
/// the leading space keeps it out of bash's history.
fn terminal_cd_line(path: &str, shell: &ShellType) -> String {
    let arg = terminal_path_arg(path, shell);
    match shell {
        ShellType::Cmd => format!("cd /d {arg}\r"),
        _ => format!(" cd {arg}\r"),
    }
}

/// Where a restored local terminal starts, from the folder it last reported: a Windows folder
/// for Windows shells (`C:\src`, also Git Bash's `/c/src`), a Linux path for WSL. `None` for
/// the home folder or a path that can't be told.
fn local_restore_cwd(shell: &ShellType, raw: &str, home: Option<&str>) -> Option<String> {
    let raw = raw.trim();
    let b = raw.as_bytes();
    let path = match shell {
        ShellType::Wsl(_) => return (raw.starts_with('/') || raw.starts_with("~/")).then(|| raw.to_string()),
        ShellType::PosixSsh => return None,
        _ if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' => raw.to_string(),
        _ if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' => raw[1..].to_string(),
        _ if b.len() >= 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && (b.len() == 2 || b[2] == b'/') => {
            format!("{}:{}", raw[1..2].to_ascii_uppercase(), &raw[2..])
        }
        _ => match (raw.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) if !rest.is_empty() => format!("{home}/{rest}"),
            _ => return None,
        },
    };
    let mut p = path.replace('/', "\\");
    if p.len() == 2 {
        p.push('\\');
    }
    Some(p)
}

/// What to type into a restored SSH terminal to get back to `cwd`: `None` for the home folder
/// or a path that isn't POSIX. The leading space keeps it out of the shell history.
fn ssh_cd_line(cwd: &str) -> Option<String> {
    let cwd = cwd.trim();
    let target = match cwd.strip_prefix("~/") {
        Some("") => return None,
        Some(rest) => format!("~/{}", shell_quote(rest)),
        None if cwd.starts_with('/') => shell_quote(cwd),
        None => return None,
    };
    Some(format!(" cd {target}\r"))
}

/// A Windows terminal's Files path (`/C:/src/a.rs`) as a Windows path.
fn windows_local_path(path: &str) -> Option<String> {
    let b = path.as_bytes();
    (b.len() > 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' && b[3] == b'/')
        .then(|| path[1..].replace('/', "\\"))
}

fn shell_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn build_remote_search_cmd(dir: &str, query: &str, mode: RemoteSearchMode) -> String {
    let base = if dir.trim().is_empty() { "." } else { dir.trim() };
    let q_dir = shell_quote(base);
    match mode {
        RemoteSearchMode::Content => {
            let q_pat = shell_quote(query);
            format!(
                "find {q_dir} \\( -name .git -o -name node_modules \\) -prune -o -type f -size -2M -exec grep -nIF -e {q_pat} /dev/null {{}} + 2>/dev/null | head -n 100"
            )
        }
        RemoteSearchMode::Files => {
            let q_glob = shell_quote(&format!("*{query}*"));
            format!(
                "find {q_dir} \\( -name .git -o -name node_modules \\) -prune -o -iname {q_glob} -print 2>/dev/null | head -n 100"
            )
        }
    }
}

fn make_rel_path(path: &str, base_dir: &str) -> String {
    let base = base_dir.trim_end_matches(['/', '\\']);
    if base.is_empty() || base == "/" {
        return path.trim_start_matches(['/', '\\']).to_string();
    }
    if let Some(rest) = path.strip_prefix(base) {
        let trimmed = rest.trim_start_matches(['/', '\\']);
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    path.to_string()
}

fn parse_remote_search_output(
    out: &str,
    base_dir: &str,
    mode: RemoteSearchMode,
) -> Vec<RemoteSearchHit> {
    let mut hits = Vec::new();
    for raw in out.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        match mode {
            RemoteSearchMode::Files => {
                hits.push(RemoteSearchHit {
                    rel_path: make_rel_path(line, base_dir),
                    path: line.to_string(),
                    line: None,
                    preview: String::new(),
                });
            }
            RemoteSearchMode::Content => {
                let bytes = line.as_bytes();
                let scan_from = if bytes.len() >= 2
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                {
                    2
                } else {
                    0
                };
                let mut pos = scan_from;
                let mut parsed: Option<(String, usize, String)> = None;
                while let Some(rel_c1) = line[pos..].find(':') {
                    let c1 = pos + rel_c1;
                    let after_c1 = c1 + 1;
                    if let Some(rel_c2) = line[after_c1..].find(':') {
                        let c2 = after_c1 + rel_c2;
                        if let Ok(ln) = line[after_c1..c2].parse::<usize>()
                            && ln > 0
                        {
                            let path = line[..c1].to_string();
                            let preview: String = line[c2 + 1..].trim_start().chars().take(180).collect();
                            parsed = Some((path, ln, preview));
                            break;
                        }
                    }
                    pos = after_c1;
                }
                if let Some((path, ln, preview)) = parsed {
                    hits.push(RemoteSearchHit {
                        rel_path: make_rel_path(&path, base_dir),
                        path,
                        line: Some(ln),
                        preview,
                    });
                }
            }
        }
        if hits.len() >= 100 {
            break;
        }
    }
    hits
}

fn dock_mode_label(mode: ams_core::DockMode) -> &'static str {
    match mode {
        ams_core::DockMode::Floating => "Floating",
        ams_core::DockMode::Top => "Tab bar",
        ams_core::DockMode::Rail => "Left rail",
        ams_core::DockMode::Hidden => "Hidden",
    }
}



/// Width of the invisible resize border around the frameless window, in points.
/// Keeps the window inside the GPU's largest surface (8192 px a side). Without a cap, a resize
/// or restore that reports a bogus size (seen as 32728 px tall after restoring a frameless
/// window that was moved while minimized) makes wgpu reject the surface and abort the app.
fn cap_window_size(ctx: &egui::Context) {
    const MAX_SURFACE_PX: f32 = 8192.0;
    let ppp = ctx.pixels_per_point();
    let id = egui::Id::unique("ams_window_size_cap_ppp");
    if ctx.data(|d| d.get_temp::<f32>(id)) != Some(ppp) {
        ctx.data_mut(|d| d.insert_temp(id, ppp));
        let side = (MAX_SURFACE_PX / ppp).floor();
        ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(side, side)));
    }
}

const RESIZE_BORDER: f32 = 5.0;

/// Gives the frameless window its resize borders: shows the matching cursor near an edge or
/// corner and hands the drag to the OS. Does nothing while maximized or fullscreen.
fn handle_window_resize_edges(ctx: &egui::Context) {
    use egui::{CursorIcon, ResizeDirection as D};
    let (maximized, fullscreen) =
        ctx.input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
    if maximized || fullscreen {
        return;
    }
    let screen = ctx.content_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let b = RESIZE_BORDER;
    let (l, r) = (pos.x - screen.left() < b, screen.right() - pos.x < b);
    let (t, btm) = (pos.y - screen.top() < b, screen.bottom() - pos.y < b);
    let dir = match (l, r, t, btm) {
        (true, _, true, _) => D::NorthWest,
        (_, true, true, _) => D::NorthEast,
        (true, _, _, true) => D::SouthWest,
        (_, true, _, true) => D::SouthEast,
        (true, _, _, _) => D::West,
        (_, true, _, _) => D::East,
        (_, _, true, _) => D::North,
        (_, _, _, true) => D::South,
        _ => return,
    };
    let icon = match dir {
        D::NorthWest | D::SouthEast => CursorIcon::ResizeNwSe,
        D::NorthEast | D::SouthWest => CursorIcon::ResizeNeSw,
        D::West | D::East => CursorIcon::ResizeHorizontal,
        D::North | D::South => CursorIcon::ResizeVertical,
    };
    ctx.set_cursor_icon(icon);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
    }
}

/// A saved bar size, kept to what still fits.
fn bar_scale(saved: f32) -> f32 {
    if saved.is_finite() { saved.clamp(0.8, 1.6) } else { 1.0 }
}

/// Height of the tab strip; with the dock in it, enough for its buttons too.
fn top_bar_height(settings: &ams_core::AppSettings) -> f32 {
    let base = if settings.dock_mode == ams_core::DockMode::Floating { 46.0 } else { 36.0 };
    let h = base * bar_scale(settings.top_bar_scale);
    let dock = if settings.dock_mode == ams_core::DockMode::Top { 26.0 * bar_scale(settings.dock_scale) + 10.0 } else { 0.0 };
    h.max(dock).round()
}

/// The title bar's job over something that covers the whole window: drag to move it, double
/// click to maximize, and the window's buttons. `button` is the size of one of them.
pub(crate) fn overlay_title_bar(ui: &mut egui::Ui, theme: &AppTheme, button: Vec2) {
    let screen = ui.ctx().content_rect();
    let bar = Rect::from_min_size(screen.min, Vec2::new(screen.width(), button.y));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
    ui.set_clip_rect(bar);
    title_bar_drag(&ui, "ams_overlay_caption");
    window_controls(&mut ui, theme, bar.right() - button.x * 3.0, button.x, "overlay");
}

/// Moves the window from the empty parts of the title bar, and maximizes it on a double click.
fn title_bar_drag(ui: &egui::Ui, id: &str) {
    let caption = ui.interact(ui.clip_rect(), egui::Id::unique(id), egui::Sense::click_and_drag());
    if caption.double_clicked() {
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    } else if caption.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

/// Minimize / maximize-restore / close buttons drawn into the top ribbon, which doubles as
/// the window's title bar. `left` is where the first button starts; each is `w` wide and
/// spans the ribbon's full height.
fn window_controls(ui: &mut egui::Ui, theme: &AppTheme, left: f32, w: f32, salt: &str) {
    let ctx = ui.ctx().clone();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let clip = ui.clip_rect();
    let (top, bottom) = (clip.top(), clip.bottom());
    let painter = ui.ctx().layer_painter(ui.layer_id());
    let glyph = Stroke::new(1.0, theme.fg_primary);
    for (i, kind) in ["min", "max", "close"].into_iter().enumerate() {
        let rect = Rect::from_min_max(
            Pos2::new(left + i as f32 * w, top),
            Pos2::new(left + (i + 1) as f32 * w, bottom),
        );
        let resp = ui.interact(rect, egui::Id::unique(("ams_window_ctl", salt, kind)), egui::Sense::click());
        let hovered = resp.hovered();
        if hovered {
            let fill = if kind == "close" {
                Color32::from_rgb(0xC4, 0x2B, 0x1C)
            } else {
                with_alpha(theme.fg_primary, 0.09)
            };
            painter.rect_filled(rect, CornerRadius::ZERO, fill);
        }
        let stroke = if hovered && kind == "close" { Stroke::new(1.0, Color32::WHITE) } else { glyph };
        let c = rect.center();
        let h = (5.0 * w / 46.0).round();
        match kind {
            "min" => {
                painter.line_segment([Pos2::new(c.x - h, c.y), Pos2::new(c.x + h, c.y)], stroke);
            }
            "max" if maximized => {
                let back = Rect::from_min_max(Pos2::new(c.x - h + 2.0, c.y - h), Pos2::new(c.x + h, c.y + h - 2.0));
                let front = Rect::from_min_max(Pos2::new(c.x - h, c.y - h + 2.0), Pos2::new(c.x + h - 2.0, c.y + h));
                painter.line_segment([back.left_top(), back.right_top()], stroke);
                painter.line_segment([back.right_top(), back.right_bottom()], stroke);
                painter.rect_filled(front, CornerRadius::same(1), theme.bg_ribbon);
                painter.rect_stroke(front, CornerRadius::same(1), stroke, egui::StrokeKind::Middle);
            }
            "max" => {
                let sq = Rect::from_center_size(c, Vec2::splat(h * 2.0));
                painter.rect_stroke(sq, CornerRadius::same(1), stroke, egui::StrokeKind::Middle);
            }
            _ => {
                painter.line_segment([Pos2::new(c.x - h, c.y - h), Pos2::new(c.x + h, c.y + h)], stroke);
                painter.line_segment([Pos2::new(c.x - h, c.y + h), Pos2::new(c.x + h, c.y - h)], stroke);
            }
        }
        if resp.clicked() {
            match kind {
                "min" => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                "max" => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized)),
                _ => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
        resp.on_hover_text(match kind {
            "min" => "Minimize",
            "max" if maximized => "Restore",
            "max" => "Maximize",
            _ => "Close",
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RemoteSearchMode, build_remote_search_cmd, format_eta, format_uptime, friendly_ssh_error,
        parse_remote_search_output, parse_telemetry, resolve_remote_cwd, shell_quote, terminal_cd_line, terminal_path_arg, ShellType,
    };

    #[test]
    fn localized_ssh_errors_never_leak_windows_text_into_the_card() {
        let target = "alice@example.org:22";
        let raw = "Failed to connect to SSH server alice@example.org:22: Se produjo un error durante el intento de conexión (os error 10060)";
        assert_eq!(friendly_ssh_error(raw, target), "Connection to alice@example.org:22 timed out.");
        for (code, reason) in [(10061, "refused"), (10065, "Can't reach"), (11001, "Host not found"), (99999, "Windows error 99999")] {
            let message = friendly_ssh_error(&format!("Error desconocido (os error {code})"), target);
            assert!(message.contains(reason) && !message.contains("desconocido") && message.len() < 80, "{message}");
        }
    }

    #[test]
    fn dropped_handshake_gets_a_plain_explanation() {
        let raw = "Failed to connect to SSH server dev@10.0.0.5:22: Se ha anulado una conexión (os error 10053)";
        let m = friendly_ssh_error(raw, "dev@10.0.0.5");
        assert!(m.contains("closed the connection"), "{m}");
    }

    #[test]
    fn huge_files_open_as_a_line_aligned_tail() {
        let dir = std::env::temp_dir().join(format!("ams-tail-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.log");
        let line = "0123456789 some log line that is not very short at all\n";
        let text = line.repeat(120_000); // ~6.6 MB, over the edit limit
        std::fs::write(&big, &text).unwrap();
        let small = dir.join("small.log");
        std::fs::write(&small, "a\nb\n").unwrap();

        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let big_f = rt
            .block_on(super::fetch_for_editor(None, big.to_str().unwrap(), None, None, None))
            .unwrap();
        assert_eq!(big_f.tail_of, Some(text.len() as u64));
        assert!(big_f.bytes.len() <= super::WINDOW_BYTES);
        assert!(big_f.bytes.starts_with(b"0123456789"), "must start on a whole line");
        assert!(big_f.bytes.ends_with(b"\n"));

        let small_f = rt
            .block_on(super::fetch_for_editor(None, small.to_str().unwrap(), None, None, None))
            .unwrap();
        // Any part of the file can be reached, one whole-line window at a time.
        let first = rt
            .block_on(super::fetch_for_editor(None, big.to_str().unwrap(), None, None, Some(0)))
            .unwrap();
        assert_eq!(first.win_start, 0);
        assert!(first.bytes.starts_with(b"0123456789") && first.bytes.ends_with(b"\n"));
        let mid = rt
            .block_on(super::fetch_for_editor(None, big.to_str().unwrap(), None, None, Some(3_000_001)))
            .unwrap();
        assert!(mid.win_start >= 3_000_001 && mid.win_start < 3_000_001 + line.len() as u64);
        assert_eq!(mid.win_start % line.len() as u64, 0, "must begin on a line boundary");
        assert!(mid.bytes.starts_with(b"0123456789") && mid.bytes.ends_with(b"\n"));

        // Walking window by window covers the whole file with no gaps or overlaps.
        let mut got = Vec::new();
        let mut at = 0u64;
        loop {
            let w = rt
                .block_on(super::fetch_for_editor(None, big.to_str().unwrap(), None, None, Some(at)))
                .unwrap();
            // Only the final window may start earlier (it is pulled back to fit the file).
            assert!(w.win_start <= at && (w.win_start == at || w.win_start + w.bytes.len() as u64 >= text.len() as u64));
            got.extend_from_slice(&w.bytes[(at - w.win_start) as usize..]);
            at = w.win_start + w.bytes.len() as u64;
            if at >= text.len() as u64 {
                break;
            }
        }
        assert_eq!(got, text.as_bytes());

        // Editing a window rewrites just that slice of the file.
        let w = rt
            .block_on(super::fetch_for_editor(None, big.to_str().unwrap(), None, None, Some(1_000_000)))
            .unwrap();
        let mut edited = String::from_utf8(w.bytes.clone()).unwrap();
        edited.insert_str(0, "INSERTED LINE\n");
        let total = rt
            .block_on(super::splice_local(big.to_str().unwrap(), w.win_start, w.bytes.len() as u64, edited.as_bytes()))
            .unwrap();
        let mut want = text.clone().into_bytes();
        want.splice(w.win_start as usize..w.win_start as usize + w.bytes.len(), edited.bytes());
        assert_eq!(total, want.len() as u64);
        assert_eq!(std::fs::read(&big).unwrap(), want);
        assert_eq!(small_f.tail_of, None);
        assert_eq!(small_f.bytes, b"a\nb\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Renders an island-shaped panel headlessly with the pointer parked at `pos` and reports
    /// whether the grab cursor (the "you can drag this" signal) is showing.
    fn grab_cursor_at(pos: egui::Pos2) -> bool {
        use super::{AppTheme, Rect, Vec2, island_frame, island_grab};
        use egui::Pos2;
        let ctx = egui::Context::default();
        let theme = AppTheme::from_name(ams_core::ThemeName::default());
        let outer = Rect::from_min_size(Pos2::new(400.0, 50.0), Vec2::new(360.0, 900.0));
        let mut grabbed = false;
        for frame in 0..3 {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 1000.0))),
                time: Some(frame as f64 * 0.016),
                ..Default::default()
            };
            input.events.push(egui::Event::PointerMoved(pos));
            let mut out = ctx.run_ui(input, |ui| {
                ui.scope_builder(egui::UiBuilder::new().max_rect(outer), |ui| {
                    island_frame(&theme).show(ui, |ui| {
                        ui.set_width(outer.width() - 26.0);
                        ui.set_height(outer.height() - 26.0);
                        island_grab(ui, outer, "ams_test_grab", &theme);
                        // Same shape as the Files island: title row, spacing, then a path bar
                        // and list rows that are painted, not interactive.
                        ui.label("Files");
                        ui.label("Remote SFTP browser");
                        ui.add_space(10.0);
                        for _ in 0..30 {
                            ui.label("a row of the file list");
                        }
                    });
                });
            });
            out.textures_delta.clear();
            grabbed = out.platform_output.cursor_icon == egui::CursorIcon::Grab;
        }
        grabbed
    }

    #[test]
    fn only_the_island_title_row_is_a_drag_handle() {
        use egui::Pos2;
        // Island content starts ~13 px in (margin + stroke).
        let x = 500.0;
        assert!(grab_cursor_at(Pos2::new(x, 56.0)), "the top strip must be a handle");
        assert!(grab_cursor_at(Pos2::new(x, 50.0 + 13.0 + 10.0)), "the title row must be a handle");
        // The top-right collapse/close button area must never be a drag handle.
        assert!(!grab_cursor_at(Pos2::new(730.0, 50.0 + 13.0 + 10.0)), "top-right button must not be a drag handle");
        assert!(!grab_cursor_at(Pos2::new(730.0, 56.0)), "top-right strip above button must not be a drag handle");
        // The path bar, filter box and file list sit below: hovering there must not look draggable.
        for dy in [58.0, 70.0, 90.0, 120.0, 200.0, 400.0, 700.0] {
            assert!(!grab_cursor_at(Pos2::new(x, 50.0 + dy)), "grab cursor leaked {dy}px down the island");
        }
    }

    #[test]
    fn unrecognized_ssh_errors_keep_the_reason_instead_of_blaming_host_and_port() {
        let target = "alice@example.org:22";
        for (raw, reason) in [
            ("Failed to connect to SSH server alice@example.org:22: No common key exchange algorithm", "No common key exchange algorithm"),
            ("SSH PTY request failed: channel closed", "SSH PTY request failed: channel closed"),
            ("Circular SSH ProxyJump reference detected ('a')", "Circular SSH ProxyJump reference"),
        ] {
            let message = friendly_ssh_error(raw, target);
            assert!(message.contains(reason) && !message.contains("host and port"), "{message}");
            assert!(!message.contains("SSH server alice"), "{message}");
        }
        assert!(friendly_ssh_error(&"x".repeat(500), target).chars().count() < 220);
    }

    #[test]
    fn ssh_sign_in_error_distinguishes_missing_credentials_from_rejection() {
        let missing = friendly_ssh_error("SSH authentication failed for a@b:22. Attempted: none. Details: no default SSH keys were found", "a@b");
        assert!(missing.contains("No credentials") && missing.contains("Edit the session"));
        let rejected = friendly_ssh_error("SSH authentication failed for a@b:22. Attempted: password, keyboard-interactive, none. Details: password and keyboard-interactive authentication were rejected", "a@b");
        assert!(rejected.contains("rejected password"));
    }

    #[test]
    fn ssh_errors_become_short_actionable_messages() {
        let raw = "SSH authentication failed for root@h:22. Attempted: default key 'k', none. Details: key-file authentication was selected but no key_path was provided; default key 'k' was rejected by the server.";
        let m = friendly_ssh_error(raw, "root@h");
        assert!(m.contains("no private key file"), "{m}");
        let m = friendly_ssh_error("SSH authentication failed for a@b:22. Attempted: password.", "a@b");
        assert!(m.starts_with("Sign-in to a@b failed"), "{m}");
        let m = friendly_ssh_error("Connection refused (os error 10061)", "a@b");
        assert!(m.contains("refused"), "{m}");
        assert!(m.len() < 140);
    }

    #[test]
    fn resolves_remote_tilde_and_absolute_paths() {
        assert_eq!(resolve_remote_cwd("~", None), None);
        assert_eq!(resolve_remote_cwd("~/backups", None), None);
        assert_eq!(
            resolve_remote_cwd("~", Some("/home/dev/")),
            Some("/home/dev".to_string())
        );
        assert_eq!(
            resolve_remote_cwd("~/backups/", Some("/home/dev")),
            Some("/home/dev/backups".to_string())
        );
        assert_eq!(
            resolve_remote_cwd("~/backups", Some("/")),
            Some("/backups".to_string())
        );
        assert_eq!(
            resolve_remote_cwd("/etc/netplan/", None),
            Some("/etc/netplan".to_string())
        );
        assert_eq!(resolve_remote_cwd("/", None), Some("/".to_string()));
        assert_eq!(resolve_remote_cwd("relative/dir", Some("/home/dev")), None);
        assert_eq!(resolve_remote_cwd(r"c:\Users\me\", None).as_deref(), Some("/C:/Users/me"));
        assert_eq!(resolve_remote_cwd(r"D:\", None).as_deref(), Some("/D:"));
    }

    #[test]
    fn telemetry_parses_linux_metrics_and_rejects_empty() {
        assert!(parse_telemetry("").is_none());
        assert!(parse_telemetry("random non-linux output\n").is_none());

        let sample = "\
L 1.25
MemTotal: 16000000
MemAvailable: 4000000
MemFree: 1000000
U 93780.42
D 62%
";
        let t = parse_telemetry(sample).expect("valid telemetry");
        assert!((t.load_1m - 1.25).abs() < 0.001);
        assert_eq!(t.mem_pct, 75);
        assert_eq!(t.mem_total_mb, 15625);
        assert_eq!(t.mem_used_mb, 11718);
        assert_eq!(t.disk_pct, 62);
        assert_eq!(t.uptime_secs, 93780);
    }

    #[test]
    fn tab_titles_drop_the_working_directory_and_shell_paths() {
        assert_eq!(super::shorten_windows_title("dev@WS-0042: ~", "x"), "dev@WS-0042");
        assert_eq!(super::shorten_windows_title("root@db: /var/log/nginx", "x"), "root@db");
        assert_eq!(super::shorten_windows_title("C:\\Windows\\system32\\cmd.exe", "x"), "Command Prompt");
        assert_eq!(super::shorten_windows_title("MINGW64:/c/Users/me", "x"), "Git Bash");
        assert_eq!(super::shorten_windows_title("", "PowerShell"), "PowerShell");
        assert_eq!(super::shorten_windows_title("vim notes.txt", "x"), "vim notes.txt");
    }

    #[test]
    fn formats_uptime_and_eta() {
        assert_eq!(format_uptime(45), "45s");
        assert_eq!(format_uptime(300), "5m");
        assert_eq!(format_uptime(3 * 3600 + 12 * 60), "3h 12m");
        assert_eq!(format_uptime(2 * 86400 + 4 * 3600), "2d 4h");

        assert_eq!(format_eta(9), "9s");
        assert_eq!(format_eta(125), "2m 05s");
        assert_eq!(format_eta(3661), "1h 01m");
    }

    #[test]
    fn quotes_and_builds_remote_search_commands() {
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        assert_eq!(terminal_path_arg("/C:/My Docs/it's", &ShellType::Pwsh), r"'C:\My Docs\it''s'");
        assert_eq!(terminal_cd_line("/C:/My Docs", &ShellType::Cmd), r#"cd /d "C:\My Docs""#.to_string() + "\r");
        assert_eq!(terminal_cd_line("/C:/src", &ShellType::Pwsh), r" cd 'C:\src'".to_string() + "\r");
        assert_eq!(terminal_cd_line("/var/log", &ShellType::PosixSsh), " cd '/var/log'\r");
        assert_eq!(terminal_path_arg("/D:", &ShellType::Cmd), r"D:\");
        assert_eq!(terminal_path_arg("/D:/a b", &ShellType::Cmd), r#""D:\a b""#);
        assert_eq!(terminal_path_arg("/C:/src", &ShellType::Bash), "'C:/src'");
        assert_eq!(terminal_path_arg("/C:/src", &ShellType::PosixSsh), "'/C:/src'");
        let content_cmd =
            build_remote_search_cmd("/var/log", "it's failing", RemoteSearchMode::Content);
        assert!(content_cmd.contains("grep -nIF -e 'it'\\''s failing'"), "{content_cmd}");
        assert!(content_cmd.contains("'/var/log'"), "{content_cmd}");

        let files_cmd = build_remote_search_cmd("/srv/app", "nginx", RemoteSearchMode::Files);
        assert!(files_cmd.contains("-iname '*nginx*'"), "{files_cmd}");
    }

    #[test]
    fn parses_remote_search_results_for_content_and_files() {
        let content_out = "\
/var/log/app/server.log:42:  ERROR connection reset at 12:34:56
C:\\logs\\win.log:7:warn: retry
Binary file /var/log/bin.dat matches
invalid_line_without_number:abc:def
";
        let hits = parse_remote_search_output(content_out, "/var/log", RemoteSearchMode::Content);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].path, "/var/log/app/server.log");
        assert_eq!(hits[0].rel_path, "app/server.log");
        assert_eq!(hits[0].line, Some(42));
        assert_eq!(hits[0].preview, "ERROR connection reset at 12:34:56");
        assert_eq!(hits[1].path, "C:\\logs\\win.log");
        assert_eq!(hits[1].line, Some(7));
        assert_eq!(hits[1].preview, "warn: retry");

        let files_out = "/srv/app/conf/nginx.conf\nC:\\srv\\app\\site.conf\n";
        let file_hits = parse_remote_search_output(files_out, "/srv/app/", RemoteSearchMode::Files);
        assert_eq!(file_hits.len(), 2);
        assert_eq!(file_hits[0].rel_path, "conf/nginx.conf");
        assert_eq!(file_hits[0].line, None);
        let win_hits = parse_remote_search_output(files_out, "C:\\srv\\", RemoteSearchMode::Files);
        assert_eq!(win_hits[1].rel_path, "app\\site.conf");
    }
}

#[cfg(test)]
mod editor_layout_tests {
    use super::*;

    #[test]
    fn hiding_and_showing_the_editor_keeps_its_layout() {
        let mut tab = TabWorkspace::new(1, 0, None);
        let w = [260.0, 300.0, 400.0];
        tab.sync_panels(false, true, true, 2000.0, &w, 0.5);
        // Second editor stacked under the first, as the user arranged it.
        assert!(tab.tiles.split_tile(&TileKind::Editor, SplitDir::Vertical, TileKind::EditorSide, false, 0.5));
        let before = format!("{:?}", tab.tiles);
        tab.sync_panels(false, true, false, 2000.0, &w, 0.5);
        let _ = tab.tiles.remove_tile(&TileKind::EditorSide);
        assert!(!tab.tiles.contains(&TileKind::Editor));
        tab.sync_panels(false, true, true, 2000.0, &w, 0.5);
        assert_eq!(format!("{:?}", tab.tiles), before);
    }

    #[test]
    fn panels_return_where_the_user_put_them_whatever_was_toggled_meanwhile() {
        let mut tab = TabWorkspace::new(1, 0, None);
        let w = [260.0, 300.0, 400.0];
        tab.sync_panels(true, true, true, 2000.0, &w, 0.5);
        // Files dragged to the left of the terminal, Sessions under the editor.
        let drop = |target, zone| DropTarget::OnTile { target, zone };
        assert!(tab.tiles.move_tile(&TileKind::Files, &drop(TileKind::Terminal(0), crate::tiling::DropZone::Left), 0.3));
        assert!(tab.tiles.move_tile(&TileKind::Sessions, &drop(TileKind::Editor, crate::tiling::DropZone::Bottom), 0.3));
        let before = format!("{:?}", tab.tiles);
        for (sessions, files, editor) in [(true, false, true), (true, false, false), (false, false, false), (false, true, false), (true, true, false), (true, true, true)] {
            tab.sync_panels(sessions, files, editor, 2000.0, &w, 0.5);
        }
        assert_eq!(format!("{:?}", tab.tiles), before);
    }

    #[test]
    fn a_panel_hidden_while_terminals_are_rearranged_follows_its_terminal() {
        let mut tab = TabWorkspace::new(1, 0, None);
        tab.pane_sessions.insert(1, None);
        let leaf = |k| Box::new(TileNode::Leaf(k));
        let under = TileNode::Split { dir: SplitDir::Vertical, ratio: 0.7, first: leaf(TileKind::Terminal(0)), second: leaf(TileKind::Files) };
        tab.tiles = TileNode::Split { dir: SplitDir::Horizontal, ratio: 0.5, first: Box::new(under), second: leaf(TileKind::Terminal(1)) };
        let w = [260.0, 300.0, 400.0];
        tab.sync_panels(false, false, false, 2000.0, &w, 0.5);
        assert!(tab.tiles.swap_tiles(&TileKind::Terminal(0), &TileKind::Terminal(1)));
        tab.sync_panels(false, true, false, 2000.0, &w, 0.5);
        let swapped_under = TileNode::Split { dir: SplitDir::Vertical, ratio: 0.7, first: leaf(TileKind::Terminal(0)), second: leaf(TileKind::Files) };
        let want = TileNode::Split { dir: SplitDir::Horizontal, ratio: 0.5, first: leaf(TileKind::Terminal(1)), second: Box::new(swapped_under) };
        assert_eq!(format!("{:?}", tab.tiles), format!("{want:?}"));
    }

    #[test]
    fn hidden_panels_keep_their_place_through_a_restart() {
        let mut tab = TabWorkspace::new(1, 0, None);
        let w = [260.0, 300.0, 400.0];
        tab.sync_panels(true, true, true, 2000.0, &w, 0.5);
        let drop = |target, zone| DropTarget::OnTile { target, zone };
        assert!(tab.tiles.move_tile(&TileKind::Files, &drop(TileKind::Terminal(0), crate::tiling::DropZone::Bottom), 0.3));
        assert!(tab.tiles.move_tile(&TileKind::Sessions, &drop(TileKind::Editor, crate::tiling::DropZone::Top), 0.3));
        let everything = format!("{:?}", tab.tiles);
        tab.sync_panels(true, false, true, 2000.0, &w, 0.5);
        tab.sync_panels(false, false, false, 2000.0, &w, 0.5);
        let on_screen = format!("{:?}", tab.tiles);

        // What `saved_tab` writes, and what `restore_saved_tab` rebuilds from it.
        let (full, hidden) = tab.full_layout();
        assert_eq!(format!("{full:?}"), everything);
        assert_eq!(hidden, [TileKind::Files, TileKind::Sessions, TileKind::Editor]);
        let mut restored = TabWorkspace::new(2, 0, None);
        restored.tiles = full;
        for kind in hidden {
            restored.hide_tile(kind);
        }
        assert_eq!(format!("{:?}", restored.tiles), on_screen);
        restored.sync_panels(true, true, true, 2000.0, &w, 0.5);
        assert_eq!(format!("{:?}", restored.tiles), everything);
    }

    #[test]
    fn restored_terminals_start_in_the_folder_they_were_in() {
        let home = Some(r"C:\Users\me");
        let ps = ShellType::PowerShell;
        assert_eq!(local_restore_cwd(&ps, r"C:\Users\me\src", home).as_deref(), Some(r"C:\Users\me\src"));
        assert_eq!(local_restore_cwd(&ps, "D:", home).as_deref(), Some(r"D:\"));
        assert_eq!(local_restore_cwd(&ShellType::Bash, "/c/Users/me/src", home).as_deref(), Some(r"C:\Users\me\src"));
        assert_eq!(local_restore_cwd(&ShellType::Bash, "/d", home).as_deref(), Some(r"D:\"));
        assert_eq!(local_restore_cwd(&ShellType::Bash, "~/src", home).as_deref(), Some(r"C:\Users\me\src"));
        assert_eq!(local_restore_cwd(&ShellType::Bash, "/usr/bin", home), None, "Git's own folders have no Windows path here");
        assert_eq!(local_restore_cwd(&ShellType::Cmd, "/C:/src", home).as_deref(), Some(r"C:\src"));
        let wsl = ShellType::Wsl("Ubuntu".into());
        assert_eq!(local_restore_cwd(&wsl, "~/src", home).as_deref(), Some("~/src"));
        assert_eq!(local_restore_cwd(&wsl, "/mnt/c/x", home).as_deref(), Some("/mnt/c/x"));
        assert_eq!(local_restore_cwd(&wsl, "~", home), None, "home is where WSL starts anyway");

        assert_eq!(ssh_cd_line("/var/log").as_deref(), Some(" cd '/var/log'\r"));
        assert_eq!(ssh_cd_line("~/my app").as_deref(), Some(" cd ~/'my app'\r"));
        assert_eq!(ssh_cd_line("~"), None);
        assert_eq!(ssh_cd_line(r"C:\Users"), None);

        assert_eq!(windows_local_path("/C:/src/a.rs").as_deref(), Some(r"C:\src\a.rs"));
        assert_eq!(windows_local_path("/home/me/a.rs"), None);
    }
}
