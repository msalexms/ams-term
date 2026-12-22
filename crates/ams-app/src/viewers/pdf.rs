//! PDF pages drawn with Windows' own PDF engine (`Windows.Data.Pdf`), page by page.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};

use crate::theme::AppTheme;

const PAGE_GAP: f32 = 16.0;
const VIEW_PAD: f32 = 16.0;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 4.0;
const RESIZE_TOLERANCE: f32 = 0.15;
const MAX_CACHED_TEXTURES: usize = 12;
const MIN_RENDER_WIDTH_PX: u32 = 64;
const MAX_RENDER_WIDTH_PX: u32 = 4096;
const ZOOM_STEPS: &[f32] = &[0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0];

static NEXT_VIEW_ID: AtomicU64 = AtomicU64::new(1);

enum WorkerReq {
    /// Ordered list of `(page_index, target_pixel_width)` to render; visible pages come first.
    SetDesired(Vec<(usize, u32)>),
}

enum WorkerMsg {
    Loaded { page_sizes: Vec<Vec2> },
    PageRendered { page: usize, width: u32, image: egui::ColorImage },
    PageError { page: usize, width: u32, error: String },
    Error(String),
}

struct CachedPage {
    tex: egui::TextureHandle,
    width: u32,
    last_used: u64,
}

enum LoadState {
    Loading,
    Ready,
    Failed(String),
}

/// An open PDF: pages render in the background and show as they arrive.
pub struct PdfView {
    id: u64,
    state: LoadState,
    page_sizes: Vec<Vec2>,
    textures: HashMap<usize, CachedPage>,
    failed_pages: HashMap<usize, (u32, String)>,
    req_tx: mpsc::Sender<WorkerReq>,
    msg_rx: mpsc::Receiver<WorkerMsg>,
    last_sent_desired: Vec<(usize, u32)>,
    fit_width: bool,
    zoom: f32,
    current_page: usize,
    frame_tick: u64,
    pending_scroll_ratio: Option<f32>,
    /// How far right the view is, from 0 to 1. Zooming keeps it, and it starts in the middle.
    pan: f32,
    last_pan_room: f32,
}

impl PdfView {
    /// Starts loading `bytes` in the background; `ctx` is repainted as pages arrive.
    pub fn new(bytes: Vec<u8>, ctx: egui::Context) -> Self {
        let (req_tx, msg_rx, _handle) = spawn_worker(bytes, ctx);
        Self {
            id: NEXT_VIEW_ID.fetch_add(1, Ordering::Relaxed),
            state: LoadState::Loading,
            page_sizes: Vec::new(),
            textures: HashMap::new(),
            failed_pages: HashMap::new(),
            req_tx,
            msg_rx,
            last_sent_desired: Vec::new(),
            fit_width: true,
            zoom: 1.0,
            current_page: 0,
            frame_tick: 0,
            pending_scroll_ratio: None,
            pan: 0.5,
            last_pan_room: 0.0,
        }
    }

