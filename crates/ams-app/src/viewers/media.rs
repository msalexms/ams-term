//! Audio and video played with Windows Media Foundation (`IMFMediaEngine` in frame-server mode).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use egui::{
    Align, Color32, ColorImage, Context, CornerRadius, Key, Layout, Pos2, Rect, RichText, Sense,
    Shape, Slider, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};
use parking_lot::Mutex;
use windows::core::{BSTR, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, Result as WinResult};
use windows::Win32::Foundation::{E_NOINTERFACE, E_POINTER, RECT, S_OK};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA,
    IWICBitmap, IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapLockRead, WICRect,
};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFMediaEngine, IMFMediaEngineClassFactory,
    IMFMediaEngineNotify, IMFMediaEngineNotify_Vtbl, MFARGB, MFCreateAttributes, MFShutdown,
    MFStartup, MFVideoNormalizedRect, MFSTARTUP_FULL, MF_MEDIA_ENGINE_CALLBACK,
    MF_MEDIA_ENGINE_ERR_ABORTED, MF_MEDIA_ENGINE_ERR_DECODE, MF_MEDIA_ENGINE_ERR_ENCRYPTED,
    MF_MEDIA_ENGINE_ERR_NETWORK, MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED,
    MF_MEDIA_ENGINE_EVENT_CANPLAY, MF_MEDIA_ENGINE_EVENT_CANPLAYTHROUGH,
    MF_MEDIA_ENGINE_EVENT_DURATIONCHANGE, MF_MEDIA_ENGINE_EVENT_ENDED,
    MF_MEDIA_ENGINE_EVENT_ERROR, MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY,
    MF_MEDIA_ENGINE_EVENT_LOADEDDATA, MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA,
    MF_MEDIA_ENGINE_EVENT_PAUSE, MF_MEDIA_ENGINE_EVENT_PLAY, MF_MEDIA_ENGINE_EVENT_PLAYING,
    MF_MEDIA_ENGINE_EVENT_SEEKED, MF_MEDIA_ENGINE_EVENT_TIMEUPDATE,
    MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC, MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

use crate::theme::AppTheme;

const MAX_VIDEO_SIDE: u32 = 1920;
const CONTROL_BAR_HEIGHT: f32 = 44.0;
const SEEK_STEP_SECS: f64 = 5.0;
const DRAG_SEEK_THROTTLE: Duration = Duration::from_millis(80);
const PLAYBACK_UI_TICK: Duration = Duration::from_millis(250);

/// A playing (or paused) audio or video file. Dropping it stops playback.
pub struct MediaView {
    file_name: String,
    tx: mpsc::Sender<Cmd>,
    state: Arc<Mutex<MediaState>>,
    texture: Option<TextureHandle>,
    uploaded_seq: u64,
    uploaded_size: (u32, u32),
    dragging_seek: Option<f64>,
    last_drag_seek_sent: Instant,
}

enum Cmd {
    Play,
    Pause,
    Seek(f64),
    SetVolume(f64),
    SetMuted(bool),
    SetLoop(bool),
    Shutdown,
}

struct MediaState {
    loaded: bool,
    duration: f64,
    current_time: f64,
    paused: bool,
    ended: bool,
    has_video: bool,
    native_size: (u32, u32),
    volume: f64,
    muted: bool,
    looping: bool,
    error: Option<String>,
    frame_rgba: Vec<u8>,
    frame_w: u32,
    frame_h: u32,
    frame_seq: u64,
    pending_events: Vec<(u32, usize, u32)>,
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            loaded: false,
            duration: 0.0,
            current_time: 0.0,
            paused: true,
            ended: false,
            has_video: false,
            native_size: (0, 0),
            volume: 1.0,
            muted: false,
            looping: false,
            error: None,
            frame_rgba: Vec::new(),
            frame_w: 0,
            frame_h: 0,
            frame_seq: 0,
            pending_events: Vec::new(),
        }
    }
}

struct StateSnapshot {
    loaded: bool,
    duration: f64,
    current_time: f64,
    paused: bool,
    has_video: bool,
    native_size: (u32, u32),
    volume: f64,
    muted: bool,
    looping: bool,
    error: Option<String>,
    frame_size: (u32, u32),
}

impl MediaView {
    /// Opens the local file at `path`, paused at the start; `ctx` is repainted for new frames.
    pub fn new(path: PathBuf, ctx: Context) -> Self {
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let state = Arc::new(Mutex::new(MediaState::default()));
        let (tx, rx) = mpsc::channel();

        let worker_state = Arc::clone(&state);
        let worker_ctx = ctx.clone();
        if let Err(err) = std::thread::Builder::new()
            .name("ams-media".into())
            .spawn(move || run_worker(path, worker_ctx, worker_state, rx))
        {
            state.lock().error = Some(format!("Could not start media thread: {err}"));
            ctx.request_repaint();
        }

        Self {
            file_name,
            tx,
            state,
            texture: None,
            uploaded_seq: 0,
            uploaded_size: (0, 0),
            dragging_seek: None,
            last_drag_seek_sent: Instant::now(),
        }
    }

    /// Draws the video (or an audio card) with its controls in `ui`.
    pub fn show(&mut self, ui: &mut Ui, theme: &AppTheme) {
        let total_rect = ui.available_rect_before_wrap();
        if total_rect.width() <= 0.0 || total_rect.height() <= 0.0 {
            return;
        }
        let bar_h = CONTROL_BAR_HEIGHT.min(total_rect.height());
        let stage_rect = Rect::from_min_max(
            total_rect.min,
            Pos2::new(total_rect.right(), total_rect.bottom() - bar_h),
        );
        let bar_rect = Rect::from_min_max(
            Pos2::new(total_rect.left(), stage_rect.bottom()),
            total_rect.max,
        );

        let snap = self.snapshot_and_upload_frame(ui.ctx());

        // Keyboard shortcuts when pointer is over the viewer and no text input has focus.
        if snap.error.is_none()
            && snap.loaded
            && ui.rect_contains_pointer(total_rect)
            && !ui.ctx().egui_wants_keyboard_input()
        {
            let (toggle_play, seek_back, seek_fwd) = ui.input(|i| {
                (
                    i.key_pressed(Key::Space),
                    i.key_pressed(Key::ArrowLeft),
                    i.key_pressed(Key::ArrowRight),
                )
            });
            if toggle_play {
                self.toggle_play(snap.paused);
            }
            if seek_back || seek_fwd {
                let delta = if seek_fwd { SEEK_STEP_SECS } else { -SEEK_STEP_SECS };
                let base = self.dragging_seek.unwrap_or(snap.current_time);
                let target = clamp_seek(base + delta, snap.duration);
                self.dragging_seek = None;
                let _ = self.tx.send(Cmd::Seek(target));
            }
        }

        // Reserve total area inside parent ui.
        ui.allocate_rect(total_rect, Sense::hover());

        self.render_stage(ui, stage_rect, &snap, theme);
        self.render_controls(ui, bar_rect, &snap, theme);
    }