    /// Draws the pages, scrollable and zoomable, in `ui` (it fills the space it is given).
    pub fn show(&mut self, ui: &mut egui::Ui, theme: &AppTheme) {
        self.frame_tick = self.frame_tick.wrapping_add(1);
        self.drain_messages(ui.ctx());

        let outer = ui.available_rect_before_wrap();
        ui.allocate_rect(outer, Sense::hover());

        let toolbar_h = 34.0;
        let toolbar_rect = Rect::from_min_size(outer.min, Vec2::new(outer.width(), toolbar_h));
        let body_rect = Rect::from_min_max(Pos2::new(outer.min.x, toolbar_rect.max.y), outer.max);

        // Compute fit-width zoom before drawing toolbar so controls show the active percentage.
        let avail_w = body_rect.width().max(64.0);
        if self.fit_width && !self.page_sizes.is_empty() {
            self.zoom = self.fit_zoom(avail_w);
        }

        let prev_zoom = self.zoom;
        let mut zoom_changed = false;
        self.draw_toolbar(ui, toolbar_rect, theme, avail_w, &mut zoom_changed);

        match &self.state {
            LoadState::Loading => {
                ui.painter().text(
                    body_rect.center(),
                    Align2::CENTER_CENTER,
                    "Loading PDF…",
                    FontId::proportional(13.0),
                    theme.fg_muted,
                );
                return;
            }
            LoadState::Failed(err) => {
                let err = err.clone();
                ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect.shrink(24.0)), |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space((body_rect.height() * 0.25).max(12.0));
                        ui.label(RichText::new("Unable to open PDF").size(14.5).strong().color(theme.fg_primary));
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(12.5).color(theme.fg_muted));
                    });
                });
                return;
            }
            LoadState::Ready => {}
        }

        // Ctrl+wheel / pinch zoom while the pointer is over the page viewport.
        if ui.rect_contains_pointer(body_rect) {
            let zoom_delta = ui.ctx().input(|i| i.zoom_delta());
            if (zoom_delta - 1.0).abs() > 1e-4 {
                self.fit_width = false;
                self.zoom = (self.zoom * zoom_delta).clamp(MIN_ZOOM, MAX_ZOOM);
                if (self.zoom - prev_zoom).abs() > 1e-4 {
                    zoom_changed = true;
                }
            }
        }

        let page_count = self.page_sizes.len();
        if page_count == 0 {
            ui.painter().text(
                body_rect.center(),
                Align2::CENTER_CENTER,
                "This PDF has no pages.",
                FontId::proportional(13.0),
                theme.fg_muted,
            );
            return;
        }

        let (layout, content_w, total_h) = self.compute_layout(avail_w);
        let ppp = ui.ctx().pixels_per_point().max(1.0);
        let mut vis_range: Option<(usize, usize)> = None;
        let mut viewport_center_ratio = None;
        let mut new_current = self.current_page.min(page_count - 1);

        let mut scroll = egui::ScrollArea::both()
            .id_salt(("ams_pdf_view", self.id))
            .auto_shrink([false, false]);
        if let Some(ratio) = self.pending_scroll_ratio.take() {
            let target_y = (ratio * total_h - body_rect.height() * 0.5).max(0.0);
            scroll = scroll.vertical_scroll_offset(target_y);
        }
        let pan_room = content_w - avail_w;
        if pan_room <= 0.5 {
            self.pan = 0.5;
        } else if zoom_changed || self.last_pan_room != pan_room {
            scroll = scroll.horizontal_scroll_offset(self.pan * pan_room);
        }
        self.last_pan_room = pan_room;

        ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
            scroll.show_viewport(ui, |ui, viewport| {
                let (content_rect, _) = ui.allocate_exact_size(Vec2::new(content_w, total_h), Sense::hover());
                let origin = content_rect.min;
                let view_top = viewport.top();
                let view_bottom = viewport.bottom();
                let view_mid = viewport.center().y;
                if pan_room > 0.5 {
                    self.pan = (viewport.left() / pan_room).clamp(0.0, 1.0);
                }
                if total_h > 0.0 {
                    viewport_center_ratio = Some((view_mid / total_h).clamp(0.0, 1.0));
                }

                let mut best_dist = f32::INFINITY;
                let painter = ui.painter();

                for (i, &(y_top, size)) in layout.iter().enumerate() {
                    let y_bottom = y_top + size.y;
                    if y_bottom < view_top || y_top > view_bottom {
                        continue;
                    }
                    vis_range = Some(match vis_range {
                        Some((lo, hi)) => (lo.min(i), hi.max(i)),
                        None => (i, i),
                    });

                    let dist = (0.5 * (y_top + y_bottom) - view_mid).abs();
                    if dist < best_dist {
                        best_dist = dist;
                        new_current = i;
                    }

                    let x = origin.x + viewport.left() + page_left(size.x, avail_w, self.pan);
                    let page_rect = Rect::from_min_size(Pos2::new(x, origin.y + y_top), size);
                    let radius = CornerRadius::same(4);

                    if let Some(cached) = self.textures.get_mut(&i) {
                        cached.last_used = self.frame_tick;
                        painter.rect_filled(page_rect, radius, Color32::WHITE);
                        painter.image(
                            cached.tex.id(),
                            page_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        let fill = if theme.is_dark_ui {
                            Color32::from_rgb(0x36, 0x38, 0x3D)
                        } else {
                            Color32::from_rgb(0xE2, 0xE2, 0xE5)
                        };
                        painter.rect_filled(page_rect, radius, fill);
                        let msg = self
                            .failed_pages
                            .get(&i)
                            .map(|(_, e)| e.as_str())
                            .unwrap_or("Loading…");
                        painter.text(
                            page_rect.center(),
                            Align2::CENTER_CENTER,
                            msg,
                            FontId::proportional(12.5),
                            theme.fg_muted,
                        );
                    }
                    painter.rect_stroke(page_rect, radius, Stroke::new(1.0, theme.border), StrokeKind::Outside);
                }
            });
        });

        self.current_page = new_current;
        if zoom_changed {
            self.pending_scroll_ratio = viewport_center_ratio;
        }

        // Queue renders for visible pages first, then one neighbor on each side.
        let (vis_lo, vis_hi) = vis_range.unwrap_or((self.current_page, self.current_page));
        let pre_lo = vis_lo.saturating_sub(1);
        let pre_hi = (vis_hi + 1).min(page_count - 1);

        let mut ordered = Vec::with_capacity(pre_hi - pre_lo + 1);
        for i in vis_lo..=vis_hi {
            ordered.push(i);
        }
        if pre_lo < vis_lo {
            ordered.push(pre_lo);
        }
        if pre_hi > vis_hi {
            ordered.push(pre_hi);
        }

        let mut desired = Vec::new();
        for i in ordered {
            if let Some(entry) = self.textures.get_mut(&i) {
                entry.last_used = self.frame_tick;
            }
            let target_w = target_render_width(self.page_sizes[i], self.zoom, ppp);
            let cached_ok = self.textures.get(&i).is_some_and(|c| !width_needs_render(c.width, target_w));
            let failed_same = self.failed_pages.get(&i).is_some_and(|(w, _)| !width_needs_render(*w, target_w));
            if !cached_ok && !failed_same {
                desired.push((i, target_w));
            }
        }

        if desired != self.last_sent_desired {
            let _ = self.req_tx.send(WorkerReq::SetDesired(desired.clone()));
            self.last_sent_desired = desired;
        }

        self.evict_distant_textures(vis_lo, vis_hi);
    }

    /// Short text for the status bar, such as `Page 3 / 12  ·  125 %` (or `Loading…` / the error).
    pub fn status(&self) -> String {
        match &self.state {
            LoadState::Loading => "Loading…".to_string(),
            LoadState::Failed(err) => err.lines().next().unwrap_or(err).to_string(),
            LoadState::Ready => {
                if self.page_sizes.is_empty() {
                    "0 pages".to_string()
                } else {
                    format!(
                        "Page {} / {}  ·  {} %",
                        self.current_page + 1,
                        self.page_sizes.len(),
                        (self.zoom * 100.0).round() as i32
                    )
                }
            }
        }
    }

    fn drain_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.msg_rx.try_recv() {
            match msg {
                WorkerMsg::Loaded { page_sizes } => {
                    self.page_sizes = page_sizes;
                    self.state = LoadState::Ready;
                    self.current_page = 0;
                    self.last_sent_desired.clear();
                }
                WorkerMsg::PageRendered { page, width, image } => {
                    let tex = ctx.load_texture(
                        format!("ams_pdf_{}_{}", self.id, page),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    self.textures.insert(
                        page,
                        CachedPage {
                            tex,
                            width,
                            last_used: self.frame_tick,
                        },
                    );
                    self.failed_pages.remove(&page);
                    self.last_sent_desired.retain(|(p, _)| *p != page);
                }
                WorkerMsg::PageError { page, width, error } => {
                    self.failed_pages.insert(page, (width, error));
                    self.last_sent_desired.retain(|(p, _)| *p != page);
                }
                WorkerMsg::Error(err) => {
                    self.state = LoadState::Failed(err);
                }
            }
        }
    }

    fn draw_toolbar(&mut self, ui: &mut egui::Ui, rect: Rect, theme: &AppTheme, avail_w: f32, zoom_changed: &mut bool) {
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::ZERO, theme.bg_surface);
        painter.line_segment(
            [Pos2::new(rect.min.x, rect.max.y), Pos2::new(rect.max.x, rect.max.y)],
            Stroke::new(1.0, theme.border),
        );

        let ready = matches!(self.state, LoadState::Ready) && !self.page_sizes.is_empty();
        let inner = rect.shrink2(Vec2::new(10.0, 4.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let page_text = if ready {
                    format!("Page {} / {}", self.current_page + 1, self.page_sizes.len())
                } else {
                    "Page — / —".to_string()
                };
                ui.label(RichText::new(page_text).size(12.0).color(theme.fg_primary));

                ui.add_space(10.0);
                let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 16.0), Sense::hover());
                ui.painter().rect_filled(sep, CornerRadius::ZERO, theme.border);
                ui.add_space(10.0);

                let btn_out = egui::Button::new(RichText::new("−").size(13.0))
                    .min_size(Vec2::new(26.0, 22.0));
                if ui.add_enabled(ready && self.zoom > MIN_ZOOM + 1e-3, btn_out).clicked() {
                    self.fit_width = false;
                    self.zoom = step_zoom_out(self.zoom);
                    *zoom_changed = true;
                }

                ui.allocate_ui_with_layout(
                    Vec2::new(46.0, 22.0),
                    egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                    |ui| {
                        let pct = format!("{} %", (self.zoom * 100.0).round() as i32);
                        ui.label(RichText::new(pct).size(12.0).color(theme.fg_primary));
                    },
                );

                let btn_in = egui::Button::new(RichText::new("+").size(13.0))
                    .min_size(Vec2::new(26.0, 22.0));
                if ui.add_enabled(ready && self.zoom < MAX_ZOOM - 1e-3, btn_in).clicked() {
                    self.fit_width = false;
                    self.zoom = step_zoom_in(self.zoom);
                    *zoom_changed = true;
                }

                ui.add_space(4.0);
                let fit_stroke = if self.fit_width && ready {
                    Stroke::new(1.0, theme.accent)
                } else {
                    Stroke::new(1.0, theme.border)
                };
                let fit_color = if self.fit_width && ready {
                    theme.accent
                } else {
                    theme.fg_primary
                };
                let btn_fit = egui::Button::new(RichText::new("Fit width").size(12.0).color(fit_color))
                    .stroke(fit_stroke)
                    .min_size(Vec2::new(68.0, 22.0));
                if ui.add_enabled(ready, btn_fit).clicked() {
                    self.fit_width = true;
                    let new_zoom = self.fit_zoom(avail_w);
                    if (new_zoom - self.zoom).abs() > 1e-4 {
                        self.zoom = new_zoom;
                        *zoom_changed = true;
                    }
                }
            });
        });
    }

    /// The zoom that fits the usual page: a few wide ones don't make the rest small.
    fn fit_zoom(&self, avail_w: f32) -> f32 {
        let mut widths: Vec<f32> = self.page_sizes.iter().map(|s| s.x).collect();
        widths.sort_by(f32::total_cmp);
        let usual = widths.get(widths.len() / 2).copied().unwrap_or(1.0).max(1.0);
        ((avail_w - VIEW_PAD * 2.0) / usual).clamp(MIN_ZOOM, MAX_ZOOM)
    }

    fn compute_layout(&self, avail_w: f32) -> (Vec<(f32, Vec2)>, f32, f32) {
        let mut layout = Vec::with_capacity(self.page_sizes.len());
        let mut y = VIEW_PAD;
        let mut max_w = 0.0_f32;
        for (i, &sz) in self.page_sizes.iter().enumerate() {
            let scaled = sz * self.zoom;
            let scaled = Vec2::new(scaled.x.max(1.0), scaled.y.max(1.0));
            max_w = max_w.max(scaled.x);
            layout.push((y, scaled));
            y += scaled.y;
            if i + 1 < self.page_sizes.len() {
                y += PAGE_GAP;
            }
        }
        y += VIEW_PAD;
        let content_w = avail_w.max(max_w + VIEW_PAD * 2.0);
        (layout, content_w, y)
    }

    fn evict_distant_textures(&mut self, vis_lo: usize, vis_hi: usize) {
        let limit = MAX_CACHED_TEXTURES.max(vis_hi - vis_lo + 1);
        if self.textures.len() <= limit {
            return;
        }
        let center = (vis_lo + vis_hi) as f32 * 0.5;
        let mut candidates: Vec<(usize, f32, u64)> = self
            .textures
            .iter()
            .filter(|&(&p, _)| p < vis_lo || p > vis_hi)
            .map(|(&p, entry)| (p, (p as f32 - center).abs(), entry.last_used))
            .collect();
        // Evict farthest pages first; break ties by least recently used.
        candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
        let to_drop = self.textures.len() - limit;
        for (page, _, _) in candidates.into_iter().take(to_drop) {
            self.textures.remove(&page);
        }
    }
}