    /// Short text for the status bar, such as `1:23 / 4:56  ·  1920 × 1080`.
    pub fn status(&self) -> String {
        let s = self.state.lock();
        if let Some(err) = &s.error {
            return err.clone();
        }
        if !s.loaded {
            return "Loading…".to_string();
        }
        let times = format!("{} / {}", format_time(s.current_time), format_time(s.duration));
        if s.has_video && s.native_size.0 > 0 && s.native_size.1 > 0 {
            format!("{times}  ·  {} × {}", s.native_size.0, s.native_size.1)
        } else {
            times
        }
    }

    /// Pauses playback (the tab was closed or hidden).
    pub fn pause(&mut self) {
        let _ = self.tx.send(Cmd::Pause);
    }

    fn toggle_play(&self, currently_paused: bool) {
        if currently_paused {
            let _ = self.tx.send(Cmd::Play);
        } else {
            let _ = self.tx.send(Cmd::Pause);
        }
    }

    fn snapshot_and_upload_frame(&mut self, ctx: &Context) -> StateSnapshot {
        let (snap, pending_frame) = {
            let s = self.state.lock();
            let frame_size = (s.frame_w, s.frame_h);
            let need_upload = s.frame_seq != self.uploaded_seq
                && s.frame_w > 0
                && s.frame_h > 0
                && s.frame_rgba.len() == (s.frame_w as usize) * (s.frame_h as usize) * 4;
            let pending = if need_upload {
                Some((s.frame_seq, s.frame_w, s.frame_h, s.frame_rgba.clone()))
            } else {
                None
            };
            let snap = StateSnapshot {
                loaded: s.loaded,
                duration: s.duration,
                current_time: s.current_time,
                paused: s.paused,
                has_video: s.has_video,
                native_size: s.native_size,
                volume: s.volume,
                muted: s.muted,
                looping: s.looping,
                error: s.error.clone(),
                frame_size,
            };
            (snap, pending)
        };

        if let Some((seq, w, h, rgba)) = pending_frame {
            let img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            if let Some(tex) = self.texture.as_mut()
                && self.uploaded_size == (w, h)
            {
                tex.set(img, TextureOptions::LINEAR);
            } else {
                let tex = ctx.load_texture("ams_media_frame", img, TextureOptions::LINEAR);
                self.texture = Some(tex);
                self.uploaded_size = (w, h);
            }
            self.uploaded_seq = seq;
        }

        snap
    }

    fn render_stage(&mut self, ui: &mut Ui, rect: Rect, snap: &StateSnapshot, theme: &AppTheme) {
        let painter = ui.painter_at(rect);

        if let Some(err) = &snap.error {
            painter.rect_filled(rect, CornerRadius::ZERO, theme.bg_rail);
            let card_w = (rect.width() - 48.0).clamp(220.0, 440.0);
            let card_rect = Rect::from_center_size(rect.center(), Vec2::new(card_w, 168.0));
            painter.rect_filled(card_rect, CornerRadius::same(10), theme.bg_surface);
            painter.rect_stroke(card_rect, CornerRadius::same(10), Stroke::new(1.0, theme.border), StrokeKind::Inside);

            draw_error_icon(
                &painter,
                Pos2::new(card_rect.center().x, card_rect.top() + 44.0),
                20.0,
                theme.status_err,
            );
            let mut card_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_max(
                        Pos2::new(card_rect.left() + 20.0, card_rect.top() + 72.0),
                        Pos2::new(card_rect.right() - 20.0, card_rect.bottom() - 16.0),
                    ))
                    .layout(Layout::top_down(Align::Center)),
            );
            card_ui.label(RichText::new("Unable to play media").size(14.0).strong().color(theme.fg_primary));
            card_ui.add_space(4.0);
            card_ui.label(RichText::new(err).size(12.0).color(theme.fg_muted));
            card_ui.add_space(6.0);
            card_ui.add(egui::Label::new(RichText::new(&self.file_name).size(11.0).monospace().color(alpha(theme.fg_muted, 0.8))).truncate());
            return;
        }

        if snap.has_video {
            painter.rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
            let resp = ui.interact(rect, ui.scope_id().with("media_video_stage"), Sense::click());
            if let Some(tex) = &self.texture
                && snap.frame_size.0 > 0
                && snap.frame_size.1 > 0
            {
                let (sw, sh) = if snap.native_size.0 > 0 && snap.native_size.1 > 0 {
                    (snap.native_size.0 as f32, snap.native_size.1 as f32)
                } else {
                    (snap.frame_size.0 as f32, snap.frame_size.1 as f32)
                };
                let dst = fit_rect(rect, sw, sh);
                painter.image(
                    tex.id(),
                    dst,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Loading…",
                    egui::FontId::proportional(13.0),
                    Color32::from_gray(160),
                );
            }
            if resp.clicked() {
                self.toggle_play(snap.paused);
            }
            return;
        }

        if snap.loaded {
            painter.rect_filled(rect, CornerRadius::ZERO, theme.bg_rail);
            let card_w = (rect.width() - 48.0).clamp(200.0, 380.0);
            let card_h = (rect.height() - 32.0).clamp(140.0, 220.0);
            let card_rect = Rect::from_center_size(rect.center(), Vec2::new(card_w, card_h));
            painter.rect_filled(card_rect, CornerRadius::same(12), theme.bg_surface);
            painter.rect_stroke(card_rect, CornerRadius::same(12), Stroke::new(1.0, theme.border), StrokeKind::Inside);

            let badge_center = Pos2::new(card_rect.center().x, card_rect.center().y - 26.0);
            let badge_r = 34.0;
            let accent_col = if snap.paused { theme.fg_muted } else { theme.accent };
            painter.circle_filled(badge_center, badge_r, alpha(accent_col, 0.14));
            painter.circle_stroke(badge_center, badge_r, Stroke::new(1.0, alpha(accent_col, 0.35)));
            draw_music_note_icon(&painter, badge_center, 30.0, accent_col);

            let text_rect = Rect::from_min_max(
                Pos2::new(card_rect.left() + 20.0, badge_center.y + badge_r + 16.0),
                Pos2::new(card_rect.right() - 20.0, card_rect.bottom() - 14.0),
            );
            let mut card_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(text_rect)
                    .layout(Layout::top_down(Align::Center)),
            );
            card_ui.add(
                egui::Label::new(
                    RichText::new(&self.file_name).size(13.5).strong().color(theme.fg_primary),
                )
                .truncate(),
            );
            card_ui.add_space(2.0);
            let subtitle = if snap.duration > 0.0 {
                format!("Audio  ·  {}", format_time(snap.duration))
            } else {
                "Audio".to_string()
            };
            card_ui.label(RichText::new(subtitle).size(11.5).color(theme.fg_muted));
            return;
        }

        // Still loading metadata.
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Loading…",
            egui::FontId::proportional(13.0),
            Color32::from_gray(160),
        );
    }

    fn render_controls(&mut self, ui: &mut Ui, rect: Rect, snap: &StateSnapshot, theme: &AppTheme) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, theme.bg_panel);
        painter.line_segment(
            [Pos2::new(rect.left(), rect.top()), Pos2::new(rect.right(), rect.top())],
            Stroke::new(1.0, theme.border),
        );

        let enabled = snap.loaded && snap.error.is_none();
        let inner = rect.shrink2(Vec2::new(10.0, 6.0));
        let mut bar_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::left_to_right(Align::Center)),
        );
        bar_ui.spacing_mut().item_spacing.x = 8.0;

        // Play / Pause button.
        let play_resp = icon_button(&mut bar_ui, Vec2::splat(28.0), enabled, false, theme, |p, r, col| {
            if snap.paused {
                draw_play_icon(p, r.center() + Vec2::new(1.0, 0.0), 12.0, col);
            } else {
                draw_pause_icon(p, r.center(), 12.0, col);
            }
        })
        .on_hover_text(if snap.paused { "Play (Space)" } else { "Pause (Space)" });
        if play_resp.clicked() {
            self.toggle_play(snap.paused);
        }

        // Current time.
        let shown_pos = self.dragging_seek.unwrap_or(snap.current_time);
        let time_str = if snap.loaded { format_time(shown_pos) } else { "--:--".to_string() };
        bar_ui.label(
            RichText::new(time_str)
                .size(11.5)
                .monospace()
                .color(theme.fg_primary),
        );

        // Compute remaining width for the seek slider so right-side controls stay pinned.
        let dur_str = if snap.duration > 0.0 { format_time(snap.duration) } else { "--:--".to_string() };
        let dur_est = dur_str.len() as f32 * 7.2 + 8.0;
        let right_controls_w = dur_est + 26.0 + 78.0 + 26.0 + 8.0 * 4.0 + 14.0;
        let slider_w = (bar_ui.available_width() - right_controls_w).max(40.0);

        let max_dur = snap.duration.max(0.0);
        let mut seek_val = shown_pos.clamp(0.0, if max_dur > 0.0 { max_dur } else { 1.0 });
        let seek_range = 0.0..=(if max_dur > 0.0 { max_dur } else { 1.0 });
        bar_ui.scope(|ui| {
            ui.spacing_mut().slider_width = slider_w;
            ui.visuals_mut().widgets.inactive.bg_fill = alpha(theme.fg_muted, 0.35);
            ui.visuals_mut().widgets.inactive.fg_stroke = Stroke::new(1.0, theme.fg_primary);
            ui.visuals_mut().selection.bg_fill = theme.accent;
            let resp = ui.add_enabled(
                enabled && max_dur > 0.0,
                Slider::new(&mut seek_val, seek_range)
                    .show_value(false)
                    .trailing_fill(true),
            );
            if resp.drag_started() {
                self.dragging_seek = Some(seek_val);
            }
            if resp.dragged() {
                self.dragging_seek = Some(seek_val);
                if self.last_drag_seek_sent.elapsed() >= DRAG_SEEK_THROTTLE {
                    self.last_drag_seek_sent = Instant::now();
                    let _ = self.tx.send(Cmd::Seek(seek_val));
                }
            }
            if resp.drag_stopped() {
                self.dragging_seek = None;
                let _ = self.tx.send(Cmd::Seek(seek_val));
            } else if resp.changed() && !resp.dragged() {
                self.dragging_seek = None;
                let _ = self.tx.send(Cmd::Seek(seek_val));
            }
        });

        // Duration.
        bar_ui.label(
            RichText::new(dur_str)
                .size(11.5)
                .monospace()
                .color(theme.fg_muted),
        );

        // Mute toggle.
        let mute_resp = icon_button(&mut bar_ui, Vec2::splat(26.0), true, snap.muted, theme, |p, r, col| {
            draw_speaker_icon(p, r.center(), 13.0, snap.muted || snap.volume <= 0.001, col);
        })
        .on_hover_text(if snap.muted { "Unmute" } else { "Mute" });
        if mute_resp.clicked() {
            let _ = self.tx.send(Cmd::SetMuted(!snap.muted));
        }

        // Volume slider.
        let mut vol = if snap.muted { 0.0 } else { snap.volume.clamp(0.0, 1.0) };
        bar_ui.scope(|ui| {
            ui.spacing_mut().slider_width = 62.0;
            ui.visuals_mut().widgets.inactive.bg_fill = alpha(theme.fg_muted, 0.35);
            ui.visuals_mut().selection.bg_fill = theme.accent;
            let resp = ui.add(
                Slider::new(&mut vol, 0.0..=1.0)
                    .show_value(false)
                    .trailing_fill(true),
            )
            .on_hover_text(format!("Volume {}%", (vol * 100.0).round() as u32));
            if resp.changed() {
                let _ = self.tx.send(Cmd::SetVolume(vol));
                if vol > 0.0 && snap.muted {
                    let _ = self.tx.send(Cmd::SetMuted(false));
                }
            }
        });

        // Loop toggle.
        let loop_resp = icon_button(&mut bar_ui, Vec2::splat(26.0), true, snap.looping, theme, |p, r, col| {
            draw_loop_icon(p, r.center(), 13.0, col);
        })
        .on_hover_text(if snap.looping { "Loop: on" } else { "Loop: off" });
        if loop_resp.clicked() {
            let _ = self.tx.send(Cmd::SetLoop(!snap.looping));
        }
    }
}