/// Where a page starts, from the left of the view: in the middle when it fits, and moved by
/// `pan` when it doesn't. Pages of different sizes are placed each on its own, so a wide one
/// doesn't push the others aside.
fn page_left(page_w: f32, view_w: f32, pan: f32) -> f32 {
    let over = page_w + VIEW_PAD * 2.0 - view_w;
    if over <= 0.0 { (view_w - page_w) * 0.5 } else { VIEW_PAD - pan * over }
}

fn step_zoom_in(current: f32) -> f32 {
    ZOOM_STEPS.iter().copied().find(|&z| z > current + 0.005).unwrap_or(MAX_ZOOM)
}

fn step_zoom_out(current: f32) -> f32 {
    ZOOM_STEPS.iter().rev().copied().find(|&z| z < current - 0.005).unwrap_or(MIN_ZOOM)
}

fn target_render_width(page_size: Vec2, zoom: f32, pixels_per_point: f32) -> u32 {
    let mut w = (page_size.x * zoom * pixels_per_point).round();
    if page_size.x > 0.0 && page_size.y > 0.0 {
        let aspect = page_size.y / page_size.x;
        let max_w_for_h = MAX_RENDER_WIDTH_PX as f32 / aspect.max(0.01);
        w = w.min(max_w_for_h);
    }
    (w as u32).clamp(MIN_RENDER_WIDTH_PX, MAX_RENDER_WIDTH_PX)
}