impl Drop for MediaView {
    fn drop(&mut self) {
        // Send shutdown without joining so closing a tab never blocks the UI thread.
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

// ---------------------------------------------------------------------------
// Media Foundation worker thread
// ---------------------------------------------------------------------------

struct ComGuard(bool);
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

struct MfGuard(bool);
impl Drop for MfGuard {
    fn drop(&mut self) {
        if self.0 {
            let _ = unsafe { MFShutdown() };
        }
    }
}

/// Manual COM implementation of `IMFMediaEngineNotify` (avoids needing `windows-core` as a direct
/// dependency for the `#[windows::core::implement]` macro's generated `::windows_core::` paths).
#[repr(C)]
struct MediaNotify {
    vtable: *const IMFMediaEngineNotify_Vtbl,
    refs: AtomicU32,
    state: Arc<Mutex<MediaState>>,
    ctx: Context,
}

impl MediaNotify {
    const VTABLE: IMFMediaEngineNotify_Vtbl = IMFMediaEngineNotify_Vtbl {
        base__: IUnknown_Vtbl {
            QueryInterface: Self::query_interface,
            AddRef: Self::add_ref,
            Release: Self::release,
        },
        EventNotify: Self::event_notify,
    };

    fn into_unknown(state: Arc<Mutex<MediaState>>, ctx: Context) -> IUnknown {
        let ptr = Box::into_raw(Box::new(Self {
            vtable: &Self::VTABLE,
            refs: AtomicU32::new(1),
            state,
            ctx,
        }));
        unsafe { IUnknown::from_raw(ptr.cast()) }
    }

    unsafe extern "system" fn query_interface(
        this: *mut core::ffi::c_void,
        iid: *const GUID,
        out: *mut *mut core::ffi::c_void,
    ) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        unsafe { *out = std::ptr::null_mut() };
        if iid.is_null() {
            return E_NOINTERFACE;
        }
        let iid = unsafe { *iid };
        if iid == IUnknown::IID || iid == IMFMediaEngineNotify::IID {
            unsafe {
                Self::add_ref(this);
                *out = this;
            }
            return S_OK;
        }
        E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut core::ffi::c_void) -> u32 {
        let me = unsafe { &*(this as *const Self) };
        me.refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut core::ffi::c_void) -> u32 {
        let me = unsafe { &*(this as *const Self) };
        let prev = me.refs.fetch_sub(1, Ordering::Release);
        if prev == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            unsafe { drop(Box::from_raw(this as *mut Self)) };
        }
        prev - 1
    }

    unsafe extern "system" fn event_notify(
        this: *mut core::ffi::c_void,
        event: u32,
        param1: usize,
        param2: u32,
    ) -> HRESULT {
        // Catch unwinds across the extern "system" ABI boundary.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let me = unsafe { &*(this as *const Self) };
            // Never call back into IMFMediaEngine from its notification thread; record and handle on the worker loop.
            let mut s = me.state.lock();
            s.pending_events.push((event, param1, param2));
            let wake_ui = matches!(
                event as i32,
                x if x == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0
                    || x == MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY.0
                    || x == MF_MEDIA_ENGINE_EVENT_ERROR.0
                    || x == MF_MEDIA_ENGINE_EVENT_ENDED.0
                    || x == MF_MEDIA_ENGINE_EVENT_PLAY.0
                    || x == MF_MEDIA_ENGINE_EVENT_PLAYING.0
                    || x == MF_MEDIA_ENGINE_EVENT_PAUSE.0
                    || x == MF_MEDIA_ENGINE_EVENT_SEEKED.0
            );
            drop(s);
            if wake_ui {
                me.ctx.request_repaint();
            }
        }));
        S_OK
    }
}

fn run_worker(
    path: PathBuf,
    ctx: Context,
    state: Arc<Mutex<MediaState>>,
    rx: mpsc::Receiver<Cmd>,
) {
    let co_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _com_guard = ComGuard(co_hr.is_ok());

    if let Err(err) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) } {
        set_error(&state, &ctx, format!("Media Foundation startup failed: {err}"));
        return;
    }
    let _mf_guard = MfGuard(true);

    let engine = match create_engine(&path, &state, &ctx) {
        Ok(e) => e,
        Err(msg) => {
            set_error(&state, &ctx, msg);
            return;
        }
    };

    let mut wic_factory: Option<IWICImagingFactory> = None;
    let mut frame_target: Option<FrameTarget> = None;
    let mut rgba_scratch: Vec<u8> = Vec::new();
    let mut has_video = false;
    let mut loaded = false;
    let mut paused = true;
    let mut got_first_frame = false;
    let mut need_frame = false;
    let mut has_error = false;
    let mut last_tick_update = Instant::now();
    let mut last_frame_attempt = Instant::now() - Duration::from_secs(1);

    let mut pending_cmd: Option<Cmd> = None;
    loop {
        // Process any command that woke us up plus everything queued.
        let mut should_exit = false;
        while let Some(cmd) = pending_cmd.take().or_else(|| match rx.try_recv() {
            Ok(c) => Some(c),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Cmd::Shutdown),
        }) {
            match cmd {
                Cmd::Play => {
                    unsafe {
                        if engine.IsEnded().as_bool() {
                            let _ = engine.SetCurrentTime(0.0);
                        }
                        if let Err(e) = engine.Play() {
                            set_error(&state, &ctx, format!("Playback failed: {e}"));
                            has_error = true;
                        }
                    }
                    let info = refresh_state(&engine, &state);
                    has_video = info.has_video;
                    paused = info.paused;
                    ctx.request_repaint();
                }
                Cmd::Pause => {
                    let _ = unsafe { engine.Pause() };
                    let info = refresh_state(&engine, &state);
                    paused = info.paused;
                    ctx.request_repaint();
                }
                Cmd::Seek(secs) => {
                    let dur = sanitize_duration(unsafe { engine.GetDuration() });
                    let target = clamp_seek(secs, dur);
                    let _ = unsafe { engine.SetCurrentTime(target) };
                    state.lock().current_time = target;
                    if has_video {
                        need_frame = true;
                    }
                    ctx.request_repaint();
                }
                Cmd::SetVolume(vol) => {
                    let v = vol.clamp(0.0, 1.0);
                    let _ = unsafe { engine.SetVolume(v) };
                    state.lock().volume = v;
                    ctx.request_repaint();
                }
                Cmd::SetMuted(muted) => {
                    let _ = unsafe { engine.SetMuted(muted) };
                    state.lock().muted = muted;
                    ctx.request_repaint();
                }
                Cmd::SetLoop(looping) => {
                    let _ = unsafe { engine.SetLoop(looping) };
                    state.lock().looping = looping;
                    ctx.request_repaint();
                }
                Cmd::Shutdown => {
                    should_exit = true;
                    break;
                }
            }
        }
        if should_exit {
            break;
        }

        // Handle notifications pushed by MediaNotify.
        let events: Vec<(u32, usize, u32)> = {
            let mut s = state.lock();
            if s.pending_events.is_empty() {
                Vec::new()
            } else {
                std::mem::take(&mut s.pending_events)
            }
        };
        for (ev, p1, p2) in events {
            let ev_i32 = ev as i32;
            if ev_i32 == MF_MEDIA_ENGINE_EVENT_ERROR.0 {
                let msg = read_engine_error(&engine, p1, p2);
                set_error(&state, &ctx, msg);
                has_error = true;
                paused = true;
            } else if ev_i32 == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0
                || ev_i32 == MF_MEDIA_ENGINE_EVENT_LOADEDDATA.0
                || ev_i32 == MF_MEDIA_ENGINE_EVENT_CANPLAY.0
                || ev_i32 == MF_MEDIA_ENGINE_EVENT_CANPLAYTHROUGH.0
            {
                loaded = true;
                state.lock().loaded = true;
                let info = refresh_state(&engine, &state);
                has_video = info.has_video;
                paused = info.paused;
                if has_video && !got_first_frame {
                    need_frame = true;
                }
                ctx.request_repaint();
            } else if ev_i32 == MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY.0 {
                loaded = true;
                state.lock().loaded = true;
                let info = refresh_state(&engine, &state);
                has_video = info.has_video;
                paused = info.paused;
                need_frame = true;
                ctx.request_repaint();
            } else if ev_i32 == MF_MEDIA_ENGINE_EVENT_ENDED.0 {
                let info = refresh_state(&engine, &state);
                paused = info.paused;
                state.lock().ended = true;
                ctx.request_repaint();
            } else if ev_i32 == MF_MEDIA_ENGINE_EVENT_PLAY.0
                || ev_i32 == MF_MEDIA_ENGINE_EVENT_PLAYING.0
                || ev_i32 == MF_MEDIA_ENGINE_EVENT_PAUSE.0
                || ev_i32 == MF_MEDIA_ENGINE_EVENT_SEEKED.0
                || ev_i32 == MF_MEDIA_ENGINE_EVENT_DURATIONCHANGE.0
            {
                let info = refresh_state(&engine, &state);
                has_video = info.has_video;
                paused = info.paused;
                if ev_i32 == MF_MEDIA_ENGINE_EVENT_SEEKED.0 && has_video {
                    need_frame = true;
                }
                ctx.request_repaint();
            } else if ev_i32 == MF_MEDIA_ENGINE_EVENT_TIMEUPDATE.0 {
                let info = refresh_state(&engine, &state);
                paused = info.paused;
            }
        }

        // Poll video frames via OnVideoStreamTick -> TransferVideoFrame -> IWICBitmap.
        if has_video && !has_error {
            let tick_ready = on_video_stream_tick(&engine);
            let retry_ok = need_frame && last_frame_attempt.elapsed() >= Duration::from_millis(16);
            if tick_ready || retry_ok {
                last_frame_attempt = Instant::now();
                let (mut nw, mut nh) = (0u32, 0u32);
                if unsafe { engine.GetNativeVideoSize(Some(&mut nw), Some(&mut nh)) }.is_ok()
                    && nw > 0
                    && nh > 0
                {
                    state.lock().native_size = (nw, nh);
                    let (tw, th) = capped_frame_size(nw, nh, MAX_VIDEO_SIDE);
                    if wic_factory.is_none() {
                        wic_factory = unsafe {
                            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
                        };
                    }
                    if let Some(factory) = &wic_factory {
                        match transfer_frame(&engine, factory, &mut frame_target, tw, th, &mut rgba_scratch) {
                            Ok(()) => {
                                let mut s = state.lock();
                                std::mem::swap(&mut s.frame_rgba, &mut rgba_scratch);
                                s.frame_w = tw;
                                s.frame_h = th;
                                s.frame_seq = s.frame_seq.wrapping_add(1);
                                drop(s);
                                got_first_frame = true;
                                need_frame = false;
                                ctx.request_repaint();
                            }
                            Err(_) if tick_ready => {
                                // Try again once on the next tick.
                                need_frame = true;
                            }
                            Err(_) => {}
                        }
                    }
                }
            }
        }

        // Repaint ~4x/s while playing so the clock and seek bar advance smoothly.
        if !paused && !has_error && last_tick_update.elapsed() >= PLAYBACK_UI_TICK {
            let info = refresh_state(&engine, &state);
            paused = info.paused;
            has_video = info.has_video;
            last_tick_update = Instant::now();
            ctx.request_repaint();
        }

        let wait = if !paused && has_video {
            Duration::from_millis(4)
        } else if !paused {
            Duration::from_millis(50)
        } else if has_error {
            Duration::from_millis(200)
        } else if !loaded || (has_video && !got_first_frame) {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(50)
        };

        match rx.recv_timeout(wait) {
            Ok(cmd) => pending_cmd = Some(cmd),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(frame_target);
    drop(wic_factory);
    let _ = unsafe { engine.Shutdown() };
}

fn create_engine(
    path: &Path,
    state: &Arc<Mutex<MediaState>>,
    ctx: &Context,
) -> Result<IMFMediaEngine, String> {
    let mut attrs_opt = None;
    unsafe { MFCreateAttributes(&mut attrs_opt, 2) }
        .map_err(|e| format!("MFCreateAttributes failed: {e}"))?;
    let attrs = attrs_opt.ok_or_else(|| "MFCreateAttributes returned null".to_string())?;

    let notify_unk = MediaNotify::into_unknown(Arc::clone(state), ctx.clone());

    unsafe { attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify_unk) }
        .map_err(|e| format!("SetUnknown(callback) failed: {e}"))?;
    unsafe { attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32) }
        .map_err(|e| format!("SetUINT32(video format) failed: {e}"))?;

    let factory: IMFMediaEngineClassFactory =
        unsafe { CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("Could not create MFMediaEngineClassFactory: {e}"))?;

    let engine = unsafe { factory.CreateInstance(0, &attrs) }
        .map_err(|e| format!("Could not create IMFMediaEngine: {e}"))?;

    let _ = unsafe { engine.SetPreload(MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC) };
    let _ = unsafe { engine.SetAutoPlay(false) };
    let _ = unsafe { engine.SetVolume(1.0) };
    let _ = unsafe { engine.SetMuted(false) };
    let _ = unsafe { engine.SetLoop(false) };

    let source = mf_source_path(path);
    let bstr = BSTR::from(source.as_str());
    unsafe { engine.SetSource(&bstr) }
        .map_err(|e| format!("Could not open media file: {e}"))?;

    Ok(engine)
}

struct FrameTarget {
    bitmap: IWICBitmap,
    width: u32,
    height: u32,
    premultiplied: bool,
}