fn width_needs_render(have: u32, want: u32) -> bool {
    if have == 0 {
        return true;
    }
    let ratio = want as f32 / have as f32;
    ratio > 1.0 + RESIZE_TOLERANCE || ratio < 1.0 / (1.0 + RESIZE_TOLERANCE)
}

struct RoGuard(bool);

impl Drop for RoGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() };
        }
    }
}

fn spawn_worker(
    bytes: Vec<u8>,
    ctx: egui::Context,
) -> (mpsc::Sender<WorkerReq>, mpsc::Receiver<WorkerMsg>, thread::JoinHandle<()>) {
    let (req_tx, req_rx) = mpsc::channel::<WorkerReq>();
    let (msg_tx, msg_rx) = mpsc::channel::<WorkerMsg>();

    let handle = thread::Builder::new()
        .name("ams-pdf-worker".into())
        .spawn(move || {
            let _ro = RoGuard(unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok());
            run_worker(bytes, req_rx, msg_tx, ctx);
        })
        .expect("spawn pdf worker thread");

    (req_tx, msg_rx, handle)
}

fn run_worker(bytes: Vec<u8>, req_rx: mpsc::Receiver<WorkerReq>, msg_tx: mpsc::Sender<WorkerMsg>, ctx: egui::Context) {
    let doc = match load_pdf_document(&bytes) {
        Ok(d) => d,
        Err(err) => {
            let _ = msg_tx.send(WorkerMsg::Error(err));
            ctx.request_repaint();
            return;
        }
    };

    let page_sizes = match read_page_sizes(&doc) {
        Ok(sizes) => sizes,
        Err(err) => {
            let _ = msg_tx.send(WorkerMsg::Error(format!("Failed to read PDF pages: {err}")));
            ctx.request_repaint();
            return;
        }
    };

    let page_count = page_sizes.len();
    if msg_tx.send(WorkerMsg::Loaded { page_sizes }).is_err() {
        return;
    }
    ctx.request_repaint();

    let mut pending: Vec<(usize, u32)> = Vec::new();
    let mut last_rendered: Option<(usize, u32)> = None;

    loop {
        // Wait for work when idle; exit as soon as the UI drops `req_tx`.
        if pending.is_empty() {
            match req_rx.recv() {
                Ok(WorkerReq::SetDesired(list)) => {
                    pending = list;
                    if let Some(done) = last_rendered {
                        pending.retain(|&item| item != done);
                    }
                }
                Err(_) => break,
            }
        }

        // Drain newer batches so rapid scrolling or zooming cancels stale work.
        let mut disconnected = false;
        loop {
            match req_rx.try_recv() {
                Ok(WorkerReq::SetDesired(list)) => {
                    pending = list;
                    if let Some(done) = last_rendered {
                        pending.retain(|&item| item != done);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if disconnected {
            break;
        }
        if pending.is_empty() {
            continue;
        }

        let (page_idx, width) = pending.remove(0);
        if page_idx >= page_count {
            continue;
        }

        last_rendered = Some((page_idx, width));
        let msg = match render_page(&doc, page_idx as u32, width) {
            Ok(image) => WorkerMsg::PageRendered { page: page_idx, width, image },
            Err(error) => WorkerMsg::PageError { page: page_idx, width, error },
        };
        if msg_tx.send(msg).is_err() {
            break;
        }
        ctx.request_repaint();
    }
}

fn load_pdf_document(bytes: &[u8]) -> Result<PdfDocument, String> {
    if bytes.is_empty() {
        return Err("PDF file is empty.".to_string());
    }
    let stream = InMemoryRandomAccessStream::new().map_err(format_win_err)?;
    let output = stream.GetOutputStreamAt(0).map_err(format_win_err)?;
    let writer = DataWriter::CreateDataWriter(&output).map_err(format_win_err)?;
    writer.WriteBytes(bytes).map_err(format_win_err)?;
    writer.StoreAsync().map_err(format_win_err)?.join().map_err(format_win_err)?;
    writer.FlushAsync().map_err(format_win_err)?.join().map_err(format_win_err)?;
    let _ = writer.DetachStream();
    drop(writer);
    drop(output);
    stream.Seek(0).map_err(format_win_err)?;

    PdfDocument::LoadFromStreamAsync(&stream)
        .map_err(format_pdf_open_err)?
        .join()
        .map_err(format_pdf_open_err)
}

fn read_page_sizes(doc: &PdfDocument) -> windows::core::Result<Vec<Vec2>> {
    let count = doc.PageCount()?;
    let mut sizes = Vec::with_capacity(count as usize);
    for i in 0..count {
        let page = doc.GetPage(i)?;
        let sz = page.Size()?;
        let w = if sz.Width.is_finite() && sz.Width > 0.0 { sz.Width } else { 612.0 };
        let h = if sz.Height.is_finite() && sz.Height > 0.0 { sz.Height } else { 792.0 };
        sizes.push(Vec2::new(w, h));
        let _ = page.Close();
    }
    Ok(sizes)
}

fn render_page(doc: &PdfDocument, page_idx: u32, width: u32) -> Result<egui::ColorImage, String> {
    let page = doc.GetPage(page_idx).map_err(format_win_err)?;
    let res = (|| {
        let opts = PdfPageRenderOptions::new().map_err(format_win_err)?;
        opts.SetDestinationWidth(width).map_err(format_win_err)?;

        let out_stream = InMemoryRandomAccessStream::new().map_err(format_win_err)?;
        page.RenderWithOptionsToStreamAsync(&out_stream, &opts)
            .map_err(format_win_err)?
            .join()
            .map_err(format_win_err)?;
        out_stream.FlushAsync().map_err(format_win_err)?.join().map_err(format_win_err)?;

        let size = out_stream.Size().map_err(format_win_err)?;
        if size == 0 {
            return Err("Renderer produced empty output.".to_string());
        }
        let byte_len = u32::try_from(size).map_err(|_| "Rendered page is too large.".to_string())?;
        let input = out_stream.GetInputStreamAt(0).map_err(format_win_err)?;
        let reader = DataReader::CreateDataReader(&input).map_err(format_win_err)?;
        let mut png_bytes = Vec::with_capacity(byte_len as usize);
        let mut remaining = byte_len;
        while remaining > 0 {
            let loaded = reader
                .LoadAsync(remaining)
                .map_err(format_win_err)?
                .join()
                .map_err(format_win_err)?;
            if loaded == 0 {
                break;
            }
            let mut chunk = vec![0u8; loaded as usize];
            reader.ReadBytes(&mut chunk).map_err(format_win_err)?;
            png_bytes.extend_from_slice(&chunk);
            remaining = remaining.saturating_sub(loaded);
        }
        let _ = reader.DetachStream();

        let decoded = image::load_from_memory(&png_bytes).map_err(|e| format!("Failed to decode page image: {e}"))?;
        let rgba = decoded.to_rgba8();
        let (w, h) = rgba.dimensions();
        if w == 0 || h == 0 {
            return Err("Decoded page image is empty.".to_string());
        }
        Ok(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw()))
    })();
    let _ = page.Close();
    res
}

fn format_win_err(err: windows::core::Error) -> String {
    let msg = err.message();
    if msg.is_empty() {
        format!("Windows error 0x{:08X}", err.code().0 as u32)
    } else {
        msg.to_string()
    }
}

fn format_pdf_open_err(err: windows::core::Error) -> String {
    let code = err.code().0 as u32;
    let msg = err.message();
    let lower = msg.to_ascii_lowercase();
    if code == 0x8007052B || lower.contains("password") {
        "This PDF is password-protected.".to_string()
    } else if msg.is_empty() {
        format!("Could not open PDF (0x{code:08X}). It may be corrupt or password-protected.")
    } else {
        format!("Could not open PDF: {msg}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_minimal_pdf() -> Vec<u8> {
        let content = b"BT /F1 24 Tf 20 120 Td (Hi) Tj ET\n0 0 0 rg 20 20 60 40 re f\n";
        let objects: Vec<Vec<u8>> = vec![
            b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
            b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_vec(),
            b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_vec(),
            {
                let mut o = format!("5 0 obj\n<< /Length {} >>\nstream\n", content.len()).into_bytes();
                o.extend_from_slice(content);
                o.extend_from_slice(b"\nendstream\nendobj\n");
                o
            },
        ];

        let mut buf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::with_capacity(objects.len());
        for obj in &objects {
            offsets.push(buf.len());
            buf.extend_from_slice(obj);
        }

        let xref_offset = buf.len();
        buf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for off in offsets {
            buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        buf.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n", objects.len() + 1)
                .as_bytes(),
        );
        buf
    }

    #[test]
    fn pages_stay_centred_whatever_the_size_of_the_others() {
        for pan in [0.0, 0.5, 1.0] {
            assert_eq!(page_left(600.0, 800.0, pan), 100.0);
        }
        // Too wide: both edges can be reached, and the middle of the page is in the middle.
        assert_eq!(page_left(1000.0, 800.0, 0.0), VIEW_PAD);
        assert_eq!(page_left(1000.0, 800.0, 0.5), -100.0);
        assert_eq!(page_left(1000.0, 800.0, 1.0) + 1000.0, 800.0 - VIEW_PAD);
    }

    #[test]
    fn worker_loads_and_renders_minimal_pdf() {
        let pdf = make_minimal_pdf();
        let (req_tx, msg_rx, handle) = spawn_worker(pdf, egui::Context::default());

        match msg_rx.recv().expect("loaded message") {
            WorkerMsg::Loaded { page_sizes } => {
                assert_eq!(page_sizes.len(), 1);
                assert!(page_sizes[0].x > 0.0 && page_sizes[0].y > 0.0);
            }
            WorkerMsg::Error(e) => panic!("failed to load minimal PDF: {e}"),
            _ => panic!("unexpected message before Loaded"),
        }

        req_tx.send(WorkerReq::SetDesired(vec![(0, 200)])).expect("send render request");
        match msg_rx.recv().expect("rendered message") {
            WorkerMsg::PageRendered { page, width, image } => {
                assert_eq!(page, 0);
                assert_eq!(width, 200);
                assert!(image.width() > 0 && image.height() > 0);
                assert!(!image.pixels().is_empty());
                assert!(image.pixels().iter().any(|p| p.r() < 250 || p.g() < 250 || p.b() < 250));
            }
            WorkerMsg::PageError { error, .. } => panic!("failed to render page 0: {error}"),
            WorkerMsg::Error(e) => panic!("worker error: {e}"),
            WorkerMsg::Loaded { .. } => panic!("unexpected second Loaded"),
        }

        drop(req_tx);
        handle.join().expect("worker should exit cleanly when sender drops");
    }

    #[test]
    fn worker_reports_error_on_corrupt_pdf() {
        let (req_tx, msg_rx, handle) = spawn_worker(b"not a pdf".to_vec(), egui::Context::default());
        match msg_rx.recv().expect("error message") {
            WorkerMsg::Error(msg) => assert!(!msg.is_empty()),
            _ => panic!("expected WorkerMsg::Error for corrupt bytes"),
        }
        drop(req_tx);
        handle.join().expect("worker exits");
    }

    #[test]
    fn width_tolerance_is_symmetric() {
        assert!(!width_needs_render(1000, 1100));
        assert!(!width_needs_render(1000, 900));
        assert!(width_needs_render(1000, 1200));
        assert!(width_needs_render(1000, 800));
        assert!(width_needs_render(0, 500));
    }
}