fn transfer_frame(
    engine: &IMFMediaEngine,
    factory: &IWICImagingFactory,
    target: &mut Option<FrameTarget>,
    tw: u32,
    th: u32,
    rgba_dst: &mut Vec<u8>,
) -> WinResult<()> {
    let needs_new = !matches!(target, Some(t) if t.width == tw && t.height == th);
    if needs_new {
        let bmp = unsafe {
            factory.CreateBitmap(tw, th, &GUID_WICPixelFormat32bppBGRA, WICBitmapCacheOnLoad)?
        };
        *target = Some(FrameTarget {
            bitmap: bmp,
            width: tw,
            height: th,
            premultiplied: false,
        });
    }

    let src_norm = MFVideoNormalizedRect {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
    };
    let dst_rect = RECT {
        left: 0,
        top: 0,
        right: tw as i32,
        bottom: th as i32,
    };
    let border = MFARGB {
        rgbBlue: 0,
        rgbGreen: 0,
        rgbRed: 0,
        rgbAlpha: 255,
    };

    let t = target.as_mut().expect("target initialized");
    let unk: IUnknown = t.bitmap.cast()?;
    if unsafe { engine.TransferVideoFrame(&unk, Some(&src_norm), &dst_rect, Some(&border)) }.is_err() {
        if !t.premultiplied {
            let bmp = unsafe {
                factory.CreateBitmap(tw, th, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?
            };
            t.bitmap = bmp;
            t.premultiplied = true;
            let unk2: IUnknown = t.bitmap.cast()?;
            unsafe { engine.TransferVideoFrame(&unk2, Some(&src_norm), &dst_rect, Some(&border)) }?;
        } else {
            return unsafe { engine.TransferVideoFrame(&unk, Some(&src_norm), &dst_rect, Some(&border)) };
        }
    }

    let wic_rect = WICRect {
        X: 0,
        Y: 0,
        Width: tw as i32,
        Height: th as i32,
    };
    let lock = unsafe { t.bitmap.Lock(&wic_rect, WICBitmapLockRead.0 as u32)? };
    let stride = unsafe { lock.GetStride()? } as usize;
    let mut buf_size = 0u32;
    let mut data_ptr: *mut u8 = std::ptr::null_mut();
    unsafe { lock.GetDataPointer(&mut buf_size, &mut data_ptr)? };

    if data_ptr.is_null() {
        return Ok(());
    }
    let min_bytes = (th as usize)
        .saturating_sub(1)
        .saturating_mul(stride)
        .saturating_add((tw as usize).saturating_mul(4));
    if (buf_size as usize) < min_bytes {
        return Ok(());
    }
    let src = unsafe { std::slice::from_raw_parts(data_ptr, buf_size as usize) };
    bgra_to_rgba(src, stride, tw as usize, th as usize, rgba_dst);
    Ok(())
}

/// Calls `IMFMediaEngine::OnVideoStreamTick` directly so we distinguish `S_OK` (new frame) from `S_FALSE`.
fn on_video_stream_tick(engine: &IMFMediaEngine) -> bool {
    let mut pts: i64 = 0;
    let hr = unsafe {
        (Interface::vtable(engine).OnVideoStreamTick)(Interface::as_raw(engine), &mut pts)
    };
    hr == S_OK
}

struct EngineInfo {
    has_video: bool,
    paused: bool,
}

fn refresh_state(engine: &IMFMediaEngine, state: &Arc<Mutex<MediaState>>) -> EngineInfo {
    let duration = sanitize_duration(unsafe { engine.GetDuration() });
    let current_time = sanitize_duration(unsafe { engine.GetCurrentTime() });
    let paused = unsafe { engine.IsPaused().as_bool() };
    let ended = unsafe { engine.IsEnded().as_bool() };
    let has_video = unsafe { engine.HasVideo().as_bool() };
    let mut nw = 0u32;
    let mut nh = 0u32;
    let native_ok = has_video
        && unsafe { engine.GetNativeVideoSize(Some(&mut nw), Some(&mut nh)) }.is_ok()
        && nw > 0
        && nh > 0;

    let mut s = state.lock();
    if duration > 0.0 || s.duration == 0.0 {
        s.duration = duration;
    }
    s.current_time = current_time;
    s.paused = paused || ended;
    s.ended = ended;
    s.has_video = has_video;
    if native_ok {
        s.native_size = (nw, nh);
    }
    EngineInfo {
        has_video,
        paused: s.paused,
    }
}

fn read_engine_error(engine: &IMFMediaEngine, param1: usize, param2: u32) -> String {
    if let Ok(err) = unsafe { engine.GetError() } {
        let code = unsafe { err.GetErrorCode() };
        let ext = unsafe { err.GetExtendedErrorCode() }
            .err()
            .map(|e| e.code().0);
        return error_message(code, ext);
    }
    let ext = if param2 != 0 { Some(param2 as i32) } else { None };
    error_message(param1 as u16, ext)
}

fn set_error(state: &Arc<Mutex<MediaState>>, ctx: &Context, msg: String) {
    let mut s = state.lock();
    s.error = Some(msg);
    s.paused = true;
    drop(s);
    ctx.request_repaint();
}

// ---------------------------------------------------------------------------
// Pure helpers
// ---------------------------------------------------------------------------

fn sanitize_duration(secs: f64) -> f64 {
    if secs.is_finite() && secs >= 0.0 {
        secs
    } else {
        0.0
    }
}

fn clamp_seek(secs: f64, duration: f64) -> f64 {
    if !secs.is_finite() {
        return 0.0;
    }
    if duration > 0.0 {
        secs.clamp(0.0, duration)
    } else {
        secs.max(0.0)
    }
}

fn format_time(secs: f64) -> String {
    let total = if secs.is_finite() && secs > 0.0 {
        secs.floor() as u64
    } else {
        0
    };
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn capped_frame_size(src_w: u32, src_h: u32, max_side: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 || max_side == 0 {
        return (src_w.max(1), src_h.max(1));
    }
    let longest = src_w.max(src_h);
    if longest <= max_side {
        return (src_w, src_h);
    }
    let scale = max_side as f64 / longest as f64;
    let w = ((src_w as f64 * scale).round() as u32).clamp(1, max_side);
    let h = ((src_h as f64 * scale).round() as u32).clamp(1, max_side);
    (w, h)
}

fn fit_rect(bounds: Rect, src_w: f32, src_h: f32) -> Rect {
    if src_w <= 0.0 || src_h <= 0.0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return bounds;
    }
    let scale = (bounds.width() / src_w).min(bounds.height() / src_h);
    let size = Vec2::new((src_w * scale).max(1.0), (src_h * scale).max(1.0));
    Rect::from_center_size(bounds.center(), size)
}

fn bgra_to_rgba(src: &[u8], stride: usize, width: usize, height: usize, dst: &mut Vec<u8>) {
    dst.resize(width * height * 4, 0);
    for y in 0..height {
        let row_src = &src[y * stride..y * stride + width * 4];
        let row_dst = &mut dst[y * width * 4..(y + 1) * width * 4];
        for (px_src, px_dst) in row_src.chunks_exact(4).zip(row_dst.chunks_exact_mut(4)) {
            px_dst[0] = px_src[2];
            px_dst[1] = px_src[1];
            px_dst[2] = px_src[0];
            px_dst[3] = 255;
        }
    }
}

fn mf_source_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{stripped}")
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        raw.into_owned()
    }
}

fn error_message(code: u16, extended_hr: Option<i32>) -> String {
    let base = match code as i32 {
        x if x == MF_MEDIA_ENGINE_ERR_ABORTED.0 => "Playback aborted",
        x if x == MF_MEDIA_ENGINE_ERR_NETWORK.0 => "Could not read media file",
        x if x == MF_MEDIA_ENGINE_ERR_DECODE.0 => "Decode error (unsupported or corrupt stream)",
        x if x == MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED.0 => "Unsupported media format or codec",
        x if x == MF_MEDIA_ENGINE_ERR_ENCRYPTED.0 => "Encrypted media is not supported",
        _ => "Media playback error",
    };
    if let Some(hr) = extended_hr
        && hr < 0
    {
        format!("{base} (0x{:08X})", hr as u32)
    } else {
        base.to_string()
    }
}

// ---------------------------------------------------------------------------
// Drawing helpers
// ---------------------------------------------------------------------------

fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (255.0 * a.clamp(0.0, 1.0)) as u8)
}

fn icon_button(
    ui: &mut Ui,
    size: Vec2,
    enabled: bool,
    active: bool,
    theme: &AppTheme,
    draw: impl FnOnce(&egui::Painter, Rect, Color32),
) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let bg = if active {
        alpha(theme.accent, 0.2)
    } else if enabled && resp.is_pointer_button_down_on() {
        alpha(theme.accent, 0.14)
    } else if enabled && resp.hovered() {
        theme.bg_hover
    } else {
        Color32::TRANSPARENT
    };
    let fg = if !enabled {
        alpha(theme.fg_muted, 0.45)
    } else if active {
        theme.accent
    } else if resp.hovered() {
        theme.fg_primary
    } else {
        theme.fg_muted
    };
    let p = ui.painter();
    if bg != Color32::TRANSPARENT {
        p.rect_filled(rect, CornerRadius::same(5), bg);
    }
    if active {
        p.rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, alpha(theme.accent, 0.45)), StrokeKind::Inside);
    }
    draw(p, rect, fg);
    resp
}

fn draw_play_icon(p: &egui::Painter, c: Pos2, s: f32, col: Color32) {
    let h = s * 0.52;
    let w = s * 0.45;
    p.add(Shape::convex_polygon(
        vec![
            Pos2::new(c.x - w, c.y - h),
            Pos2::new(c.x + w, c.y),
            Pos2::new(c.x - w, c.y + h),
        ],
        col,
        Stroke::NONE,
    ));
}

fn draw_pause_icon(p: &egui::Painter, c: Pos2, s: f32, col: Color32) {
    let bar_w = s * 0.26;
    let bar_h = s * 0.92;
    let gap = s * 0.18;
    p.rect_filled(
        Rect::from_center_size(Pos2::new(c.x - gap - bar_w * 0.5, c.y), Vec2::new(bar_w, bar_h)),
        CornerRadius::same(1),
        col,
    );
    p.rect_filled(
        Rect::from_center_size(Pos2::new(c.x + gap + bar_w * 0.5, c.y), Vec2::new(bar_w, bar_h)),
        CornerRadius::same(1),
        col,
    );
}

fn draw_speaker_icon(p: &egui::Painter, c: Pos2, s: f32, muted: bool, col: Color32) {
    let body = Rect::from_min_max(
        Pos2::new(c.x - s * 0.46, c.y - s * 0.2),
        Pos2::new(c.x - s * 0.2, c.y + s * 0.2),
    );
    p.rect_filled(body, CornerRadius::same(1), col);
    p.add(Shape::convex_polygon(
        vec![
            Pos2::new(c.x - s * 0.22, c.y - s * 0.2),
            Pos2::new(c.x + s * 0.1, c.y - s * 0.44),
            Pos2::new(c.x + s * 0.1, c.y + s * 0.44),
            Pos2::new(c.x - s * 0.22, c.y + s * 0.2),
        ],
        col,
        Stroke::NONE,
    ));
    let stroke = Stroke::new(1.4, col);
    if muted {
        p.line_segment(
            [Pos2::new(c.x + s * 0.24, c.y - s * 0.22), Pos2::new(c.x + s * 0.5, c.y + s * 0.22)],
            stroke,
        );
        p.line_segment(
            [Pos2::new(c.x + s * 0.5, c.y - s * 0.22), Pos2::new(c.x + s * 0.24, c.y + s * 0.22)],
            stroke,
        );
    } else {
        p.line_segment(
            [Pos2::new(c.x + s * 0.28, c.y - s * 0.18), Pos2::new(c.x + s * 0.28, c.y + s * 0.18)],
            stroke,
        );
        p.line_segment(
            [Pos2::new(c.x + s * 0.46, c.y - s * 0.34), Pos2::new(c.x + s * 0.46, c.y + s * 0.34)],
            stroke,
        );
    }
}

fn draw_loop_icon(p: &egui::Painter, c: Pos2, s: f32, col: Color32) {
    let hw = s * 0.46;
    let hh = s * 0.28;
    let stroke = Stroke::new(1.4, col);
    // Top bar going right + arrowhead.
    let tl = Pos2::new(c.x - hw, c.y - hh);
    let tr = Pos2::new(c.x + hw, c.y - hh);
    p.line_segment([tl, tr], stroke);
    p.line_segment([Pos2::new(c.x - hw, c.y - hh), Pos2::new(c.x - hw, c.y + hh * 0.1)], stroke);
    p.line_segment([Pos2::new(tr.x - 3.0, tr.y - 3.0), tr], stroke);
    p.line_segment([Pos2::new(tr.x - 3.0, tr.y + 3.0), tr], stroke);
    // Bottom bar going left + arrowhead.
    let bl = Pos2::new(c.x - hw, c.y + hh);
    let br = Pos2::new(c.x + hw, c.y + hh);
    p.line_segment([br, bl], stroke);
    p.line_segment([Pos2::new(c.x + hw, c.y + hh), Pos2::new(c.x + hw, c.y - hh * 0.1)], stroke);
    p.line_segment([Pos2::new(bl.x + 3.0, bl.y - 3.0), bl], stroke);
    p.line_segment([Pos2::new(bl.x + 3.0, bl.y + 3.0), bl], stroke);
}

fn draw_music_note_icon(p: &egui::Painter, c: Pos2, s: f32, col: Color32) {
    let head_r = s * 0.145;
    let l_head = Pos2::new(c.x - s * 0.26, c.y + s * 0.28);
    let r_head = Pos2::new(c.x + s * 0.2, c.y + s * 0.2);
    let l_top = Pos2::new(l_head.x + head_r * 0.82, c.y - s * 0.24);
    let r_top = Pos2::new(r_head.x + head_r * 0.82, c.y - s * 0.34);

    p.circle_filled(l_head, head_r, col);
    p.circle_filled(r_head, head_r, col);
    let stem = Stroke::new((s * 0.085).max(1.8), col);
    p.line_segment([Pos2::new(l_top.x, l_head.y), l_top], stem);
    p.line_segment([Pos2::new(r_top.x, r_head.y), r_top], stem);
    let beam_h = (s * 0.14).max(3.0);
    p.add(Shape::convex_polygon(
        vec![
            l_top,
            r_top,
            Pos2::new(r_top.x, r_top.y + beam_h),
            Pos2::new(l_top.x, l_top.y + beam_h),
        ],
        col,
        Stroke::NONE,
    ));
}

fn draw_error_icon(p: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    p.circle_stroke(c, r, Stroke::new(1.8, col));
    p.line_segment(
        [Pos2::new(c.x, c.y - r * 0.48), Pos2::new(c.x, c.y + r * 0.14)],
        Stroke::new(2.2, col),
    );
    p.circle_filled(Pos2::new(c.x, c.y + r * 0.46), 1.8, col);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_time_handles_edges_and_hours() {
        assert_eq!(format_time(-3.0), "0:00");
        assert_eq!(format_time(f64::NAN), "0:00");
        assert_eq!(format_time(f64::INFINITY), "0:00");
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(5.9), "0:05");
        assert_eq!(format_time(83.2), "1:23");
        assert_eq!(format_time(3600.0), "1:00:00");
        assert_eq!(format_time(3723.8), "1:02:03");
    }

    #[test]
    fn capped_frame_size_keeps_aspect_and_caps_longest_side() {
        assert_eq!(capped_frame_size(1280, 720, 1920), (1280, 720));
        assert_eq!(capped_frame_size(3840, 2160, 1920), (1920, 1080));
        assert_eq!(capped_frame_size(2160, 3840, 1920), (1080, 1920));
        assert_eq!(capped_frame_size(0, 0, 1920), (1, 1));
    }

    #[test]
    fn fit_rect_letterboxes_inside_bounds() {
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 500.0));
        let r = fit_rect(bounds, 500.0, 500.0);
        assert!((r.width() - 500.0).abs() < 0.01);
        assert!((r.height() - 500.0).abs() < 0.01);
        assert!((r.center().x - 500.0).abs() < 0.01);
        let wide = fit_rect(bounds, 2000.0, 500.0);
        assert!((wide.width() - 1000.0).abs() < 0.01);
        assert!((wide.height() - 250.0).abs() < 0.01);
    }

    #[test]
    fn bgra_to_rgba_swaps_channels_and_sets_opaque_alpha() {
        // 2x1 image with stride 12 (4 bytes padding).
        let src = [
            10, 20, 30, 0, 100, 150, 200, 128, 99, 99, 99, 99,
        ];
        let mut dst = Vec::new();
        bgra_to_rgba(&src, 12, 2, 1, &mut dst);
        assert_eq!(dst, vec![30, 20, 10, 255, 200, 150, 100, 255]);
    }

    #[test]
    fn mf_source_path_strips_extended_prefix() {
        assert_eq!(mf_source_path(Path::new(r"\\?\C:\foo\bar.mp4")), r"C:\foo\bar.mp4");
        assert_eq!(mf_source_path(Path::new(r"\\?\UNC\srv\share\a.mp4")), r"\\srv\share\a.mp4");
        assert_eq!(mf_source_path(Path::new(r"C:\foo\bar.mp4")), r"C:\foo\bar.mp4");
    }

    #[test]
    fn error_message_formats_code_and_hresult() {
        let msg = error_message(MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED.0 as u16, Some(0xC00D36C4u32 as i32));
        assert!(msg.contains("Unsupported"), "got: {msg}");
        assert!(msg.contains("0xC00D36C4"), "got: {msg}");
    }

    fn write_test_wav(path: &Path) {
        let sample_rate: u32 = 8000;
        let num_samples: u32 = sample_rate; // 1 second
        let data_bytes: u32 = num_samples * 2;
        let riff_size: u32 = 36 + data_bytes;

        let mut buf = Vec::with_capacity((riff_size + 8) as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&riff_size.to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format
        buf.extend_from_slice(&1u16.to_le_bytes()); // mono
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
        buf.extend_from_slice(&2u16.to_le_bytes()); // block align
        buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..num_samples {
            let t = i as f32 / sample_rate as f32;
            let sample = ((t * 440.0 * std::f32::consts::TAU).sin() * 12000.0) as i16;
            buf.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, buf).expect("write test wav");
    }

    #[test]
    fn wav_metadata_loads_with_expected_duration() {
        let path = std::env::temp_dir().join(format!(
            "ams_media_test_{}_{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_test_wav(&path);

        let view = MediaView::new(path.clone(), Context::default());
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut loaded = false;
        let mut duration = 0.0;
        let mut error = None;
        let mut has_video = false;

        while Instant::now() < deadline {
            {
                let s = view.state.lock();
                loaded = s.loaded;
                duration = s.duration;
                error = s.error.clone();
                has_video = s.has_video;
            }
            if error.is_some() || (loaded && duration > 0.0) {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        let status = view.status();
        drop(view);
        // Give the worker a moment to close its file handle before removing the temp file.
        std::thread::sleep(Duration::from_millis(100));
        let _ = std::fs::remove_file(&path);

        // MF_E_CANNOT_CREATE_SINK: Windows has nowhere to play the sound, as on GitHub's runners.
        if error.as_deref().is_some_and(|e| e.contains("0xC00D36FA")) {
            eprintln!("skipped: this machine has no audio output");
            return;
        }
        assert!(error.is_none(), "unexpected media error: {error:?} (status: {status})");
        assert!(loaded, "timed out waiting for WAV metadata (status: {status})");
        assert!(!has_video, "WAV should be audio-only");
        assert!(
            (duration - 1.0).abs() < 0.15,
            "expected ~1.0s duration, got {duration}s (status: {status})"
        );
    }
}
