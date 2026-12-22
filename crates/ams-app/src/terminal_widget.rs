use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use ams_core::{CommandSpacing, SearchMatch, SessionHandle, SessionStatus, ThemeName};
use egui::text::LayoutJob;
use egui::{
    Color32, CornerRadius, FontId, Galley, Key, Modifiers, Pos2, Rect, Sense, Stroke, TextFormat,
    Vec2,
};

use crate::actions::AppAction;
use crate::home::icon_for_shell_type;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::split_pane::{PaneId, SplitDir};
use crate::theme::AppTheme;

mod highlight;
mod suggest;

#[derive(Clone, Copy)]
struct ScrollbarDrag {
    grab_dy: f32,
}

/// A lightweight copy of one terminal cell's visible data, taken under the PTY lock so the
/// lock can be released before glyph shaping and painting.
struct CellSnap {
    ch: char,
    fg: Color32,
    plain: bool,
    bg: Option<Color32>,
    flags: Flags,
    zw: Vec<char>,
}

/// Everything the renderer needs once the PTY lock has been dropped.
struct TermRender {
    term_mode: TermMode,
    display_offset: usize,
    cols: usize,
    rows: usize,
    history_size: usize,
    hovered_url: Option<(String, usize, usize, usize)>,
    show_cursor: bool,
    cursor_point: Point,
    cursor_shape: CursorShape,
    cursor_ch: char,
    cursor_zw: Vec<char>,
}

#[derive(Default)]
pub struct TerminalViewState {
    /// Text rows on screen last frame, by content: scrolling only lays out the new ones.
    cached_rows: HashMap<u64, Arc<Galley>>,
    output: highlight::OutputCache,
    /// Reusable per-frame cell snapshot (rows × cols), so we avoid reallocating each frame.
    snapshot: Vec<CellSnap>,
    cached_font_size: f32,
    /// Pixels per point and `fonts::atlas_generation`.
    cached_fonts: (f32, u64),
    cached_theme: Option<ThemeName>,
    cached_cols: usize,
    last_resize_dims: (u16, u16),
    last_resize_at: Option<Instant>,
    selecting: bool,
    last_click_at: Option<Instant>,
    click_streak: u8,
    scrollbar_drag: Option<ScrollbarDrag>,
    copied_flash_at: Option<Instant>,
    /// Gliding cursor: where it is drawn now, where it should be, and animation clocks.
    cursor_pos: Option<Pos2>,
    cursor_target: Pos2,
    last_cursor_move: Option<Instant>,
    /// The cursor only glides and pulses after a key press: following a program's output would
    /// keep the whole window painting at full speed.
    typed_at: Option<Instant>,
    last_cursor_anim: Option<Instant>,
    /// Keyboard selection in progress (Shift/Ctrl+Shift+arrows): fixed end and moving end.
    kb_sel: Option<(Point, Point)>,
    /// Where each row is drawn, and what that was worked out for.
    row_slots: Vec<i32>,
    typed_line: suggest::TypedLine,
    row_slots_for: Option<(u64, usize, usize, usize, CommandSpacing)>,
}

/// What a row holds, to know where to leave space.
#[derive(Clone, Copy, Default)]
struct RowInfo {
    prompt: bool,
    blank: bool,
    /// The line goes on in the next row.
    wraps: bool,
    /// More of a command typed in several lines (`>` or `>>`).
    continuation: bool,
}

/// The line of the pane where each row is drawn, with blank ones left around commands. `last`
/// is the last row in use, which always stays in view: when all don't fit, the first ones go
/// off the top. At most `room` of them, the lines that can still be scrolled back; past that,
/// the oldest commands give up their space.
fn row_slots(rows: &[RowInfo], last: usize, room: usize, spacing: CommandSpacing) -> Vec<i32> {
    let mut gap = vec![false; rows.len()];
    let mut in_command = false;
    for r in 0..rows.len().min(last + 1) {
        if r > 0 && !rows[r].blank && !rows[r - 1].blank {
            let after_command = in_command && !rows[r - 1].wraps && !rows[r].continuation;
            gap[r] = rows[r].prompt || (after_command && spacing == CommandSpacing::AroundCommands);
        }
        in_command = rows[r].prompt || (in_command && r > 0 && (rows[r - 1].wraps || rows[r].continuation));
    }
    let total = gap.iter().filter(|g| **g).count();
    let over = (last + 1 + total).saturating_sub(rows.len());
    let mut dropped = over.saturating_sub(room);
    let mut slot = -(over.min(room) as i32);
    gap.into_iter()
        .map(|g| {
            if g && dropped > 0 {
                dropped -= 1;
            } else if g {
                slot += 1;
            }
            slot += 1;
            slot - 1
        })
        .collect()
}

fn row_info(row: &alacritty_terminal::grid::Row<alacritty_terminal::term::cell::Cell>, cols: usize) -> RowInfo {
    let text: String = (0..cols).map(|c| row[Column(c)].c).collect();
    let text = text.trim();
    RowInfo {
        prompt: ams_core::terminal::is_prompt_line(text),
        blank: text.is_empty(),
        wraps: row[Column(cols - 1)].flags.contains(Flags::WRAPLINE),
        continuation: text == ">" || text == ">>" || text.starts_with("> ") || text.starts_with(">> "),
    }
}

pub struct TerminalPaneOpts<'a> {
    pub pane_id: PaneId,
    pub is_split: bool,
    pub can_close: bool,
    pub font_size: f32,
    pub is_focused: bool,
    pub multi_exec_active: bool,
    pub search_matches: &'a [SearchMatch],
    pub active_search_idx: Option<usize>,
    pub copy_on_select: bool,
    pub right_click_paste: bool,
    pub output_settings: Option<&'a ams_core::AppSettings>,
    pub allow_keyboard_capture: bool,
    pub cursor_style: ams_core::CursorStyle,
    pub cursor_smooth: bool,
    pub command_spacing: CommandSpacing,
    /// Commands to suggest from, unless it is off, and whether Tab takes the suggestion.
    pub history: Option<&'a ams_core::CommandHistory>,
    pub suggest_with_tab: bool,
    /// The session's output is being recorded to a file.
    pub recording: bool,
    /// Reconnect / restart request is currently running in the background.
    pub reconnecting: bool,
    /// Countdown (seconds) until the next automatic SSH reconnect try, if scheduled.
    pub auto_reconnect_in_secs: Option<u64>,
    /// The tile is mid-animation: keep the PTY size until it settles.
    pub defer_resize: bool,
    /// The only tile of its tab: the header would just repeat the tab, so it is left out.
    pub solo: bool,
    /// Broadcast is on but this pane was left out of it.
    pub broadcast_skip: bool,
    /// The workspace has other tiles, so this one can be maximized.
    pub can_zoom: bool,
    /// This pane is currently maximized over the workspace.
    pub zoomed: bool,
}

#[derive(Default)]
pub struct TerminalWidgetResult {
    pub clicked: bool,
    pub resized_to: Option<(u16, u16)>,
    pub bytes_to_send: Vec<u8>,
    pub copied_text: Option<String>,
    pub paste_requested: bool,
    pub open_url: Option<String>,
    pub tile_grabbed: bool,
    /// A command the user entered, to suggest it from now on.
    pub command_entered: Option<String>,
}

pub fn render_terminal_pane(
    ui: &mut egui::Ui,
    rect: Rect,
    atlas: &PixelIconAtlas,
    session: &Arc<SessionHandle>,
    view_state: &mut TerminalViewState,
    theme: &AppTheme,
    opts: TerminalPaneOpts<'_>,
    actions: &mut Vec<AppAction>,
) -> TerminalWidgetResult {
    let mut result = TerminalWidgetResult::default();

    // ---- "Screen" island: elevated floating card -------------------------
    let radius = CornerRadius::same(16);
    ui.painter().add(
        egui::Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(if theme.is_dark_ui { 165 } else { 52 }),
        }
        .as_shape(rect, radius),
    );
    let painter = ui.painter_at(rect);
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
    let broadcasting = opts.multi_exec_active && !opts.broadcast_skip;
    let border_color = if broadcasting {
        theme.status_warn
    } else if opts.is_focused && opts.is_split {
        // Focus cue for the pane that receives typing. Kept faint: with pale
        // accents (Mono Ice) a stronger ring read as a stray white outline.
        theme.accent.gamma_multiply(0.30)
    } else {
        theme.border
    };
    let stroke_w = if broadcasting { 2.0 } else { 1.0 };
    painter.rect_stroke(
        rect.shrink(stroke_w * 0.5),
        radius,
        Stroke::new(stroke_w, border_color),
        egui::StrokeKind::Inside,
    );

    // Slim header: status LED · shell · title ........ size (· pane controls)
    let mut term_rect = rect;
    if rect.height() > 64.0 && !(opts.solo && !opts.recording) {
        let header_h = 34.0;
        let header_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header_h));
        painter.line_segment(
            [
                Pos2::new(header_rect.left() + 1.0, header_rect.bottom()),
                Pos2::new(header_rect.right() - 1.0, header_rect.bottom()),
            ],
            Stroke::new(1.0, theme.border.gamma_multiply(0.7)),
        );

        let btn_y = header_rect.min.y + (header_h - 20.0) * 0.5;
        let show_hdr_btns = opts.is_split || opts.zoomed || ui.rect_contains_pointer(header_rect);
        let (close_rect, split_v_rect, split_h_rect, controls_left);
        let mut zoom_rect = Rect::NOTHING;
        // At rest the pane controls fold into one `⋯` button; pointing at it (or at
        // the strip while it is open) shows them all at once, with no delay.
        let n_btns = 2 + usize::from(opts.can_close) + usize::from(opts.can_zoom || opts.zoomed);
        let strip = Rect::from_min_max(
            Pos2::new(header_rect.max.x - 8.0 - n_btns as f32 * 22.0 - 4.0, header_rect.min.y),
            Pos2::new(header_rect.max.x, header_rect.max.y),
        );
        let dots_rect = Rect::from_min_size(Pos2::new(header_rect.max.x - 8.0 - 20.0, btn_y), Vec2::splat(20.0));
        let open_key = ui.make_persistent_id(("ams_term_hdr_open", opts.pane_id));
        let was_open = ui.data(|d| d.get_temp::<bool>(open_key).unwrap_or(false));
        let expanded = show_hdr_btns
            && ui.rect_contains_pointer(if was_open { strip } else { dots_rect.expand(4.0) });
        ui.data_mut(|d| d.insert_temp(open_key, expanded));
        // Unfolds quickly (fan-out from the dots + fade), folds a bit slower.
        let unfold = {
            let id = open_key.with("anim");
            let target = if expanded { 1.0 } else { 0.0 };
            let t = ui.ctx().animate_value_with_time(id, target, if expanded { 0.11 } else { 0.16 });
            1.0 - (1.0 - t).powi(3)
        };
        let mut btn_rects: Vec<Rect> = Vec::new(); // right to left: close?, split v, split h, zoom?
        {
            let mut right_edge = header_rect.max.x - 8.0;
            for _ in 0..n_btns {
                btn_rects.push(Rect::from_min_size(Pos2::new(right_edge - 20.0, btn_y), Vec2::splat(20.0)));
                right_edge -= 22.0;
            }
        }
        let full_left = btn_rects.last().map(|r| r.min.x).unwrap_or(dots_rect.min.x);
        let place = |r: Rect| -> Rect {
            // Each button slides out from the dots' spot.
            r.translate(Vec2::new((dots_rect.min.x - r.min.x) * (1.0 - unfold), 0.0))
        };
        if show_hdr_btns && unfold > 0.01 {
            let mut it = btn_rects.iter().copied().map(place);
            close_rect = if opts.can_close { it.next().unwrap_or(Rect::NOTHING) } else { Rect::NOTHING };
            split_v_rect = it.next().unwrap_or(Rect::NOTHING);
            split_h_rect = it.next().unwrap_or(Rect::NOTHING);
            if opts.can_zoom || opts.zoomed {
                zoom_rect = it.next().unwrap_or(Rect::NOTHING);
            }
            controls_left = dots_rect.min.x + (full_left - dots_rect.min.x) * unfold - 6.0;
        } else if show_hdr_btns {
            close_rect = Rect::NOTHING;
            split_v_rect = Rect::NOTHING;
            split_h_rect = Rect::NOTHING;
            controls_left = dots_rect.min.x - 6.0;
        } else {
            close_rect = Rect::NOTHING;
            split_v_rect = Rect::NOTHING;
            split_h_rect = Rect::NOTHING;
            controls_left = header_rect.max.x - 16.0;
        }
        if show_hdr_btns && unfold < 0.99 {
            let a = 1.0 - unfold;
            let dot_col = theme.fg_muted.gamma_multiply(if opts.is_focused { 0.9 } else { 0.6 } * a);
            for i in -1..=1 {
                painter.circle_filled(
                    Pos2::new(dots_rect.center().x + i as f32 * 4.5, dots_rect.center().y),
                    1.4,
                    dot_col,
                );
            }
        }

        let mid_y = header_rect.center().y;
        let mut cursor_x = header_rect.min.x + 16.0;

        // Status LED with soft halo.
        let status_color = match session.status() {
            SessionStatus::Connected => theme.status_ok,
            SessionStatus::Connecting => theme.status_warn,
            SessionStatus::Exited(_) | SessionStatus::Error(_) => theme.status_err,
        };
        let led = Pos2::new(cursor_x + 3.0, mid_y);
        painter.circle_filled(led, 5.0, status_color.gamma_multiply(0.18));
        painter.circle_filled(led, 2.8, status_color);
        cursor_x += 6.0 + 9.0;

        atlas.paint_colored(
            &painter,
            icon_for_shell_type(&session.shell_type),
            Rect::from_min_size(Pos2::new(cursor_x, mid_y - 7.5), Vec2::splat(15.0)),
            if opts.is_focused {
                theme.fg_muted
            } else {
                theme.fg_muted.gamma_multiply(0.7)
            },
        );
        cursor_x += 15.0 + 7.0;

        let ai_recent = session.is_ai_active_recently();
        let spark_space = if ai_recent { 4.0 + 12.0 } else { 0.0 };
        let pill_col = if opts.broadcast_skip { theme.fg_muted } else { theme.status_warn };
        // Broadcast state: a small icon chip; its label only while the header is pointed at.
        let bcast_label = ui.rect_contains_pointer(header_rect);
        let bcast_galley = (opts.multi_exec_active && bcast_label).then(|| {
            ui.painter().layout_no_wrap(
                if opts.broadcast_skip { "SKIPPED" } else { "BROADCAST" }.to_string(),
                FontId::proportional(9.5),
                pill_col,
            )
        });
        let bcast_w = match &bcast_galley {
            Some(g) => g.size().x + 12.0 + 16.0,
            None if opts.multi_exec_active => 22.0,
            None => 0.0,
        };
        let bcast_space = if bcast_w > 0.0 { bcast_w + 6.0 } else { 0.0 };
        let right_limit = (controls_left - bcast_space).max(cursor_x);
        let max_title_w = (right_limit - cursor_x - spark_space).max(0.0);
        let title_font = FontId::proportional(12.0);
        let title_color = if opts.is_focused {
            theme.fg_primary
        } else {
            theme.fg_muted
        };
        if max_title_w > 1.0 {
            let short =
                crate::app::shorten_windows_title(&session.display_title(), &session.base_title());
            let title = elide_text(ui, &short, &title_font, max_title_w);
            let title_galley =
                ui.fonts_mut(|f| f.layout_no_wrap(title, title_font, title_color));
            let title_w = title_galley.size().x.min(max_title_w);
            painter.galley_with_override_text_color(
                Pos2::new(cursor_x, mid_y - title_galley.size().y * 0.5),
                title_galley,
                title_color,
            );
            cursor_x += title_w;
        }
        if ai_recent {
            let spark_x = cursor_x + 6.0;
            if spark_x + 12.0 <= right_limit {
                atlas.paint_colored(
                    &painter,
                    PixelIcon::AiSpark,
                    Rect::from_min_size(Pos2::new(spark_x, mid_y - 6.0), Vec2::splat(12.0)),
                    theme.accent,
                );
            }
        }
        if opts.multi_exec_active {
            let pill_rect = Rect::from_min_size(
                Pos2::new(controls_left - bcast_w, mid_y - 9.0),
                Vec2::new(bcast_w, 18.0),
            );
            // Click the pill to leave this pane out of (or back into) the broadcast.
            let pill_resp = ui
                .interact(
                    pill_rect,
                    ui.make_persistent_id(("ams_term_bcast_pill", &session.id)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(if opts.broadcast_skip {
                    "This pane ignores broadcast typing — click to include it"
                } else {
                    "Typing goes to every pane — click to leave this one out"
                });
            let hov = if pill_resp.hovered() { 0.28 } else { 0.18 };
            painter.rect_filled(pill_rect, CornerRadius::same(5), pill_col.gamma_multiply(hov));
            painter.rect_stroke(
                pill_rect,
                CornerRadius::same(5),
                Stroke::new(1.0, pill_col.gamma_multiply(0.75)),
                egui::StrokeKind::Inside,
            );
            let icon_rect = Rect::from_min_size(
                Pos2::new(pill_rect.left() + 5.0, pill_rect.center().y - 6.0),
                Vec2::splat(12.0),
            );
            atlas.paint_colored(&painter, PixelIcon::MultiExec, icon_rect, pill_col);
            if opts.broadcast_skip {
                painter.line_segment(
                    [icon_rect.left_bottom(), icon_rect.right_top()],
                    Stroke::new(1.4, pill_col),
                );
            }
            if let Some(galley) = bcast_galley {
                painter.galley(
                    Pos2::new(icon_rect.right() + 5.0, pill_rect.center().y - galley.size().y * 0.5),
                    galley,
                    pill_col,
                );
            }
            if pill_resp.clicked() {
                actions.push(AppAction::ToggleBroadcastPane(session.id.clone()));
            }
        }

        if show_hdr_btns && unfold > 0.01 {
            let prev_opacity = ui.opacity();
            ui.set_opacity(prev_opacity * unfold);
            if opts.can_close {
                let close_id = ui.make_persistent_id(("ams_term_hdr_close", &session.id));
                if pane_header_icon_btn(
                    ui, close_id, close_rect, atlas, PixelIcon::Close, "Close pane", theme,
                )
                .clicked()
                {
                    actions.push(AppAction::ClosePane(opts.pane_id));
                }
            }
            if zoom_rect.is_positive() {
                let zoom_id = ui.make_persistent_id(("ams_term_hdr_zoom", &session.id));
                if pane_header_icon_btn(
                    ui,
                    zoom_id,
                    zoom_rect,
                    atlas,
                    PixelIcon::SplitSingle,
                    if opts.zoomed { "Restore layout · Ctrl+Shift+M" } else { "Maximize pane · Ctrl+Shift+M" },
                    theme,
                )
                .clicked()
                {
                    actions.push(AppAction::ToggleZoomTile(Some(crate::tiling::TileKind::Terminal(opts.pane_id))));
                }
            }
            let split_v_id = ui.make_persistent_id(("ams_term_hdr_split_v", &session.id));
            let split_h_id = ui.make_persistent_id(("ams_term_hdr_split_h", &session.id));
            if pane_header_icon_btn(
                ui, split_v_id, split_v_rect, atlas, PixelIcon::SplitV, "Split Down", theme,
            )
            .clicked()
            {
                actions.push(AppAction::SplitActivePane(SplitDir::Vertical));
            }
            if pane_header_icon_btn(
                ui, split_h_id, split_h_rect, atlas, PixelIcon::SplitH, "Split Right", theme,
            )
            .clicked()
            {
                actions.push(AppAction::SplitActivePane(SplitDir::Horizontal));
            }
            ui.set_opacity(prev_opacity);
        }

        // Tile grab handle across the header title area (same grip affordance as Sessions/Files).
        let grab_rect = Rect::from_min_max(
            header_rect.min,
            Pos2::new(controls_left.max(header_rect.left()), header_rect.max.y),
        );
        let grab_resp = ui.interact(
            grab_rect,
            ui.make_persistent_id(("ams_term_tile_grab", opts.pane_id)),
            Sense::click_and_drag(),
        );
        let grip = Rect::from_center_size(
            Pos2::new(header_rect.center().x, header_rect.top() + 5.0),
            Vec2::new(30.0, 4.0),
        );
        let grip_alpha = if grab_resp.hovered() || grab_resp.dragged() {
            0.55
        } else {
            0.16
        };
        painter.rect_filled(
            grip,
            CornerRadius::same(2),
            theme.fg_muted.gamma_multiply(grip_alpha),
        );
        if grab_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if grab_resp.clicked() {
            result.clicked = true;
        }
        if grab_resp.dragged() && ui.input(|i| i.pointer.is_decidedly_dragging()) {
            result.tile_grabbed = true;
        }

        term_rect = Rect::from_min_max(Pos2::new(rect.min.x, rect.min.y + header_h), rect.max);
    }

    let pad = if opts.is_split {
        Vec2::new(10.0, 8.0)
    } else {
        Vec2::new(16.0, 12.0)
    };
    let (has_history, alt_screen) = {
        let term = session.terminal.term.lock();
        (
            term.grid().history_size() > 0,
            term.mode().contains(TermMode::ALT_SCREEN),
        )
    };
    let show_scrollbar = has_history && !alt_screen;
    let scrollbar_zone_w = 10.0;
    let inner = if show_scrollbar {
        Rect::from_min_max(
            Pos2::new(term_rect.min.x + pad.x, term_rect.min.y + pad.y),
            Pos2::new(
                term_rect.max.x - pad.x - scrollbar_zone_w,
                term_rect.max.y - pad.y,
            ),
        )
    } else {
        term_rect.shrink2(pad)
    };
    if inner.width() <= 16.0 || inner.height() <= 16.0 {
        return result;
    }

    let font_id = FontId::monospace(opts.font_size);
    let (cell_w, cell_h) = ui.fonts_mut(|f| {
        let w = f.glyph_width(&font_id, 'M').max(4.0);
        let h = f.row_height(&font_id).max(8.0);
        (w, h)
    });

    let target_cols = ((inner.width() / cell_w).floor() as usize).clamp(10, 500) as u16;
    let target_rows = ((inner.height() / cell_h).floor() as usize).clamp(4, 200) as u16;

    let cur_dims = session.terminal.dimensions();
    // A connecting tab has no transport yet. Resizing only the grid now would leave
    // the remote PTY at its initial size after authentication.
    if (target_cols, target_rows) != cur_dims && !opts.defer_resize && !matches!(session.status(), SessionStatus::Connecting) {
        let should_resize = view_state.last_resize_dims != (target_cols, target_rows)
            || view_state
                .last_resize_at
                .is_none_or(|t| t.elapsed().as_millis() >= 60);
        if should_resize {
            view_state.last_resize_dims = (target_cols, target_rows);
            view_state.last_resize_at = Some(Instant::now());
            result.resized_to = Some((target_cols, target_rows));
        }
    }

    let pane_id = ui.make_persistent_id(("ams_term_pane", &session.id));
    let response = ui.interact(inner, pane_id, Sense::click_and_drag());
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }

    if response.clicked() || response.drag_started() || response.secondary_clicked() {
        result.clicked = true;
        if opts.allow_keyboard_capture {
            ui.memory_mut(|m| m.request_focus(pane_id));
        }
    }

    let capture_keys =
        opts.is_focused && opts.allow_keyboard_capture && !ui.ctx().text_edit_focused();

    for clip in session.terminal.take_clipboard_requests() {
        result.copied_text = Some(clip);
    }

    let mut line_highlights: HashMap<i32, Vec<(usize, usize, bool)>> = HashMap::new();
    for (idx, m) in opts.search_matches.iter().enumerate() {
        let is_active = opts.active_search_idx == Some(idx);
        line_highlights
            .entry(m.grid_line)
            .or_default()
            .push((m.col_start, m.col_end, is_active));
    }

    let shift_held = ui.input(|i| i.modifiers.shift);
    let show_context_menu = !opts.right_click_paste || shift_held;

    if show_context_menu {
        response.context_menu(|ui| {
            use crate::menu;
            ui.set_min_width(230.0);
            if menu::item(ui, "Copy", None, theme) {
                let term = session.terminal.term.lock();
                if let Some(txt) = term.selection_to_string()
                    && !txt.is_empty()
                {
                    result.copied_text = Some(txt);
                }
                ui.close();
            }
            if menu::item(ui, "Paste", None, theme) {
                result.paste_requested = true;
                ui.close();
            }
            menu::divider(ui, theme);
            if menu::item(ui, "Find in terminal", Some("Ctrl+F"), theme) {
                actions.push(AppAction::OpenSearchOverlay);
                ui.close();
            }
            if menu::item(ui, "Clear screen", None, theme) {
                actions.push(AppAction::ClearTerminal(session.id.clone()));
                ui.close();
            }
            menu::divider(ui, theme);
            if menu::item(ui, "Split right", Some("Ctrl+Shift+D"), theme) {
                actions.push(AppAction::SplitActivePane(SplitDir::Horizontal));
                ui.close();
            }
            if menu::item(ui, "Split down", Some("Ctrl+Shift+E"), theme) {
                actions.push(AppAction::SplitActivePane(SplitDir::Vertical));
                ui.close();
            }
            if opts.is_split && menu::item(ui, "Move to a new tab", None, theme) {
                actions.push(AppAction::PaneToNewTab(opts.pane_id));
                ui.close();
            }
            if opts.is_split && menu::check(ui, "Broadcast typing to all panes", opts.multi_exec_active, theme) {
                actions.push(AppAction::ToggleMultiExec);
                ui.close();
            }
            menu::divider(ui, theme);
            if menu::item(ui, "Save output to a file…", None, theme) {
                actions.push(AppAction::ExportTerminalLog(session.id.clone()));
                ui.close();
            }
            if menu::check(ui, "Record to a file as it runs", opts.recording, theme) {
                actions.push(AppAction::ToggleSessionLog(session.id.clone()));
                ui.close();
            }
        });
    }

    let generation = session.terminal.dirty_generation();
    let render = {
        let mut term = session.terminal.term.lock();
        let grid = term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let display_offset = grid.display_offset();
        let history_size = grid.history_size();
        let mode = *term.mode();

        let pointer_pos = ui.input(|i| i.pointer.interact_pos());
        let mods = ui.input(|i| i.modifiers);

        // Programs that draw the whole screen keep their rows where they put them.
        let spacing = if mode.intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE) { CommandSpacing::Off } else { opts.command_spacing };
        let slots_for = Some((generation, display_offset, cols, rows, spacing));
        if view_state.row_slots_for != slots_for {
            view_state.row_slots_for = slots_for;
            view_state.row_slots = if spacing == CommandSpacing::Off {
                (0..rows as i32).collect()
            } else {
                let info: Vec<RowInfo> = (0..rows).map(|r| row_info(&grid[Line(r as i32 - display_offset as i32)], cols)).collect();
                let cursor = (grid.cursor.point.line.0 + display_offset as i32).clamp(0, rows as i32 - 1) as usize;
                let last = info.iter().rposition(|r| !r.blank).unwrap_or(0).max(cursor);
                row_slots(&info, last, history_size - display_offset, spacing)
            };
        }
        let row_slots = &view_state.row_slots;

        let pos_to_cell = |pos: Pos2| -> (usize, usize, Side) {
            let rel_x = (pos.x - inner.min.x).max(0.0);
            let rel_y = (pos.y - inner.min.y).max(0.0);
            let col = ((rel_x / cell_w).floor() as usize).min(cols.saturating_sub(1));
            let slot = (rel_y / cell_h).floor() as i32;
            // A blank line belongs to the row above it.
            let row = row_slots.partition_point(|s| *s <= slot).saturating_sub(1).min(rows.saturating_sub(1));
            let side = if (rel_x - col as f32 * cell_w) > cell_w * 0.5 {
                Side::Right
            } else {
                Side::Left
            };
            (col, row, side)
        };

        let ctrl_held = mods.ctrl || mods.command;
        let hovered_url = if ctrl_held
            && !response.dragged()
            && let Some(pos) = pointer_pos
            && inner.contains(pos)
        {
            let (col, row, _) = pos_to_cell(pos);
            let grid_line = Line(row as i32 - display_offset as i32);
            extract_url_span_at(&term, grid_line, col, cols)
                .map(|(url, col_start, col_end)| (url, col_start, col_end, row))
        } else {
            None
        };

        if response.clicked() && ctrl_held
            && let Some(pos) = pointer_pos
        {
            let (col, row, _) = pos_to_cell(pos);
            let grid_line = Line(row as i32 - display_offset as i32);
            if let Some((url, _, _)) = extract_url_span_at(&term, grid_line, col, cols) {
                result.open_url = Some(url);
            }
        }

        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(pos) = pointer_pos
        {
            let (col, row, side) = pos_to_cell(pos);
            let pt = alacritty_terminal::term::viewport_to_point(
                display_offset,
                Point::new(row, Column(col)),
            );
            let now = Instant::now();
            if view_state
                .last_click_at
                .is_some_and(|t| now.duration_since(t).as_millis() < 400)
            {
                view_state.click_streak = (view_state.click_streak + 1).min(3);
            } else {
                view_state.click_streak = 1;
            }
            view_state.last_click_at = Some(now);

            let sel_ty = match view_state.click_streak {
                2 => SelectionType::Semantic,
                3 => SelectionType::Lines,
                _ if mods.alt => SelectionType::Block,
                _ => SelectionType::Simple,
            };
            term.selection = Some(Selection::new(sel_ty, pt, side));
            view_state.selecting = true;
            view_state.kb_sel = None;
        }

        if view_state.selecting && response.dragged_by(egui::PointerButton::Primary)
            && let Some(pos) = pointer_pos
        {
            let (col, row, side) = pos_to_cell(pos);
            let pt = alacritty_terminal::term::viewport_to_point(
                display_offset,
                Point::new(row, Column(col)),
            );
            if let Some(sel) = term.selection.as_mut() {
                sel.update(pt, side);
            }
        }

        if view_state.selecting && response.drag_stopped() {
            view_state.selecting = false;
            if opts.copy_on_select
                && let Some(txt) = term.selection_to_string()
                && !txt.is_empty()
            {
                result.copied_text = Some(txt);
            }
        }

        if response.clicked_by(egui::PointerButton::Primary) && !ctrl_held && !view_state.selecting
        {
            let now = Instant::now();
            if view_state
                .last_click_at
                .is_some_and(|t| now.duration_since(t).as_millis() < 400)
            {
                view_state.click_streak = (view_state.click_streak + 1).min(3);
            } else {
                view_state.click_streak = 1;
            }
            view_state.last_click_at = Some(now);

            if view_state.click_streak >= 2
                && let Some(pos) = pointer_pos
            {
                let (col, row, side) = pos_to_cell(pos);
                let pt = alacritty_terminal::term::viewport_to_point(
                    display_offset,
                    Point::new(row, Column(col)),
                );
                let ty = if view_state.click_streak == 2 {
                    SelectionType::Semantic
                } else {
                    SelectionType::Lines
                };
                term.selection = Some(Selection::new(ty, pt, side));
                if opts.copy_on_select
                    && let Some(txt) = term.selection_to_string()
                    && !txt.is_empty()
                {
                    result.copied_text = Some(txt);
                }
            } else {
                term.selection = None;
                // Click on the line you're typing on: move the text cursor there, like an editor.
                if opts.is_focused
                    && display_offset == 0
                    && !term.mode().intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE)
                    && let Some(pos) = pointer_pos
                {
                    let (col, row, side) = pos_to_cell(pos);
                    let cur = term.grid().cursor.point;
                    if row as i32 == cur.line.0 {
                        let target = col + usize::from(side == Side::Right);
                        let from = cur.column.0;
                        if target != from {
                            let app = term.mode().contains(TermMode::APP_CURSOR);
                            let seq: &[u8] = match (target > from, app) {
                                (true, true) => b"\x1bOC",
                                (true, false) => b"\x1b[C",
                                (false, true) => b"\x1bOD",
                                (false, false) => b"\x1b[D",
                            };
                            for _ in 0..target.abs_diff(from).min(cols) {
                                result.bytes_to_send.extend_from_slice(seq);
                            }
                        }
                    }
                }
            }
        }

        if !show_context_menu && response.secondary_clicked() {
            if let Some(txt) = term.selection_to_string()
                && !txt.is_empty()
            {
                result.copied_text = Some(txt);
                term.selection = None;
            } else if opts.right_click_paste {
                result.paste_requested = true;
            }
        }

        let content = term.renderable_content();
        let selection = content.selection;
        let cursor = content.cursor;
        let show_cursor = mode.contains(TermMode::SHOW_CURSOR);

        // Copy every visible cell into a reusable buffer so the PTY lock can be dropped now,
        // before any glyph shaping or painting.
        let grid = term.grid();
        let snapshot = &mut view_state.snapshot;
        snapshot.clear();
        snapshot.reserve(rows * cols);
        for vis_row in 0..rows {
            let line_i32 = vis_row as i32 - display_offset as i32;
            let grid_line = Line(line_i32);
            let row = &grid[grid_line];

            // Wide-char-aware search-highlight column ranges for this row.
            let row_hls: Vec<(usize, usize, bool)> = match line_highlights.get(&line_i32) {
                Some(hls) => {
                    let cell_info: Vec<(bool, usize)> = (0..cols)
                        .map(|c| {
                            let cell = &row[Column(c)];
                            let is_spacer = cell
                                .flags
                                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
                            let nchars = if is_spacer {
                                0
                            } else {
                                1 + cell.zerowidth().map(|z| z.len()).unwrap_or(0)
                            };
                            (is_spacer, nchars)
                        })
                        .collect();
                    hls.iter()
                        .filter_map(|&(s, e, active)| {
                            map_char_range_to_columns(&cell_info, s, e)
                                .map(|(cs, ce)| (cs, ce, active))
                        })
                        .collect()
                }
                None => Vec::new(),
            };

            for c in 0..cols {
                let cell = &row[Column(c)];
                let (fg_c, mut bg_opt) = theme.resolve_cell_colors(cell.fg, cell.bg, cell.flags);
                let pt = Point::new(grid_line, Column(c));
                if let Some(sel) = selection
                    && sel.contains(pt)
                {
                    bg_opt = Some(theme.selection_bg);
                }
                for &(cs, ce, active_hit) in &row_hls {
                    if c >= cs && c < ce {
                        bg_opt = Some(if active_hit {
                            theme.status_warn.gamma_multiply(0.7)
                        } else {
                            theme.accent.gamma_multiply(0.35)
                        });
                    }
                }
                let is_spacer = cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
                let ch = if is_spacer { ' ' } else { cell.c };
                let zw = if is_spacer {
                    Vec::new()
                } else {
                    cell.zerowidth().map(|z| z.to_vec()).unwrap_or_default()
                };
                let plain = opts.output_settings.is_some() && cell.fg == Color::Named(NamedColor::Foreground)
                    && cell.bg == Color::Named(NamedColor::Background)
                    && !cell.flags.intersects(Flags::INVERSE | Flags::DIM | Flags::HIDDEN);
                snapshot.push(CellSnap { ch, fg: fg_c, plain, bg: bg_opt, flags: cell.flags, zw });
            }
        }

        // Cursor cell data (including zerowidth, so ZWJ emojis and accents render correctly).
        let (cursor_ch, cursor_zw) = if cursor.point.line.0 >= 0
            && (cursor.point.line.0 as usize) < rows
            && cursor.point.column.0 < cols
        {
            let cursor_cell = &grid[cursor.point];
            if cursor_cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                (' ', Vec::new())
            } else {
                (
                    cursor_cell.c,
                    cursor_cell.zerowidth().map(|z| z.to_vec()).unwrap_or_default(),
                )
            }
        } else {
            (' ', Vec::new())
        };

        TermRender {
            term_mode: mode,
            display_offset,
            cols,
            rows,
            history_size,
            hovered_url,
            show_cursor,
            cursor_point: cursor.point,
            cursor_shape: cursor.shape,
            cursor_ch,
            cursor_zw,
        }
    }; // PTY lock released.

    let TermRender {
        term_mode,
        display_offset,
        cols,
        rows,
        history_size,
        hovered_url,
        show_cursor,
        cursor_point,
        cursor_shape,
        cursor_ch,
        cursor_zw,
    } = render;

    // Row cache: invalidate on font/theme/column change, and when the glyphs' place in the font
    // texture may have moved (display scale, or egui starting a full texture again).
    let fonts_now = (ui.ctx().pixels_per_point(), crate::fonts::atlas_generation(ui.ctx()));
    let fonts_moved = view_state.cached_fonts != fonts_now;
    view_state.cached_fonts = fonts_now;
    if (view_state.cached_font_size - opts.font_size).abs() > f32::EPSILON
        || view_state.cached_theme != Some(theme.kind)
        || view_state.cached_cols != cols
        || fonts_moved
    {
        view_state.cached_rows.clear();
        view_state.cached_font_size = opts.font_size;
        view_state.cached_theme = Some(theme.kind);
        view_state.cached_cols = cols;
    }

    // ── Row hashing, glyph layout and painting (no PTY lock held). ──
    if let Some(settings) = opts.output_settings.filter(|_| !term_mode.intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE)) {
        view_state.output.apply(&mut view_state.snapshot, cols, settings, theme, generation, display_offset, || {
            highlight::history_context(session, display_offset)
        });
    } else {
        view_state.output = Default::default();
    }
    let mut rows_now: HashMap<u64, Arc<Galley>> = HashMap::with_capacity(rows);
    for vis_row in 0..rows {
        let slice = &view_state.snapshot[vis_row * cols..(vis_row + 1) * cols];

        let mut hash: u64 = 0;
        let mut mix = |v: u64| hash = (hash.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
        let mut has_non_space = false;
        let mut has_decor = false;
        for cell in slice.iter() {
            // Character, colour and flags fit in one word without overlapping.
            let rgb = u64::from(cell.fg.r()) << 16 | u64::from(cell.fg.g()) << 8 | u64::from(cell.fg.b());
            mix(u64::from(u32::from(cell.ch)) | rgb << 21 | u64::from(cell.flags.bits()) << 45);
            for &zw in &cell.zw {
                mix(u64::from(u32::from(zw)) | 1 << 63);
            }
            if cell.ch != ' ' || !cell.zw.is_empty() {
                has_non_space = true;
            }
            if cell.flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) {
                has_decor = true;
            }
        }

        let slot = view_state.row_slots[vis_row];
        if slot < 0 || slot >= rows as i32 {
            continue;
        }
        let y = inner.min.y + slot as f32 * cell_h;
        let mut col_idx = 0;
        while col_idx < slice.len() {
            if let Some(bg_c) = slice[col_idx].bg {
                let start_c = col_idx;
                while col_idx + 1 < slice.len() && slice[col_idx + 1].bg == Some(bg_c) {
                    col_idx += 1;
                }
                let span = (col_idx - start_c + 1) as f32;
                let bg_rect = Rect::from_min_size(
                    Pos2::new(inner.min.x + start_c as f32 * cell_w, y),
                    Vec2::new(span * cell_w + 0.4, cell_h),
                );
                painter.rect_filled(bg_rect, 0.0, bg_c);
            }
            col_idx += 1;
        }

        if has_non_space || has_decor {
            let known = rows_now.get(&hash).cloned().or_else(|| view_state.cached_rows.remove(&hash));
            let galley = known.or_else(|| tinted_row(ui, slice, &font_id)).unwrap_or_else(|| {
                let mut job = LayoutJob::default();
                job.wrap.max_width = f32::INFINITY;

                let mut i = 0;
                while i < slice.len() {
                    let fg_c = slice[i].fg;
                    let flags = slice[i].flags;
                    let style_mask = flags
                        & (Flags::ITALIC | Flags::UNDERLINE | Flags::STRIKEOUT | Flags::BOLD);
                    let mut run_text = String::new();
                    while i < slice.len() {
                        let cell = &slice[i];
                        let sm2 = cell.flags
                            & (Flags::ITALIC
                                | Flags::UNDERLINE
                                | Flags::STRIKEOUT
                                | Flags::BOLD);
                        if cell.fg != fg_c || sm2 != style_mask {
                            break;
                        }
                        run_text.push(cell.ch);
                        for &zw in &cell.zw {
                            run_text.push(zw);
                        }
                        i += 1;
                    }
                    let display_str = if i == slice.len()
                        && !style_mask.intersects(Flags::UNDERLINE | Flags::STRIKEOUT)
                    {
                        run_text.trim_end_matches(' ')
                    } else {
                        run_text.as_str()
                    };
                    if !display_str.is_empty() {
                        let effective_fg = if flags.contains(Flags::BOLD) {
                            brighten(fg_c)
                        } else {
                            fg_c
                        };
                        let fmt = TextFormat {
                            font_id: font_id.clone(),
                            color: effective_fg,
                            italics: flags.contains(Flags::ITALIC),
                            underline: if flags.intersects(Flags::ALL_UNDERLINES) {
                                Stroke::new(1.0, effective_fg)
                            } else {
                                Stroke::NONE
                            },
                            strikethrough: if flags.contains(Flags::STRIKEOUT) {
                                Stroke::new(1.0, effective_fg)
                            } else {
                                Stroke::NONE
                            },
                            ..Default::default()
                        };
                        job.append(display_str, 0.0, fmt);
                    }
                }

                ui.fonts_mut(|f| f.layout_job(job))
            });
            rows_now.insert(hash, galley.clone());

            painter.galley(
                Pos2::new(inner.min.x, y),
                galley,
                Color32::TRANSPARENT,
            );
        }
    }
    view_state.cached_rows = rows_now;

    // Cursor.
    let cur_row = cursor_point.line.0 + display_offset as i32;

    // The rest of a command typed before, in grey after the cursor.
    let typed_line = (capture_keys && opts.history.is_some() && display_offset == 0 && !session.agent_only())
        .then_some(())
        .filter(|_| !term_mode.intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE))
        .map(|_| suggest::read_line(&session.terminal.term.lock()));
    let mut suggestion = None;
    if let (Some(line), Some(history)) = (&typed_line, opts.history)
        && let Some((typed, room)) = view_state.typed_line.lookup(line)
        && let Some(found) = history.suggest(&ams_core::command_history::place_of(&session.kind), typed)
    {
        suggestion = Some(found);
        let slot = view_state.row_slots.get(cur_row.max(0) as usize).copied().unwrap_or(-1);
        let col = cursor_point.column.0;
        let rest: String = found[typed.len()..].chars().take(room.min(cols.saturating_sub(col))).collect();
        if slot >= 0 && show_cursor {
            let at = Pos2::new(inner.min.x + col as f32 * cell_w, inner.min.y + slot as f32 * cell_h);
            painter.with_clip_rect(inner.intersect(painter.clip_rect())).text(at, egui::Align2::LEFT_TOP, rest, font_id.clone(), theme.fg_muted.gamma_multiply(0.8));
        }
    }
    if show_cursor && cur_row >= 0 && (cur_row as usize) < rows {
        let cur_col = cursor_point.column.0.min(cols.saturating_sub(1));
        let cx = inner.min.x + cur_col as f32 * cell_w;
        let cy = inner.min.y + view_state.row_slots[cur_row as usize] as f32 * cell_h;
        let now = Instant::now();
        let target = Pos2::new(cx, cy);
        let typing = view_state.typed_at.is_some_and(|t| now.duration_since(t) < Duration::from_millis(500));
        if view_state.cursor_target != target {
            view_state.cursor_target = target;
            if typing {
                view_state.last_cursor_move = Some(now);
            }
        }
        // Glide toward the target (snap for big jumps like clear-screen or a new prompt).
        let mut pos = target;
        if !typing {
            view_state.cursor_pos = Some(target);
        } else if opts.cursor_smooth {
            let prev = view_state.cursor_pos.unwrap_or(target);
            let dt = view_state
                .last_cursor_anim
                .map(|t| now.duration_since(t).as_secs_f32())
                .unwrap_or(0.016)
                .min(0.05);
            let d = target - prev;
            if d.x.abs() <= cell_w * 10.0 && d.y.abs() <= cell_h * 3.0 {
                let k = 1.0 - (-dt / 0.022).exp();
                pos = prev + d * k;
                if (target - pos).length() < 0.4 {
                    pos = target;
                } else {
                    ui.ctx().request_repaint();
                }
            }
            view_state.cursor_pos = Some(pos);
            view_state.last_cursor_anim = Some(now);
        }

        // Blink: solid while you type, then it shrinks in from its ends and grows back.
        // Stop after ~6 s / ~5 cycles and leave the cursor solid so idle CPU/GPU drops promptly.
        let mut open = 1.0_f32;
        if capture_keys && opts.cursor_smooth {
            let since = view_state
                .last_cursor_move
                .map(|t| now.duration_since(t).as_secs_f32())
                .unwrap_or(f32::INFINITY);
            if (0.6..6.0).contains(&since) {
                let phase = ((since - 0.6) / 1.1).fract();
                let wave = 0.5 + 0.5 * (phase * std::f32::consts::TAU).cos();
                open = wave * wave * (3.0 - 2.0 * wave);
                ui.ctx().request_repaint_after(Duration::from_millis(33));
            } else if since < 0.6 {
                ui.ctx().request_repaint_after(Duration::from_millis(((0.6 - since) * 1000.0) as u64 + 5));
            }
        }

        let shape = match cursor_shape {
            CursorShape::Block => match opts.cursor_style {
                ams_core::CursorStyle::Bar => CursorShape::Beam,
                ams_core::CursorStyle::Block => CursorShape::Block,
                ams_core::CursorStyle::Underline => CursorShape::Underline,
            },
            other => other,
        };
        let cursor_rect = Rect::from_min_size(pos, Vec2::new(cell_w, cell_h));
        let col = theme.cursor_bg;
        match shape {
            CursorShape::Beam => {
                let w = 2.2;
                let h = cell_h * open.max(0.001);
                let r = Rect::from_min_size(
                    Pos2::new(pos.x, pos.y + (cell_h - h) * 0.5),
                    Vec2::new(w, h),
                );
                let c = if capture_keys { col } else { col.gamma_multiply(0.55) };
                painter.rect_filled(r, CornerRadius::same(2), c);
            }
            CursorShape::Underline => {
                let w = cell_w * open.max(0.001);
                let r = Rect::from_min_size(
                    Pos2::new(pos.x + (cell_w - w) * 0.5, pos.y + cell_h - 2.0),
                    Vec2::new(w, 2.0),
                );
                painter.rect_filled(r, CornerRadius::ZERO, col);
            }
            CursorShape::HollowBlock => {
                painter.rect_stroke(
                    cursor_rect,
                    0.0,
                    Stroke::new(1.2, col),
                    egui::StrokeKind::Inside,
                );
            }
            CursorShape::Hidden => {}
            CursorShape::Block => {
                if capture_keys {
                    let r = cursor_rect.scale_from_center(open.sqrt().max(0.001));
                    painter.rect_filled(r, CornerRadius::same(3), col);
                    if open > 0.6 && cursor_ch != ' ' && !cursor_ch.is_control() {
                        let mut cursor_text = String::with_capacity(1 + cursor_zw.len() * 4);
                        cursor_text.push(cursor_ch);
                        for &zw in &cursor_zw {
                            cursor_text.push(zw);
                        }
                        let mut job = LayoutJob::default();
                        job.wrap.max_width = f32::INFINITY;
                        job.append(
                            cursor_text.as_str(),
                            0.0,
                            TextFormat {
                                font_id: font_id.clone(),
                                color: theme.bg_terminal,
                                ..Default::default()
                            },
                        );
                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                        painter.galley(cursor_rect.min, galley, Color32::TRANSPARENT);
                    }
                } else {
                    painter.rect_stroke(
                        cursor_rect,
                        CornerRadius::same(3),
                        Stroke::new(1.2, col.gamma_multiply(0.75)),
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
    }

    // Ctrl/Cmd+Hover URL underline and floating preview
    if let Some((url, col_start, col_end, vis_row)) = hovered_url.as_ref() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let x1 = inner.min.x + *col_start as f32 * cell_w;
        let x2 = (inner.min.x + *col_end as f32 * cell_w).min(inner.max.x);
        if x2 > x1 {
            let y = (inner.min.y + (view_state.row_slots[*vis_row] as f32 + 1.0) * cell_h - 1.5)
                .min(inner.max.y - 1.0)
                .max(inner.min.y);
            painter.line_segment(
                [Pos2::new(x1, y), Pos2::new(x2, y)],
                Stroke::new(1.2, theme.accent),
            );
        }

        let url_font = FontId::monospace(11.0);
        let max_pill_w = (term_rect.width() - 16.0).max(24.0).min(420.0);
        let max_label_w = (max_pill_w - 34.0).max(4.0);
        let label = elide_text(ui, &format!("Open: {url}"), &url_font, max_label_w);
        let url_galley = ui.fonts_mut(|f| f.layout_no_wrap(label, url_font, theme.fg_primary));
        let pill_w = (34.0 + url_galley.size().x).min(max_pill_w);
        let pill_h = 22.0;
        let pill_rect = Rect::from_min_size(
            Pos2::new(term_rect.min.x + 8.0, term_rect.max.y - pill_h - 8.0),
            Vec2::new(pill_w, pill_h),
        );
        painter.rect_filled(pill_rect, CornerRadius::same(10), theme.bg_surface);
        painter.rect_stroke(
            pill_rect,
            CornerRadius::same(10),
            Stroke::new(1.0, theme.border),
            egui::StrokeKind::Inside,
        );
        let ax = pill_rect.min.x + 9.0;
        let ay = pill_rect.center().y;
        let arrow_stroke = Stroke::new(1.6, theme.accent);
        painter.line_segment(
            [Pos2::new(ax, ay + 3.5), Pos2::new(ax + 7.0, ay - 3.5)],
            arrow_stroke,
        );
        painter.line_segment(
            [Pos2::new(ax + 2.0, ay - 3.5), Pos2::new(ax + 7.0, ay - 3.5)],
            arrow_stroke,
        );
        painter.line_segment(
            [Pos2::new(ax + 7.0, ay - 3.5), Pos2::new(ax + 7.0, ay + 1.5)],
            arrow_stroke,
        );
        let text_pos = Pos2::new(
            pill_rect.min.x + 24.0,
            pill_rect.center().y - url_galley.size().y * 0.5,
        );
        painter.galley_with_override_text_color(text_pos, url_galley, theme.fg_primary);
    }

    // Interactive auto-revealing scrollbar with search tick marks
    if show_scrollbar && history_size > 0 {
        let track_rect = Rect::from_min_max(
            Pos2::new(inner.max.x, inner.min.y),
            Pos2::new(inner.max.x + scrollbar_zone_w, inner.max.y),
        );
        let track_h = track_rect.height();
        let total_lines = (history_size + rows as usize).max(1);
        let thumb_h = ((rows as f32 / total_lines as f32) * track_h).clamp(18.0, track_h);
        let travel = (track_h - thumb_h).max(0.0);
        let off_frac = (display_offset as f32 / history_size as f32).clamp(0.0, 1.0);
        let thumb_top = track_rect.min.y + (1.0 - off_frac) * travel;
        let thumb_rect = Rect::from_min_size(
            Pos2::new(track_rect.center().x - 1.5, thumb_top),
            Vec2::new(3.0, thumb_h),
        );

        let sb_id = ui.make_persistent_id(("ams_term_scrollbar", &session.id));
        let sb_resp = ui.interact(track_rect, sb_id, Sense::click_and_drag());

        let pointer_pos = ui.input(|i| i.pointer.interact_pos());
        let primary_pressed = ui.input(|i| i.pointer.primary_pressed());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        let pointer_in_thumb = pointer_pos.is_some_and(|pos| {
            pos.x >= track_rect.min.x
                && pos.x <= track_rect.max.x
                && pos.y >= thumb_rect.min.y
                && pos.y <= thumb_rect.max.y
        });

        if primary_pressed
            && sb_resp.is_pointer_button_down_on()
            && let Some(pos) = pointer_pos
        {
            let grab_dy = if pointer_in_thumb {
                (pos.y - thumb_top).clamp(0.0, thumb_h)
            } else {
                thumb_h * 0.5
            };
            view_state.scrollbar_drag = Some(ScrollbarDrag { grab_dy });
        }

        if let Some(drag) = view_state.scrollbar_drag {
            if primary_down && let Some(pos) = pointer_pos {
                let desired_top =
                    (pos.y - drag.grab_dy).clamp(track_rect.min.y, track_rect.min.y + travel);
                let top_frac = if travel > 0.0 {
                    ((desired_top - track_rect.min.y) / travel).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let frac = 1.0 - top_frac;
                let target_offset =
                    (frac * history_size as f32).round().clamp(0.0, history_size as f32) as usize;
                if target_offset != display_offset {
                    session.terminal.scroll_display(Scroll::Delta(
                        target_offset as i32 - display_offset as i32,
                    ));
                }
            } else {
                view_state.scrollbar_drag = None;
            }
        }

        let hovered = sb_resp.hovered();
        let dragging = view_state.scrollbar_drag.is_some();
        if hovered || dragging {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }

        let center_x = track_rect.center().x;
        let lane_rect = Rect::from_min_size(
            Pos2::new(center_x - 2.0, track_rect.min.y),
            Vec2::new(4.0, track_h),
        );
        painter.rect_filled(
            lane_rect,
            CornerRadius::same(7),
            theme
                .fg_muted
                .gamma_multiply(if hovered || dragging { 0.20 } else { 0.10 }),
        );

        let (thumb_w, thumb_color) = if dragging {
            (6.5, theme.accent)
        } else if hovered {
            (6.0, theme.fg_muted)
        } else {
            (3.0, theme.fg_muted.gamma_multiply(0.55))
        };
        let paint_thumb = Rect::from_min_size(
            Pos2::new(center_x - thumb_w * 0.5, thumb_top),
            Vec2::new(thumb_w, thumb_h),
        );
        painter.rect_filled(paint_thumb, CornerRadius::same(10), thumb_color);

        // Search match tick marks
        for (idx, m) in opts.search_matches.iter().enumerate() {
            let abs_line = m.grid_line + history_size as i32;
            let frac = (((abs_line as f32) + 0.5) / total_lines as f32).clamp(0.0, 1.0);
            let y = track_rect.min.y + frac * track_h;
            let is_active = opts.active_search_idx == Some(idx);
            let tick_color = if is_active {
                theme.accent
            } else {
                theme.accent.gamma_multiply(0.7)
            };
            let tick_rect = Rect::from_min_size(
                Pos2::new(
                    center_x - 1.0,
                    (y - 1.0).clamp(track_rect.min.y, (track_rect.max.y - 2.0).max(track_rect.min.y)),
                ),
                Vec2::new(2.0, 2.0),
            );
            painter.rect_filled(tick_rect, CornerRadius::same(8), tick_color);
        }
    } else {
        view_state.scrollbar_drag = None;
    }

    // Clickable "Jump to bottom" pill
    if display_offset > 0 {
        let pill_font = FontId::proportional(11.0);
        let pill_text = format!("+{display_offset} lines ↓");
        let pill_galley =
            ui.fonts_mut(|f| f.layout_no_wrap(pill_text, pill_font, theme.fg_primary));
        let pill_size = Vec2::new((pill_galley.size().x + 16.0).max(64.0), 20.0);
        let pill_rect = Rect::from_min_size(
            Pos2::new(
                inner.max.x - pill_size.x - 4.0,
                inner.max.y - pill_size.y - 4.0,
            ),
            pill_size,
        );
        let pill_id = ui.make_persistent_id(("ams_term_jump_bottom", &session.id));
        let pill_resp = ui.interact(pill_rect, pill_id, Sense::click());
        let pill_hovered = pill_resp.hovered();
        if pill_hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let pill_fill = if pill_hovered {
            theme.bg_hover
        } else {
            theme.bg_surface
        };
        let pill_border = if pill_hovered {
            theme.accent
        } else {
            theme.border
        };
        let pill_text_color = if pill_hovered {
            theme.accent
        } else {
            theme.fg_primary
        };
        painter.rect_filled(pill_rect, CornerRadius::same(10), pill_fill);
        painter.rect_stroke(
            pill_rect,
            CornerRadius::same(10),
            Stroke::new(1.0, pill_border),
            egui::StrokeKind::Inside,
        );
        painter.galley_with_override_text_color(
            Pos2::new(
                pill_rect.center().x - pill_galley.size().x * 0.5,
                pill_rect.center().y - pill_galley.size().y * 0.5,
            ),
            pill_galley,
            pill_text_color,
        );
        if pill_resp.clicked() {
            session.terminal.scroll_display(Scroll::Bottom);
        }
    }

    if response.hovered() {
        // Ctrl + wheel zooms the terminal font (egui turns it into a zoom delta).
        let steps = zoom_steps(ui.ctx());
        if steps != 0 {
            actions.push(AppAction::AdjustFontSize(steps as f32));
        }
        let scroll_delta = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_delta.abs() > 0.1 {
            let lines = ((scroll_delta / 24.0).round() as i32)
                .clamp(-10, 10)
                .then_or_sign(scroll_delta);
            if term_mode.intersects(TermMode::MOUSE_MODE | TermMode::ALT_SCREEN) {
                let button = if lines > 0 { 64 } else { 65 };
                let count = lines.unsigned_abs().max(1);
                for _ in 0..count {
                    result
                        .bytes_to_send
                        .extend_from_slice(format!("\x1b[<{button};1;1M").as_bytes());
                }
            } else {
                session.terminal.scroll_display(Scroll::Delta(lines));
            }
        }
    }

    let status = session.status();
    let dead = matches!(status, SessionStatus::Exited(_) | SessionStatus::Error(_));

    if capture_keys {
        let mut needs_repaint = false;
        ui.memory_mut(|m| {
            if !m.has_focus(pane_id) {
                m.request_focus(pane_id);
                needs_repaint = true;
            }
            if !m.had_focus_last_frame(pane_id) {
                needs_repaint = true;
            }
            m.set_focus_lock_filter(
                pane_id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
        if needs_repaint {
            ui.ctx().request_repaint();
        }

        let mods = ui.input(|i| i.modifiers);
        let mut events = ui.input(|i| i.events.clone());
        keyboard_select(session, term_mode, view_state, &events);
        if dead {
            if dead_terminal_key_actions(session, &events, opts.reconnecting, rows, &mut result) {
                actions.push(AppAction::ReconnectSession(session.id.clone()));
            }
        } else {
            if let Some(line) = &typed_line
                && !events.is_empty()
            {
                let selected = session.terminal.term.lock().selection.is_some();
                result.command_entered = view_state.typed_line.keys(line, suggestion, opts.suggest_with_tab, selected, &mut events);
            }
            process_terminal_events(session, term_mode, rows, mods, &events, &mut result);
        }

        if !result.bytes_to_send.is_empty() {
            view_state.typed_at = Some(Instant::now());
            if display_offset > 0 {
                session.terminal.scroll_display(Scroll::Bottom);
            }
        }
    }

    if result.copied_text.is_some() {
        view_state.copied_flash_at = Some(Instant::now());
    }
    if let Some(flash_at) = view_state.copied_flash_at {
        let elapsed = flash_at.elapsed();
        if elapsed >= Duration::from_millis(900) {
            view_state.copied_flash_at = None;
        } else {
            let fade = if elapsed > Duration::from_millis(600) {
                ((900.0 - elapsed.as_secs_f32() * 1000.0) / 300.0).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let font = FontId::proportional(11.0);
            let galley =
                ui.fonts_mut(|f| f.layout_no_wrap("Copied".to_owned(), font, theme.accent));
            let pill_size = Vec2::new(galley.size().x + 18.0, 19.0);
            let pill_rect = Rect::from_min_size(
                Pos2::new(inner.max.x - pill_size.x - 2.0, term_rect.min.y + 8.0),
                pill_size,
            );
            let bg = fade_color(theme.bg_surface, fade);
            let border = fade_color(theme.border, fade);
            let fg = fade_color(theme.accent, fade);
            painter.rect_filled(pill_rect, CornerRadius::same(9), bg);
            painter.rect_stroke(
                pill_rect,
                CornerRadius::same(9),
                Stroke::new(1.0, border),
                egui::StrokeKind::Inside,
            );
            painter.galley_with_override_text_color(
                Pos2::new(
                    pill_rect.center().x - galley.size().x * 0.5,
                    pill_rect.center().y - galley.size().y * 0.5,
                ),
                galley,
                fg,
            );
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }

    // Still connecting: a quiet spinner in the middle, so the pane never sits there black and
    // silent. It waits a moment first, so a local shell that starts at once never flashes it.
    let wait_key = egui::Id::NULL.with(("ams_connecting_since", &session.id));
    if matches!(status, SessionStatus::Connecting) {
        let now = ui.input(|i| i.time);
        let since = ui.ctx().data_mut(|d| *d.get_temp_mut_or_insert_with(wait_key, || now));
        let waited = (now - since) as f32;
        if waited > 0.35 {
            let fade = ((waited - 0.35) / 0.25).clamp(0.0, 1.0);
            let target = match &session.kind {
                ams_core::SessionKind::Ssh { host, username, .. } => format!("{username}@{host}"),
                _ => "local shell".to_owned(),
            };
            let c = term_rect.center();
            let t = now as f32 * 5.0;
            for i in 0..8 {
                let a = t + i as f32 * std::f32::consts::TAU / 8.0;
                let lit = ((i as f32 / 8.0 + t / std::f32::consts::TAU).fract()).powf(1.6);
                painter.circle_filled(
                    c + Vec2::new(a.cos(), a.sin()) * 10.0 - Vec2::new(0.0, 14.0),
                    2.0,
                    theme.accent.gamma_multiply((0.25 + 0.75 * lit) * fade),
                );
            }
            painter.text(
                c + Vec2::new(0.0, 12.0),
                egui::Align2::CENTER_CENTER,
                format!("Connecting to {target}\u{2026}"),
                FontId::proportional(12.5),
                theme.fg_primary.gamma_multiply(fade),
            );
            if waited > 4.0 {
                painter.text(
                    c + Vec2::new(0.0, 30.0),
                    egui::Align2::CENTER_CENTER,
                    format!("{:.0}s", waited),
                    FontId::monospace(10.5),
                    theme.fg_muted.gamma_multiply(fade),
                );
            }
        }
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    } else {
        ui.ctx().data_mut(|d| d.remove::<f64>(wait_key));
    }

    // The retry button carries its own keyboard shortcut.
    if dead {
        let is_ssh = matches!(session.kind, ams_core::SessionKind::Ssh { .. });
        let can_edit = !opts.reconnecting && matches!(status, SessionStatus::Error(_))
            && matches!(session.kind, ams_core::SessionKind::Ssh { saved_id: Some(_), .. });
        let heading = if opts.reconnecting {
            if is_ssh {
                "Reconnecting…"
            } else {
                "Restarting shell…"
            }
            .to_owned()
        } else {
            match &status {
                SessionStatus::Error(_) if is_ssh && session.was_connected() => "Connection lost".to_owned(),
                SessionStatus::Error(_) if is_ssh => "SSH connection failed".to_owned(),
                SessionStatus::Error(_) => "Shell stopped".to_owned(),
                SessionStatus::Exited(Some(c)) if !is_ssh && *c != 0 => {
                    format!("Shell exited (code {c})")
                }
                SessionStatus::Exited(_) if is_ssh => "Session disconnected".to_owned(),
                SessionStatus::Exited(_) => "Shell exited".to_owned(),
                _ => "Disconnected".to_owned(),
            }
        };

        let detail = if opts.reconnecting {
            if is_ssh {
                "Establishing a new SSH session…".to_owned()
            } else {
                "Starting a fresh local shell…".to_owned()
            }
        } else {
            let reason = match (&status, session.ssh_target()) {
                (SessionStatus::Error(e), Some((host, port, user))) => {
                    crate::app::friendly_ssh_error(e, &format!("{user}@{host}:{port}"))
                }
                (SessionStatus::Error(e), None) => e.lines().next().unwrap_or("Connection lost").chars().take(220).collect(),
                (_, Some(_)) => "Remote connection closed.".to_owned(),
                _ => "Shell process finished.".to_owned(),
            };
            if let Some(secs) = opts.auto_reconnect_in_secs {
                format!("{reason} Retrying in {secs}s.")
            } else {
                reason
            }
        };

        let card_w = (term_rect.width() - 32.0).clamp(220.0, if can_edit { 400.0 } else { 520.0 });
        let stacked = can_edit || card_w < 380.0;
        let btn_label = if opts.reconnecting {
            "Retrying…"
        } else if is_ssh {
            "Reconnect"
        } else {
            "Restart"
        };
        let title_font = FontId::proportional(13.0);
        let detail_font = FontId::proportional(11.5);
        let btn_font = FontId::proportional(12.0);
        let badge_font = FontId::monospace(10.5);

        let btn_galley = ui.fonts_mut(|f| {
            f.layout_no_wrap(btn_label.to_owned(), btn_font.clone(), theme.on_accent())
        });
        let r_galley = (!opts.reconnecting).then(|| {
            ui.fonts_mut(|f| f.layout_no_wrap("R".to_owned(), badge_font, theme.on_accent()))
        });
        let badge_w = r_galley.as_ref().map_or(0.0, |g| g.size().x + 12.0);
        let btn_w = (btn_galley.size().x + badge_w + if opts.reconnecting { 24.0 } else { 30.0 })
            .max(94.0)
            .min(card_w - 32.0);
        let btn_h = 30.0;
        // A quiet "Close" next to the main button, so a pane that will not come back can go.
        let show_close = opts.can_close && !opts.reconnecting && (!can_edit || card_w >= 342.0);
        let close_w = if show_close { 62.0 } else { 0.0 };

        let text_max_w = if stacked {
            (card_w - 34.0).max(120.0)
        } else {
            (card_w - 34.0 - btn_w - 14.0 - if show_close { close_w + 8.0 } else { 0.0 }).max(120.0)
        };
        let title_galley = ui.fonts_mut(|f| f.layout(heading, title_font, theme.fg_primary, text_max_w));
        let detail_galley = ui.fonts_mut(|f| f.layout(detail, detail_font, theme.fg_muted, text_max_w));
        let text_h = title_galley.size().y + 4.0 + detail_galley.size().y;
        let card_h = if stacked {
            text_h + 12.0 + btn_h + 26.0
        } else {
            text_h.max(btn_h) + 28.0
        };

        let bottom_y = (term_rect.max.y - 20.0).min(rect.max.y - 16.0);
        let center_y = (bottom_y - card_h * 0.5).max(term_rect.center().y.min(term_rect.min.y + card_h * 0.5 + 12.0));
        let card = Rect::from_center_size(
            Pos2::new(term_rect.center().x, center_y),
            Vec2::new(card_w, card_h),
        );

        painter.add(
            egui::Shadow {
                offset: [0, 10],
                blur: 26,
                spread: 0,
                color: Color32::from_black_alpha(if theme.is_dark_ui { 165 } else { 52 }),
            }
            .as_shape(card, CornerRadius::same(12)),
        );
        // Card stays 100% opaque (`theme.bg_surface`) so reading it never mixes with background output.
        painter.rect_filled(card, CornerRadius::same(12), theme.bg_surface);
        painter.rect_stroke(
            card,
            CornerRadius::same(12),
            Stroke::new(1.0, theme.border),
            egui::StrokeKind::Inside,
        );

        let text_left = card.min.x + 16.0;
        let text_top = if stacked {
            card.min.y + 13.0
        } else {
            card.center().y - text_h * 0.5
        };
        painter.galley(Pos2::new(text_left, text_top), title_galley.clone(), theme.fg_primary);
        painter.galley(
            Pos2::new(text_left, text_top + title_galley.size().y + 4.0),
            detail_galley,
            theme.fg_muted,
        );

        let btn_rect = if stacked {
            Rect::from_min_size(
                Pos2::new(text_left, card.max.y - 13.0 - btn_h),
                Vec2::new(btn_w, btn_h),
            )
        } else {
            Rect::from_min_size(
                Pos2::new(card.max.x - 14.0 - btn_w, card.center().y - btn_h * 0.5),
                Vec2::new(btn_w, btn_h),
            )
        };

        let edit_w = if can_edit { (card_w - btn_w - 44.0).clamp(44.0, 98.0) } else { 0.0 };
        if can_edit {
            let edit_rect = Rect::from_min_size(Pos2::new(btn_rect.right() + 8.0, btn_rect.top()), Vec2::new(edit_w, btn_h));
            let edit = ui.interact(edit_rect, ui.make_persistent_id(("ams_ssh_edit", &session.id)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            painter.rect_filled(edit_rect, CornerRadius::same(8), if edit.hovered() { theme.bg_hover } else { theme.bg_surface });
            painter.text(edit_rect.center(), egui::Align2::CENTER_CENTER, if edit_w >= 86.0 { "Edit session" } else { "Edit" }, FontId::proportional(12.0), theme.fg_primary);
            if edit.clicked() {
                result.clicked = true;
                actions.push(AppAction::EditFailedSsh(session.id.clone()));
            }
        }
        if show_close {
            let close_rect = if stacked {
                let x = btn_rect.right() + 8.0 + if can_edit { edit_w + 8.0 } else { 0.0 };
                Rect::from_min_size(Pos2::new(x, btn_rect.top()), Vec2::new(close_w, btn_h))
            } else {
                Rect::from_min_size(Pos2::new(btn_rect.left() - 8.0 - close_w, btn_rect.top()), Vec2::new(close_w, btn_h))
            };
            let close = ui.interact(
                close_rect,
                ui.make_persistent_id(("ams_dead_close", &session.id)),
                Sense::click(),
            );
            if close.hovered() {
                painter.rect_filled(close_rect, CornerRadius::same(8), theme.bg_hover);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            painter.rect_stroke(
                close_rect,
                CornerRadius::same(8),
                Stroke::new(1.0, theme.border),
                egui::StrokeKind::Inside,
            );
            painter.text(
                close_rect.center(),
                egui::Align2::CENTER_CENTER,
                "Close",
                FontId::proportional(12.0),
                if close.hovered() { theme.fg_primary } else { theme.fg_muted },
            );
            if close.clicked() {
                result.clicked = true;
                actions.push(AppAction::ClosePane(opts.pane_id));
            }
        }

        if opts.reconnecting {
            painter.rect_filled(btn_rect, CornerRadius::same(8), theme.bg_hover);
            painter.rect_stroke(
                btn_rect,
                CornerRadius::same(8),
                Stroke::new(1.0, theme.border),
                egui::StrokeKind::Inside,
            );
            painter.galley_with_override_text_color(
                Pos2::new(
                    btn_rect.center().x - btn_galley.size().x * 0.5,
                    btn_rect.center().y - btn_galley.size().y * 0.5,
                ),
                btn_galley,
                theme.fg_muted,
            );
            ui.ctx().request_repaint_after(Duration::from_millis(160));
        } else {
            let btn = ui.interact(
                btn_rect,
                ui.make_persistent_id(("ams_reconnect", &session.id)),
                Sense::click(),
            );
            let fill = if btn.hovered() {
                theme.accent.gamma_multiply(0.88)
            } else {
                theme.accent
            };
            painter.rect_filled(btn_rect, CornerRadius::same(8), fill);
            let content_w = btn_galley.size().x + if badge_w > 0.0 { badge_w + 8.0 } else { 0.0 };
            let start_x = btn_rect.center().x - content_w * 0.5;
            painter.galley(
                Pos2::new(start_x, btn_rect.center().y - btn_galley.size().y * 0.5),
                btn_galley.clone(),
                theme.on_accent(),
            );
            if let Some(rg) = r_galley {
                let badge_rect = Rect::from_min_size(
                    Pos2::new(start_x + btn_galley.size().x + 8.0, btn_rect.center().y - 9.0),
                    Vec2::new(badge_w, 18.0),
                );
                painter.rect_filled(
                    badge_rect,
                    CornerRadius::same(4),
                    theme.on_accent().gamma_multiply(0.18),
                );
                painter.galley(
                    Pos2::new(
                        badge_rect.center().x - rg.size().x * 0.5,
                        badge_rect.center().y - rg.size().y * 0.5,
                    ),
                    rg,
                    theme.on_accent(),
                );
            }
            if btn.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if btn.clicked() {
                result.clicked = true;
                actions.push(AppAction::ReconnectSession(session.id.clone()));
            }
        }
    }

    if session.agent_only() && !dead {
        let ignored = !result.bytes_to_send.is_empty() || result.paste_requested;
        result.bytes_to_send.clear();
        result.paste_requested = false;
        if agent_only_bar(ui, session, term_rect, ignored, atlas, theme) {
            result.clicked = true;
            actions.push(AppAction::TakeControl(session.id.clone()));
        }
    }

    let _ = cols;
    result
}

/// Says that the terminal is the agent's, with the button to type in it too. It lights up
/// when the user types. Returns true when the button is pressed.
fn agent_only_bar(ui: &mut egui::Ui, session: &SessionHandle, term_rect: Rect, typed: bool, atlas: &PixelIconAtlas, theme: &AppTheme) -> bool {
    let id = egui::Id::NULL.with(("ams_agent_only", &session.id));
    let now = ui.input(|i| i.time);
    if typed {
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
    }
    let lit = ui.ctx().data(|d| d.get_temp::<f64>(id)).is_some_and(|t| now - t < 0.8);
    if lit {
        ui.ctx().request_repaint_after(Duration::from_millis(850));
    }
    let (text, button) = ui.fonts_mut(|f| {
        (
            f.layout_no_wrap("Only the AI types here".to_owned(), FontId::proportional(11.5), theme.fg_muted),
            f.layout_no_wrap("Take control".to_owned(), FontId::proportional(11.5), theme.on_accent()),
        )
    });
    let btn_w = button.size().x + 20.0;
    // The button is what matters in a narrow pane.
    let roomy = term_rect.width() > btn_w + text.size().x + 70.0;
    let w = btn_w + 8.0 + if roomy { text.size().x + 38.0 } else { 0.0 };
    let bar = Rect::from_min_size(Pos2::new(term_rect.right() - w - 10.0, term_rect.top() + 8.0), Vec2::new(w, 32.0));
    let btn = Rect::from_min_size(Pos2::new(bar.right() - btn_w - 4.0, bar.top() + 4.0), Vec2::new(btn_w, 24.0));
    // Over the terminal: clicks on the bar don't start a selection under it.
    ui.interact(bar, id.with("bar"), Sense::click_and_drag());
    let resp = ui.interact(btn, id.with("take"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Type here too. The agent keeps its access");
    let p = ui.painter();
    p.rect_filled(bar, CornerRadius::same(9), theme.bg_surface);
    p.rect_stroke(bar, CornerRadius::same(9), Stroke::new(1.0, if lit { theme.accent } else { theme.border }), egui::StrokeKind::Inside);
    if roomy {
        atlas.paint_colored(p, PixelIcon::AiRobot, Rect::from_center_size(Pos2::new(bar.left() + 16.0, bar.center().y), Vec2::splat(14.0)), theme.accent);
        p.galley_with_override_text_color(Pos2::new(bar.left() + 29.0, bar.center().y - text.size().y * 0.5), text, if lit { theme.fg_primary } else { theme.fg_muted });
    }
    p.rect_filled(btn, CornerRadius::same(7), if resp.hovered() { theme.accent.gamma_multiply(0.88) } else { theme.accent });
    p.galley(btn.center() - button.size() * 0.5, button, theme.on_accent());
    resp.clicked()
}

/// Handles keyboard shortcuts while a terminal session is disconnected/exited:
/// plain `R` retries/reconnects, `Ctrl+C`/`Copy` copies selected scrollback,
/// and `PageUp`/`PageDown` scrolls history without emitting PTY bytes.
fn dead_terminal_key_actions(
    session: &SessionHandle,
    events: &[egui::Event],
    reconnecting: bool,
    rows: usize,
    result: &mut TerminalWidgetResult,
) -> bool {
    let mut retry = false;
    for ev in events {
        match ev {
            egui::Event::Copy => {
                let mut term = session.terminal.term.lock();
                if let Some(txt) = term.selection_to_string()
                    && !txt.is_empty()
                {
                    result.copied_text = Some(txt);
                }
                term.selection = None;
            }
            egui::Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } => {
                let plain = !modifiers.ctrl && !modifiers.alt && !modifiers.command;
                if *key == Key::R && plain && !*repeat && !reconnecting {
                    retry = true;
                } else if *key == Key::C && modifiers.ctrl && !modifiers.alt {
                    let mut term = session.terminal.term.lock();
                    if let Some(txt) = term.selection_to_string()
                        && !txt.is_empty()
                    {
                        result.copied_text = Some(txt);
                    }
                    term.selection = None;
                } else if *key == Key::PageUp {
                    session
                        .terminal
                        .scroll_display(Scroll::Delta((rows / 2).max(1) as i32));
                } else if *key == Key::PageDown {
                    session
                        .terminal
                        .scroll_display(Scroll::Delta(-((rows / 2).max(1) as i32)));
                }
            }
            _ => {}
        }
    }
    retry
}

trait SignHelper {
    fn then_or_sign(self, delta: f32) -> i32;
}

impl SignHelper for i32 {
    fn then_or_sign(self, delta: f32) -> i32 {
        if self != 0 {
            self
        } else if delta > 0.0 {
            1
        } else {
            -1
        }
    }
}

/// Maps a char-index range `[s, e)` — as produced by `search_scrollback`, where
/// `WIDE_CHAR_SPACER` cells are skipped and each zerowidth character still counts as one char —
/// to the inclusive cell-column range `[col_start, col_end)` to highlight.
///
/// `cells` is a per-column description: `(is_spacer, nchars)` where `nchars` is the number of
/// characters the cell contributes to the searchable line (0 for spacers, `1 + zerowidth` for
/// ordinary cells).
fn map_char_range_to_columns(cells: &[(bool, usize)], s: usize, e: usize) -> Option<(usize, usize)> {
    let mut char_idx = 0usize;
    let mut prev_covers = false;
    let mut col_start = None;
    let mut col_end = 0usize;
    for (c, &(is_spacer, nchars)) in cells.iter().enumerate() {
        let covers = if is_spacer {
            // A wide-char spacer shares the char index of the base cell before it.
            prev_covers
        } else {
            let cov = char_idx + nchars > s && char_idx < e;
            prev_covers = cov;
            char_idx += nchars;
            cov
        };
        if covers {
            if col_start.is_none() {
                col_start = Some(c);
            }
            col_end = c + 1;
        }
    }
    col_start.map(|cs| (cs, col_end))
}

/// Lays out a row as one run of text and colours its glyphs afterwards. epaint prepares the
/// font's shaping rules again for every coloured section, which was most of the cost of a busy
/// terminal. `None` for rows with italics or lines, which need their own sections.
fn tinted_row(ui: &egui::Ui, cells: &[CellSnap], font_id: &FontId) -> Option<Arc<Galley>> {
    if cells.iter().any(|c| c.flags.intersects(Flags::ITALIC | Flags::ALL_UNDERLINES | Flags::STRIKEOUT)) {
        return None;
    }
    let len = cells.iter().rposition(|c| c.ch != ' ' || !c.zw.is_empty())? + 1;
    let mut text = String::with_capacity(len + 8);
    for cell in &cells[..len] {
        text.push(cell.ch);
        text.extend(&cell.zw);
    }
    let chars = text.chars().count();
    let job = LayoutJob::simple(text, font_id.clone(), Color32::WHITE, f32::INFINITY);
    let mut galley = Arc::unwrap_or_clone(ui.fonts_mut(|f| f.layout_job(job)));
    let [placed] = galley.rows.as_mut_slice() else { return None };
    let row = Arc::make_mut(&mut placed.row);
    // One glyph per character, each owning the vertices up to the next one's.
    if row.glyphs.len() != chars {
        return None;
    }
    let end = row.visuals.glyph_vertex_range.end;
    let mut glyphs = row.glyphs.iter().map(|g| g.first_vertex as usize).chain([end]).peekable();
    for cell in &cells[..len] {
        let color = if cell.flags.contains(Flags::BOLD) { brighten(cell.fg) } else { cell.fg };
        for _ in 0..1 + cell.zw.len() {
            let (Some(from), Some(&to)) = (glyphs.next(), glyphs.peek()) else { return None };
            for v in row.visuals.mesh.vertices.get_mut(from..to)? {
                v.color = color;
            }
        }
    }
    Some(Arc::new(galley))
}

fn brighten(c: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        c.r().saturating_add(24),
        c.g().saturating_add(24),
        c.b().saturating_add(24),
        c.a(),
    )
}

fn fade_color(color: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (color.a() as f32 * alpha.clamp(0.0, 1.0)).round() as u8,
    )
}

fn elide_text(ui: &egui::Ui, text: &str, font_id: &FontId, max_width: f32) -> String {
    if max_width <= 0.0 || text.is_empty() {
        return String::new();
    }
    let measure = |s: &str| -> f32 {
        ui.fonts_mut(|f| {
            f.layout_no_wrap(s.to_owned(), font_id.clone(), Color32::WHITE)
                .size()
                .x
        })
    };
    if measure(text) <= max_width {
        return text.to_owned();
    }
    // Binary search over char-boundary offsets for the longest prefix whose
    // "prefix + ellipsis" still fits. Layout width is monotonic in the prefix
    // length, so this is O(log n) layout calls instead of O(n).
    let mut boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    boundaries.push(text.len());
    let fits = |up_to: usize| -> bool {
        let mut candidate = String::with_capacity(up_to + 3);
        candidate.push_str(&text[..up_to]);
        candidate.push('…');
        measure(&candidate) <= max_width
    };
    let (mut lo, mut hi) = (0usize, boundaries.len());
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if fits(boundaries[mid]) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let mut out = String::with_capacity(boundaries[lo] + 3);
    out.push_str(&text[..boundaries[lo]]);
    out.push('…');
    out
}

#[allow(clippy::too_many_arguments)]
fn pane_header_icon_btn(
    ui: &mut egui::Ui,
    id: egui::Id,
    rect: Rect,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    tooltip: &str,
    theme: &AppTheme,
) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    let active = response.hovered() || response.is_pointer_button_down_on();
    let painter = ui.painter_at(rect);
    if active {
        painter.rect_filled(rect, CornerRadius::same(7), theme.bg_hover);
    }
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(13.0));
    atlas.paint_colored(
        &painter,
        icon,
        icon_rect,
        if active {
            theme.fg_primary
        } else {
            theme.fg_muted
        },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn is_reserved_app_shortcut(key: Key, mods: Modifiers) -> bool {
    if mods.ctrl && mods.shift {
        return matches!(key, Key::C | Key::V | Key::D | Key::E | Key::Tab);
    }
    if mods.ctrl && !mods.alt {
        return matches!(
            key,
            Key::T
                | Key::W
                | Key::B
                | Key::K
                | Key::F
                | Key::Tab
                | Key::Plus
                | Key::Equals
                | Key::Minus
                | Key::Num0
        );
    }
    false
}

/// xterm's modifier parameter: 1 + shift + 2·alt + 4·ctrl (so Ctrl → 5, Ctrl+Shift → 6).
fn xterm_mod(mods: Modifiers) -> u8 {
    1 + mods.shift as u8 + 2 * mods.alt as u8 + 4 * (mods.ctrl || mods.command) as u8
}

/// Arrows, Home/End, Insert/Delete and Page keys with Ctrl/Shift/Alt held, as shells expect them
/// (`ESC [ 1 ; 5 D` = Ctrl+Left, which readline and PSReadLine turn into "back one word").
fn encode_modified_nav(key: Key, mods: Modifiers) -> Option<Vec<u8>> {
    let m = xterm_mod(mods);
    if m == 1 {
        return None;
    }
    let letter = |c: char| Some(format!("\x1b[1;{m}{c}").into_bytes());
    let tilde = |n: u8| Some(format!("\x1b[{n};{m}~").into_bytes());
    match key {
        Key::ArrowUp => letter('A'),
        Key::ArrowDown => letter('B'),
        Key::ArrowRight => letter('C'),
        Key::ArrowLeft => letter('D'),
        Key::Home => letter('H'),
        Key::End => letter('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        // Ctrl+Backspace deletes the previous word, like Ctrl+W.
        Key::Backspace if mods.ctrl && !mods.alt && !mods.shift => Some(vec![0x17]),
        _ => None,
    }
}

fn encode_egui_key(key: Key, mods: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    if let Some(seq) = encode_modified_nav(key, mods) {
        return Some(seq);
    }
    let prefix_alt = mods.alt;
    let mut out = Vec::new();
    if prefix_alt {
        out.push(0x1B);
    }

    match key {
        Key::Enter => out.push(b'\r'),
        Key::Tab => {
            if mods.shift {
                out.extend_from_slice(b"\x1b[Z");
            } else {
                out.push(b'\t');
            }
        }
        Key::Backspace => out.push(0x7F),
        Key::Escape => {
            if !prefix_alt {
                out.push(0x1B);
            }
        }
        Key::ArrowUp => out.extend_from_slice(if app_cursor { b"\x1bOA" } else { b"\x1b[A" }),
        Key::ArrowDown => out.extend_from_slice(if app_cursor { b"\x1bOB" } else { b"\x1b[B" }),
        Key::ArrowRight => out.extend_from_slice(if app_cursor { b"\x1bOC" } else { b"\x1b[C" }),
        Key::ArrowLeft => out.extend_from_slice(if app_cursor { b"\x1bOD" } else { b"\x1b[D" }),
        Key::Home => out.extend_from_slice(if app_cursor { b"\x1bOH" } else { b"\x1b[H" }),
        Key::End => out.extend_from_slice(if app_cursor { b"\x1bOF" } else { b"\x1b[F" }),
        Key::Insert => out.extend_from_slice(b"\x1b[2~"),
        Key::Delete => out.extend_from_slice(b"\x1b[3~"),
        Key::PageUp => out.extend_from_slice(b"\x1b[5~"),
        Key::PageDown => out.extend_from_slice(b"\x1b[6~"),
        Key::F1 => out.extend_from_slice(b"\x1bOP"),
        Key::F2 => out.extend_from_slice(b"\x1bOQ"),
        Key::F3 => out.extend_from_slice(b"\x1bOR"),
        Key::F4 => out.extend_from_slice(b"\x1bOS"),
        Key::F5 => out.extend_from_slice(b"\x1b[15~"),
        Key::F6 => out.extend_from_slice(b"\x1b[17~"),
        Key::F7 => out.extend_from_slice(b"\x1b[18~"),
        Key::F8 => out.extend_from_slice(b"\x1b[19~"),
        Key::F9 => out.extend_from_slice(b"\x1b[20~"),
        Key::F10 => out.extend_from_slice(b"\x1b[21~"),
        Key::F11 => out.extend_from_slice(b"\x1b[23~"),
        Key::F12 => out.extend_from_slice(b"\x1b[24~"),
        _ if mods.ctrl => {
            let ctrl_byte = key_to_ctrl_byte(key)?;
            out.push(ctrl_byte);
        }
        _ if prefix_alt => {
            let ch = key_to_ascii_char(key, mods.shift)?;
            out.push(ch as u8);
        }
        _ => return None,
    }

    Some(out)
}

fn key_to_ctrl_byte(key: Key) -> Option<u8> {
    let b = match key {
        Key::A => 1,
        Key::B => 2,
        Key::C => 3,
        Key::D => 4,
        Key::E => 5,
        Key::F => 6,
        Key::G => 7,
        Key::H => 8,
        Key::I => 9,
        Key::J => 10,
        Key::K => 11,
        Key::L => 12,
        Key::M => 13,
        Key::N => 14,
        Key::O => 15,
        Key::P => 16,
        Key::Q => 17,
        Key::R => 18,
        Key::S => 19,
        Key::T => 20,
        Key::U => 21,
        Key::V => 22,
        Key::W => 23,
        Key::X => 24,
        Key::Y => 25,
        Key::Z => 26,
        Key::OpenBracket => 0x1B,
        Key::Backslash => 0x1C,
        Key::CloseBracket => 0x1D,
        _ => return None,
    };
    Some(b)
}

fn key_to_ascii_char(key: Key, shift: bool) -> Option<char> {
    let ch = match key {
        Key::A => 'a',
        Key::B => 'b',
        Key::C => 'c',
        Key::D => 'd',
        Key::E => 'e',
        Key::F => 'f',
        Key::G => 'g',
        Key::H => 'h',
        Key::I => 'i',
        Key::J => 'j',
        Key::K => 'k',
        Key::L => 'l',
        Key::M => 'm',
        Key::N => 'n',
        Key::O => 'o',
        Key::P => 'p',
        Key::Q => 'q',
        Key::R => 'r',
        Key::S => 's',
        Key::T => 't',
        Key::U => 'u',
        Key::V => 'v',
        Key::W => 'w',
        Key::X => 'x',
        Key::Y => 'y',
        Key::Z => 'z',
        Key::Num0 => '0',
        Key::Num1 => '1',
        Key::Num2 => '2',
        Key::Num3 => '3',
        Key::Num4 => '4',
        Key::Num5 => '5',
        Key::Num6 => '6',
        Key::Num7 => '7',
        Key::Num8 => '8',
        Key::Num9 => '9',
        Key::Space => ' ',
        Key::Minus => '-',
        Key::Plus => '+',
        Key::Equals => '=',
        Key::Slash => '/',
        Key::Period => '.',
        Key::Comma => ',',
        _ => return None,
    };
    Some(if shift { ch.to_ascii_uppercase() } else { ch })
}

fn extract_url_span_at(
    term: &alacritty_terminal::Term<ams_core::terminal::TermEventProxy>,
    line: Line,
    col: usize,
    cols: usize,
) -> Option<(String, usize, usize)> {
    let row = &term.grid()[line];
    let mut text = String::with_capacity(cols);
    for c in 0..cols {
        let cell = &row[Column(c)];
        if !cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            text.push(cell.c);
        } else {
            text.push(' ');
        }
    }
    for prefix in ["https://", "http://"] {
        let mut search = 0;
        while let Some(pos) = text[search..].find(prefix) {
            let abs_start = search + pos;
            let rest = &text[abs_start..];
            let end_rel = rest
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']')
                })
                .unwrap_or(rest.len());
            let abs_end = abs_start + end_rel;
            let char_start = text[..abs_start].chars().count();
            let char_end = text[..abs_end].chars().count();
            if col >= char_start && col < char_end {
                return Some((
                    text[abs_start..abs_end].to_string(),
                    char_start,
                    char_end,
                ));
            }
            search = abs_end.max(abs_start + 1);
        }
    }
    path_span(&text, col)
}

/// A file path under column `col` of a line of terminal text, with the `:line:col` suffix that
/// compilers and logs add removed. Returns the path and its first and last column.
pub fn path_span(text: &str, col: usize) -> Option<(String, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if col >= chars.len() {
        return None;
    }
    let stop = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | ',' | ';' | '=');
    if stop(chars[col]) {
        return None;
    }
    let (mut a, mut b) = (col, col + 1);
    while a > 0 && !stop(chars[a - 1]) {
        a -= 1;
    }
    while b < chars.len() && !stop(chars[b]) {
        b += 1;
    }
    let mut tok: String = chars[a..b].iter().collect();
    // Trailing punctuation, then a `:12` / `:12:5` position.
    while tok.ends_with(['.', ':', ',', '!', '?']) {
        tok.pop();
    }
    loop {
        match tok.rsplit_once(':') {
            Some((head, tail)) if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) && !head.is_empty() => {
                tok = head.to_string();
            }
            _ => break,
        }
    }
    let drive = tok.len() > 3 && tok.as_bytes()[0].is_ascii_alphabetic() && tok.as_bytes()[1] == b':' && matches!(tok.as_bytes()[2], b'\\' | b'/');
    let unixy = tok.len() > 1 && (tok.starts_with('/') && !tok.starts_with("//") || tok.starts_with("~/") || tok.starts_with("./") || tok.starts_with("../"));
    // A bare "/" or "/s" is far more likely a flag or a fraction than a path.
    let plausible = tok.matches('/').count() >= 2 || tok.contains('.') || drive || tok.starts_with("~/");
    if !(drive || unixy) || !plausible {
        return None;
    }
    let end = a + tok.chars().count();
    (col < end).then_some((tok, a, end))
}

/// Turns what was clicked in a terminal into a full path: `~/x` from the home folder, relative
/// paths from the terminal's current folder, `..` and `.` resolved.
pub fn resolve_terminal_path(raw: &str, cwd: Option<&str>, home: Option<&str>) -> Option<String> {
    let joined = if raw.starts_with('/') {
        raw.to_string()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        format!("{}/{rest}", home?.trim_end_matches('/'))
    } else {
        format!("{}/{raw}", cwd?.trim_end_matches('/'))
    };
    let mut parts: Vec<&str> = Vec::new();
    for p in joined.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            x => parts.push(x),
        }
    }
    Some(format!("/{}", parts.join("/")))
}

fn is_alt_ascii_echo(text: &str, events: &[egui::Event]) -> bool {
    let mut chars = text.chars();
    let Some(ch) = chars.next() else {
        return false;
    };
    if chars.next().is_some() {
        return false;
    }
    events.iter().any(|ev| {
        matches!(
            ev,
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if modifiers.alt
                && !modifiers.ctrl
                && key_to_ascii_char(*key, modifiers.shift) == Some(ch)
        )
    })
}

/// Shift(+Ctrl) with arrows/Home/End select text on screen instead of being sent to the shell
/// (shells print `D`/`C`... for the sequences). Full-screen apps and mouse-mode apps still get them.
fn is_kb_select_key(key: Key, mods: Modifiers, mode: TermMode) -> bool {
    mods.shift
        && !mods.alt
        && !mode.intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE)
        && matches!(
            key,
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End
        )
}

/// Where a keyboard-selection key moves the moving end of the selection.
fn kb_target<T>(term: &alacritty_terminal::term::Term<T>, head: Point, key: Key, ctrl: bool) -> Point {
    let cols = term.columns() as i32;
    let top = term.topmost_line();
    let bottom = term.bottommost_line();
    let ch = |p: Point| term.grid()[p.line][p.column].c;
    let blank = |p: Point| ch(p) == ' ' || ch(p) == '\0';
    let at = |line: Line, col: i32| Point::new(line, Column(col.clamp(0, cols - 1) as usize));
    let (mut line, mut col) = (head.line, head.column.0 as i32);
    match key {
        Key::ArrowLeft if !ctrl => {
            if col > 0 {
                col -= 1;
            } else if line > top {
                line = Line(line.0 - 1);
                col = cols - 1;
            }
        }
        Key::ArrowRight if !ctrl => {
            if col < cols {
                col += 1;
            }
        }
        Key::ArrowLeft => {
            while col > 0 && blank(at(line, col - 1)) {
                col -= 1;
            }
            while col > 0 && !blank(at(line, col - 1)) {
                col -= 1;
            }
        }
        Key::ArrowRight => {
            while col < cols && !blank(at(line, col)) {
                col += 1;
            }
            while col < cols && blank(at(line, col)) {
                col += 1;
            }
        }
        Key::ArrowUp => line = Line(line.0 - 1).max(top),
        Key::ArrowDown => line = Line(line.0 + 1).min(bottom),
        Key::Home => col = 0,
        Key::End => {
            col = 0;
            for c in (0..cols).rev() {
                if !blank(at(line, c)) {
                    col = c + 1;
                    break;
                }
            }
        }
        _ => {}
    }
    Point::new(line, Column(col.clamp(0, cols) as usize))
}

/// Extend (or start) a selection from the cursor with the keyboard.
fn keyboard_select(
    session: &Arc<SessionHandle>,
    mode: TermMode,
    view: &mut TerminalViewState,
    events: &[egui::Event],
) {
    for ev in events {
        let egui::Event::Key { key, pressed: true, modifiers, .. } = ev else {
            continue;
        };
        if !is_kb_select_key(*key, *modifiers, mode) {
            continue;
        }
        let mut term = session.terminal.term.lock();
        let (anchor, head) = match (view.kb_sel, term.selection.is_some()) {
            (Some(s), true) => s,
            _ => {
                let c = term.grid().cursor.point;
                (c, c)
            }
        };
        let head = kb_target(&term, head, *key, modifiers.ctrl);
        let cols = term.columns();
        let (end, side) = if head.column.0 >= cols {
            (Point::new(head.line, Column(cols - 1)), Side::Right)
        } else {
            (head, Side::Left)
        };
        let mut sel = Selection::new(SelectionType::Simple, anchor, Side::Left);
        sel.update(end, side);
        term.selection = Some(sel);
        view.kb_sel = Some((anchor, head));
    }
}

/// The keys that erase a selection made on the line being typed: the cursor moves to the end
/// of the selection and erases back to its start, the way the shell's own editing does.
/// `None` unless the selection sits on the cursor's row, outside full-screen programs.
fn erase_input_selection(term: &mut alacritty_terminal::Term<ams_core::terminal::TermEventProxy>, mode: TermMode, app_cursor: bool) -> Option<Vec<u8>> {
    if mode.contains(TermMode::ALT_SCREEN) {
        return None;
    }
    let range = term.selection.as_ref()?.to_range(term)?;
    let cursor = term.grid().cursor.point;
    if range.is_block || range.start.line != cursor.line || range.end.line != cursor.line {
        return None;
    }
    // Blank cells after the typed text aren't characters the shell knows about.
    let row = &term.grid()[cursor.line];
    let cols = term.columns();
    let typed_end = (0..cols).rev().find(|&c| row[Column(c)].c != ' ').map_or(0, |c| c + 1).max(cursor.column.0);
    let (start, end) = (range.start.column.0, (range.end.column.0 + 1).min(typed_end));
    if start >= end {
        return None;
    }
    // Wide characters take two cells but one key press.
    let chars = |from: usize, to: usize| (from..to).filter(|&c| !row[Column(c)].flags.contains(Flags::WIDE_CHAR_SPACER)).count();
    let here = cursor.column.0;
    let mut out = Vec::new();
    let (key, steps) = if end >= here { (Key::ArrowRight, chars(here, end)) } else { (Key::ArrowLeft, chars(end, here)) };
    for _ in 0..steps {
        out.extend(encode_egui_key(key, Modifiers::NONE, app_cursor)?);
    }
    out.extend(std::iter::repeat_n(0x7F, chars(start, end)));
    term.selection = None;
    Some(out)
}

fn process_terminal_events(
    session: &Arc<SessionHandle>,
    term_mode: TermMode,
    rows: usize,
    mods: Modifiers,
    events: &[egui::Event],
    result: &mut TerminalWidgetResult,
) {
    let app_cursor = term_mode.contains(TermMode::APP_CURSOR);
    let bracketed_paste = term_mode.contains(TermMode::BRACKETED_PASTE);

    let has_altgr_text = events.iter().any(|ev| match ev {
        egui::Event::Text(text) if !text.is_empty() && !mods.mac_cmd => {
            if mods.alt && mods.ctrl {
                true
            } else if mods.alt && !mods.ctrl {
                !is_alt_ascii_echo(text, events)
            } else {
                false
            }
        }
        _ => false,
    });

    for ev in events {
        match ev {
            egui::Event::Copy => {
                let mut term = session.terminal.term.lock();
                if let Some(txt) = term.selection_to_string()
                    && !txt.is_empty()
                {
                    result.copied_text = Some(txt);
                    term.selection = None;
                } else {
                    result.bytes_to_send.push(0x03);
                }
            }
            egui::Event::Cut => {
                let mut term = session.terminal.term.lock();
                let text = term.selection_to_string();
                if let Some(bytes) = erase_input_selection(&mut term, term_mode, app_cursor) {
                    result.copied_text = text;
                    result.bytes_to_send.extend_from_slice(&bytes);
                } else {
                    result.bytes_to_send.push(0x18);
                }
            }
            egui::Event::Paste(text) => {
                if !text.is_empty() {
                    if bracketed_paste {
                        result.bytes_to_send.extend_from_slice(b"\x1b[200~");
                        result.bytes_to_send.extend_from_slice(text.as_bytes());
                        result.bytes_to_send.extend_from_slice(b"\x1b[201~");
                    } else {
                        result.bytes_to_send.extend_from_slice(text.as_bytes());
                    }
                }
            }
            egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                if !text.is_empty() {
                    result.bytes_to_send.extend_from_slice(text.as_bytes());
                }
            }
            egui::Event::Text(text) => {
                if text.is_empty() || (mods.ctrl && !mods.alt) || mods.mac_cmd {
                    continue;
                }
                if mods.alt && !mods.ctrl && is_alt_ascii_echo(text, events) {
                    continue;
                }
                result.bytes_to_send.extend_from_slice(text.as_bytes());
            }
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                if is_reserved_app_shortcut(*key, *modifiers) {
                    if modifiers.ctrl && modifiers.shift && *key == Key::C {
                        let term = session.terminal.term.lock();
                        if let Some(txt) = term.selection_to_string()
                            && !txt.is_empty()
                        {
                            result.copied_text = Some(txt);
                        }
                    } else if modifiers.ctrl && modifiers.shift && *key == Key::V {
                        result.paste_requested = true;
                    }
                    continue;
                }

                if is_kb_select_key(*key, *modifiers, term_mode) {
                    // Handled by `keyboard_select`: extends the on-screen selection.
                    continue;
                }

                if matches!(key, Key::Backspace | Key::Delete)
                    && modifiers.is_none()
                    && let Some(bytes) = erase_input_selection(&mut session.terminal.term.lock(), term_mode, app_cursor)
                {
                    result.bytes_to_send.extend_from_slice(&bytes);
                    continue;
                }

                if modifiers.shift && *key == Key::PageUp {
                    session
                        .terminal
                        .scroll_display(Scroll::Delta((rows as i32 / 2).max(1)));
                    continue;
                }
                if modifiers.shift && *key == Key::PageDown {
                    session
                        .terminal
                        .scroll_display(Scroll::Delta(-((rows as i32 / 2).max(1))));
                    continue;
                }

                if modifiers.ctrl && !modifiers.shift && !modifiers.alt && *key == Key::C {
                    let mut term = session.terminal.term.lock();
                    if let Some(txt) = term.selection_to_string()
                        && !txt.is_empty()
                    {
                        result.copied_text = Some(txt);
                        term.selection = None;
                        continue;
                    }
                }

                if has_altgr_text
                    && modifiers.alt
                    && (key_to_ascii_char(*key, modifiers.shift).is_some()
                        || (modifiers.ctrl && key_to_ctrl_byte(*key).is_some()))
                {
                    continue;
                }

                if let Some(bytes) = encode_egui_key(*key, *modifiers, app_cursor) {
                    result.bytes_to_send.extend_from_slice(&bytes);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::selection::{Selection, SelectionType};

    use ams_core::{SessionKind, ShellType};

    fn test_session() -> Arc<SessionHandle> {
        SessionHandle::new(
            "term-test".to_string(),
            "Test".to_string(),
            SessionKind::Local {
                shell: ShellType::PowerShell,
                command: "powershell.exe".to_string(),
                cwd: None,
            },
            ShellType::PowerShell,
            80,
            24,
            1000,
            None,
        )
    }

    fn run_term_frame(
        ctx: &egui::Context,
        atlas: &mut PixelIconAtlas,
        session: &Arc<SessionHandle>,
        view_state: &mut TerminalViewState,
        theme: &AppTheme,
        raw: egui::RawInput,
        mut sidebar_edit: Option<&mut String>,
        focus_edit_now: bool,
    ) -> TerminalWidgetResult {
        atlas.ensure_loaded_pack(ctx, ams_core::IconPack::Win2kClassic);
        let mut out_res = None;
        let mut output = ctx.run_ui(raw, |ui| {
            if let Some(buf) = sidebar_edit.as_deref_mut() {
                egui::Panel::left("test_sidebar")
                    .exact_size(180.0)
                    .show(ui, |ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(buf).id(egui::Id::unique("test_filter")),
                        );
                        if focus_edit_now {
                            resp.request_focus();
                        }
                    });
            }
            egui::CentralPanel::default().show(ui, |ui| {
                let rect = ui.available_rect_before_wrap();
                let mut actions = Vec::new();
                let allow_kbd = !egui::Popup::is_any_open(ui.ctx());
                let res = render_terminal_pane(
                    ui,
                    rect,
                    atlas,
                    session,
                    view_state,
                    theme,
                    TerminalPaneOpts {
                        pane_id: 1,
                        is_split: false,
                        can_close: false,
                        font_size: 14.0,
                        is_focused: true,
                        multi_exec_active: false,
                        search_matches: &[],
                        active_search_idx: None,
                        copy_on_select: false,
                        right_click_paste: false,
                        output_settings: Some(&ams_core::AppSettings::default()),
                        allow_keyboard_capture: allow_kbd,
                        cursor_style: ams_core::CursorStyle::Bar,
                        cursor_smooth: false,
                        command_spacing: CommandSpacing::Off,
                        history: None,
                        suggest_with_tab: true,
                        recording: false,
                        reconnecting: false,
                        auto_reconnect_in_secs: None,
                        defer_resize: false,
                        solo: false,
                        broadcast_skip: false,
                        can_zoom: false,
                        zoomed: false,
                    },
                    &mut actions,
                );
                out_res = Some(res);
            });
        });
        output.textures_delta.clear();
        out_res.expect("terminal frame produced result")
    }

    /// Dev benchmark: cost of one terminal frame in the cases that matter.
    /// `cargo test --release -p ams-app frame_cost -- --ignored --nocapture`
    #[test]
    fn blank_lines_go_around_commands_without_hiding_any_row() {
        use CommandSpacing::{AroundCommands, BetweenCommands};
        let rows = |text: &str| -> Vec<RowInfo> {
            text.chars().map(|c| RowInfo { prompt: "pw".contains(c), blank: c == '.', wraps: c == 'w', continuation: c == '>' }).collect()
        };
        // p: prompt, w: prompt that wraps, o: output, >: continuation, .: empty.
        assert_eq!(row_slots(&rows("poop...."), 3, 0, BetweenCommands), [0, 1, 2, 4, 5, 6, 7, 8]);
        assert_eq!(row_slots(&rows("poop...."), 3, 0, AroundCommands), [0, 2, 3, 5, 6, 7, 8, 9]);
        assert_eq!(row_slots(&rows("wooo...."), 3, 0, AroundCommands), [0, 1, 3, 4, 5, 6, 7, 8]);
        assert_eq!(row_slots(&rows("p>o....."), 2, 0, AroundCommands), [0, 1, 3, 4, 5, 6, 7, 8]);
        assert_eq!(row_slots(&rows("po.p...."), 3, 0, BetweenCommands), [0, 1, 2, 3, 4, 5, 6, 7]);
        // A full screen: the last row stays at the bottom, and what goes off the top can be scrolled to.
        assert_eq!(row_slots(&rows("popo"), 3, 9, AroundCommands), [-3, -1, 1, 3]);
        assert_eq!(row_slots(&rows("popo"), 3, 1, AroundCommands), [-1, 0, 1, 3]);
        assert_eq!(row_slots(&rows("popo"), 3, 0, AroundCommands), [0, 1, 2, 3]);
    }

    #[test]
    #[ignore]
    fn frame_cost() {
        let theme = AppTheme::mono_ice();
        let log = |i: usize| format!("2026-01-01 12:00:00 INFO request id={i} status=200 path=/api/v1/items/{i} took=12.5ms user=\"ana\"\r\n");
        let code: String = std::iter::once("PS C:/w> cat main.rs\r\n".to_string())
            .chain((0..40).map(|i| format!("    let value_{i}: Option<&str> = map.get(\"key {i}\").copied(); // note {i}\r\n")))
            .chain(std::iter::once("PS C:/w> ".to_string()))
            .collect();
        let run = |label: &str, setup: &str, step: &dyn Fn(usize) -> String| {
            let ctx = egui::Context::default();
            let mut atlas = PixelIconAtlas::default();
            let session = test_session();
            session.terminal.resize(200, 50);
            let mut view = TerminalViewState::default();
            session.feed_output(setup.as_bytes());
            let mut ms = Vec::new();
            for i in 0..230 {
                session.feed_output(step(i).as_bytes());
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1700.0, 900.0))),
                    time: Some(i as f64 / 60.0),
                    ..Default::default()
                };
                let t = Instant::now();
                run_term_frame(&ctx, &mut atlas, &session, &mut view, &theme, raw, None, false);
                ms.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            let mut v = ms.split_off(30);
            v.sort_by(f64::total_cmp);
            eprintln!("{label:<34} p50 {:.3} ms  p95 {:.3} ms", v[v.len() / 2], v[v.len() * 95 / 100]);
        };
        let screen: String = (0..60).map(log).collect();
        run("idle repaint", &screen, &|_| String::new());
        run("log, one new line per frame", &screen, &|i| log(i + 100));
        run("log flood, a new screen per frame", &screen, &|i| (0..60).map(|k| log(i * 60 + k)).collect());
        run("typing under a cat'ed source file", &code, &|i| if i % 40 == 39 { "\u{8} \u{8}".repeat(39) } else { "x".into() });
    }

    #[test]
    fn a_row_laid_out_in_one_run_looks_like_one_laid_out_per_color() {
        let theme = AppTheme::moba_graphite();
        let font = FontId::monospace(14.0);
        let ctx = egui::Context::default();
        // Accents as combining marks, a wide character with its spacer, and gaps between colours.
        let mut cells: Vec<CellSnap> = "ab => e\u{301} != 日 x_y 12".chars().fold(Vec::new(), |mut v, ch| {
            if ch == '\u{301}' {
                v.last_mut().unwrap().zw.push(ch);
            } else {
                let i = v.len();
                v.push(CellSnap { ch, fg: theme.ansi[i / 3 % 6 + 1], plain: false, bg: None, flags: Flags::empty(), zw: Vec::new() });
            }
            v
        });
        cells[4].flags = Flags::BOLD;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let one = tinted_row(ui, &cells, &font).expect("plain row");
            let mut job = LayoutJob::default();
            job.wrap.max_width = f32::INFINITY;
            for c in &cells {
                let color = if c.flags.contains(Flags::BOLD) { brighten(c.fg) } else { c.fg };
                let text: String = std::iter::once(c.ch).chain(c.zw.iter().copied()).collect();
                job.append(&text, 0.0, TextFormat { font_id: font.clone(), color, ..Default::default() });
            }
            let many = ui.fonts_mut(|f| f.layout_job(job));
            assert_eq!(one.rows[0].visuals.mesh.vertices, many.rows[0].visuals.mesh.vertices);
            cells[0].flags = Flags::ITALIC;
            assert!(tinted_row(ui, &cells, &font).is_none());
        });
        out.textures_delta.clear();
    }

    #[test]
    fn file_output_uses_editor_colors_but_ansi_and_alternate_screen_win() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        let session = test_session();
        let mut view = TerminalViewState::default();
        let theme = AppTheme::moba_graphite();
        let frame = |atlas: &mut PixelIconAtlas, view: &mut TerminalViewState| {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
                ..Default::default()
            };
            run_term_frame(&ctx, atlas, &session, view, &theme, raw, None, false);
        };
        session.feed_output(b"$ cat app.py\r\ndef hello():\r\n\x1b[31mreturn\x1b[0m 42");
        frame(&mut atlas, &mut view);
        assert_ne!(view.snapshot[80].fg, theme.term_fg);
        assert_eq!(view.snapshot[160].fg, theme.ansi[1]);
        session.feed_output(b"\x1b[?1049h\x1b[H$ cat app.py\r\ndef hello():");
        frame(&mut atlas, &mut view);
        assert_eq!(view.snapshot[80].fg, theme.term_fg);
    }

    #[test]
    fn clicking_terminal_focuses_pane_and_subsequent_frames_still_capture_keys() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        let session = test_session();
        let mut view = TerminalViewState::default();
        let theme = AppTheme::moba_graphite();

        // Frame 0: initial layout so widget rects are registered for pointer hit-testing.
        let raw_init = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        let _ = run_term_frame(&ctx, &mut atlas, &session, &mut view, &theme, raw_init, None, false);

        // Click inside the terminal central panel.
        let click_pos = Pos2::new(320.0, 200.0);
        let mut raw_down = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        raw_down.events.push(egui::Event::PointerMoved(click_pos));
        raw_down.events.push(egui::Event::PointerButton {
            pos: click_pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        });
        let _ = run_term_frame(&ctx, &mut atlas, &session, &mut view, &theme, raw_down, None, false);

        let mut raw_up = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        raw_up.events.push(egui::Event::PointerMoved(click_pos));
        raw_up.events.push(egui::Event::PointerButton {
            pos: click_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        });
        let up_res = run_term_frame(&ctx, &mut atlas, &session, &mut view, &theme, raw_up, None, false);
        assert!(up_res.clicked);
        assert!(!ctx.text_edit_focused());
        assert!(ctx.memory(|m| m.focused().is_some()));

        // Next frame: typing must STILL reach terminal (regression guard for egui_wants_keyboard_input lockout).
        let mut raw_type = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        raw_type.events.push(egui::Event::Text("ls".to_string()));
        raw_type.events.push(egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        let typed = run_term_frame(&ctx, &mut atlas, &session, &mut view, &theme, raw_type, None, false);
        assert_eq!(typed.bytes_to_send, b"ls\r");

        // Tab must remain captured by terminal via focus lock filter even when another widget exists.
        let mut sidebar_buf = String::new();
        let mut raw_tab = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        raw_tab.events.push(egui::Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        let tab_res = run_term_frame(
            &ctx,
            &mut atlas,
            &session,
            &mut view,
            &theme,
            raw_tab,
            Some(&mut sidebar_buf),
            false,
        );
        assert_eq!(tab_res.bytes_to_send, b"\t");
        assert!(!ctx.text_edit_focused());
    }

    #[test]
    fn text_edit_blocks_terminal_until_terminal_click_reclaims_focus() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        let session = test_session();
        let mut view = TerminalViewState::default();
        let theme = AppTheme::moba_graphite();
        let mut sidebar_buf = String::new();

        // Frame 1: focus the TextEdit in the sidebar.
        let raw_focus = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        let _ = run_term_frame(
            &ctx,
            &mut atlas,
            &session,
            &mut view,
            &theme,
            raw_focus,
            Some(&mut sidebar_buf),
            true,
        );
        assert!(ctx.text_edit_focused());

        // Frame 2: while TextEdit has focus, terminal must NOT capture keys.
        let mut raw_key_while_edit = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        raw_key_while_edit.events.push(egui::Event::Text("abc".to_string()));
        let blocked = run_term_frame(
            &ctx,
            &mut atlas,
            &session,
            &mut view,
            &theme,
            raw_key_while_edit,
            Some(&mut sidebar_buf),
            false,
        );
        assert!(blocked.bytes_to_send.is_empty());

        // Frame 3 & 4: clicking the terminal pane steals focus away from TextEdit.
        let click_pos = Pos2::new(400.0, 220.0);
        let mut raw_down = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        raw_down.events.push(egui::Event::PointerMoved(click_pos));
        raw_down.events.push(egui::Event::PointerButton {
            pos: click_pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        });
        let _ = run_term_frame(
            &ctx,
            &mut atlas,
            &session,
            &mut view,
            &theme,
            raw_down,
            Some(&mut sidebar_buf),
            false,
        );

        let mut raw_up = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        raw_up.events.push(egui::Event::PointerMoved(click_pos));
        raw_up.events.push(egui::Event::PointerButton {
            pos: click_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        });
        let _ = run_term_frame(
            &ctx,
            &mut atlas,
            &session,
            &mut view,
            &theme,
            raw_up,
            Some(&mut sidebar_buf),
            false,
        );
        assert!(!ctx.text_edit_focused());

        // Frame 5: keys now go straight to terminal.
        let mut raw_after = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0))),
            ..Default::default()
        };
        raw_after.events.push(egui::Event::Text("pwd".to_string()));
        let ok = run_term_frame(
            &ctx,
            &mut atlas,
            &session,
            &mut view,
            &theme,
            raw_after,
            Some(&mut sidebar_buf),
            false,
        );
        assert_eq!(ok.bytes_to_send, b"pwd");
    }

    #[test]
    fn copy_and_cut_events_send_ctrl_c_or_copy_and_ctrl_x() {
        let session = test_session();
        session.terminal.feed_bytes(b"hello world");

        let mut res_no_sel = TerminalWidgetResult::default();
        process_terminal_events(
            &session,
            TermMode::empty(),
            24,
            Modifiers::CTRL,
            &[egui::Event::Copy, egui::Event::Cut],
            &mut res_no_sel,
        );
        assert_eq!(res_no_sel.bytes_to_send, vec![0x03, 0x18]);
        assert!(res_no_sel.copied_text.is_none());

        // With active selection, Event::Copy copies text and clears selection instead of emitting 0x03.
        {
            let mut term = session.terminal.term.lock();
            let mut sel = Selection::new(SelectionType::Simple, Point::new(Line(0), Column(0)), Side::Left);
            sel.update(Point::new(Line(0), Column(4)), Side::Right);
            term.selection = Some(sel);
        }
        let mut res_with_sel = TerminalWidgetResult::default();
        process_terminal_events(
            &session,
            TermMode::empty(),
            24,
            Modifiers::CTRL,
            &[egui::Event::Copy],
            &mut res_with_sel,
        );
        assert_eq!(res_with_sel.copied_text.as_deref(), Some("hello"));
        assert!(res_with_sel.bytes_to_send.is_empty());
        assert!(session.terminal.term.lock().selection.is_none());
    }

    #[test]
    fn deleting_a_selection_on_the_typed_line_moves_and_erases() {
        let session = test_session();
        session.terminal.feed_bytes(b"PS> git status --short");
        let select = |from: usize, to: usize| {
            let mut term = session.terminal.term.lock();
            let mut sel = Selection::new(SelectionType::Simple, Point::new(Line(0), Column(from)), Side::Left);
            sel.update(Point::new(Line(0), Column(to)), Side::Right);
            term.selection = Some(sel);
        };
        // "status " (columns 8..=14) with the cursor at the end (22): 7 left, 7 erased.
        select(8, 14);
        let mut res = TerminalWidgetResult::default();
        process_terminal_events(&session, TermMode::empty(), 24, Modifiers::NONE, &[press(Key::Backspace, Modifiers::NONE)], &mut res);
        let mut want = b"[D".repeat(7);
        want.extend([0x7F; 7]);
        assert_eq!(res.bytes_to_send, want);
        assert!(session.terminal.term.lock().selection.is_none());

        // A selection past the typed text only erases what was typed.
        select(18, 40);
        let mut res = TerminalWidgetResult::default();
        process_terminal_events(&session, TermMode::empty(), 24, Modifiers::NONE, &[egui::Event::Cut], &mut res);
        assert_eq!(res.bytes_to_send, vec![0x7F; 4]);
        assert!(res.copied_text.is_some());

        // Full-screen programs get the key itself.
        select(8, 14);
        let mut res = TerminalWidgetResult::default();
        process_terminal_events(&session, TermMode::ALT_SCREEN, 24, Modifiers::NONE, &[press(Key::Delete, Modifiers::NONE)], &mut res);
        assert_eq!(res.bytes_to_send, b"[3~");
    }

    fn press(key: Key, mods: Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: mods }
    }

    #[test]
    fn shift_arrows_select_on_screen_and_send_nothing_to_the_shell() {
        let session = test_session();
        session.terminal.feed_bytes(b"echo one two three");
        let mut view = TerminalViewState::default();
        let ctrl_shift = Modifiers { ctrl: true, shift: true, ..Default::default() };
        let shift = Modifiers { shift: true, ..Default::default() };
        let ev = [press(Key::ArrowLeft, ctrl_shift)];
        keyboard_select(&session, TermMode::empty(), &mut view, &ev);
        assert_eq!(session.terminal.term.lock().selection_to_string().as_deref(), Some("three"));
        keyboard_select(&session, TermMode::empty(), &mut view, &ev);
        assert_eq!(session.terminal.term.lock().selection_to_string().as_deref(), Some("two three"));
        keyboard_select(&session, TermMode::empty(), &mut view, &[press(Key::ArrowRight, ctrl_shift)]);
        assert_eq!(session.terminal.term.lock().selection_to_string().as_deref(), Some("three"));
        keyboard_select(&session, TermMode::empty(), &mut view, &[press(Key::Home, shift)]);
        assert_eq!(session.terminal.term.lock().selection_to_string().as_deref(), Some("echo one two three"));
        keyboard_select(&session, TermMode::empty(), &mut view, &[press(Key::End, shift)]);
        assert_eq!(session.terminal.term.lock().selection_to_string().as_deref(), None);

        // The shell must not receive anything (it would print "D").
        let mut res = TerminalWidgetResult::default();
        process_terminal_events(
            &session, TermMode::empty(), 24, ctrl_shift,
            &[press(Key::ArrowLeft, ctrl_shift), press(Key::ArrowLeft, shift)], &mut res,
        );
        assert!(res.bytes_to_send.is_empty());
        // Full-screen apps still get the sequences.
        process_terminal_events(
            &session, TermMode::ALT_SCREEN, 24, shift, &[press(Key::ArrowLeft, shift)], &mut res,
        );
        assert_eq!(res.bytes_to_send, b"\x1b[1;2D");
    }

    #[test]
    fn altgr_emits_unicode_symbol_without_escape_while_alt_shortcut_emits_esc() {
        let session = test_session();
        let alt_mods = Modifiers {
            alt: true,
            ..Default::default()
        };

        // Spanish AltGr+1 ('|'): Key::Num1 + Text("|") must emit only b"|".
        let mut altgr_res = TerminalWidgetResult::default();
        process_terminal_events(
            &session,
            TermMode::empty(),
            24,
            alt_mods,
            &[
                egui::Event::Key {
                    key: Key::Num1,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: alt_mods,
                },
                egui::Event::Text("|".to_string()),
            ],
            &mut altgr_res,
        );
        assert_eq!(altgr_res.bytes_to_send, b"|");

        // Left Alt+b (word-backward): Key::B + Text("b") must emit b"\x1bb".
        let mut meta_res = TerminalWidgetResult::default();
        process_terminal_events(
            &session,
            TermMode::empty(),
            24,
            alt_mods,
            &[
                egui::Event::Key {
                    key: Key::B,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: alt_mods,
                },
                egui::Event::Text("b".to_string()),
            ],
            &mut meta_res,
        );
        assert_eq!(meta_res.bytes_to_send, b"\x1bb");
    }

    #[test]
    fn pressing_r_on_disconnected_terminal_triggers_reconnect_without_sending_bytes() {
        let session = test_session();
        session.set_status(SessionStatus::Error("Connection lost".into()));
        let mut res = TerminalWidgetResult::default();
        let retry = super::dead_terminal_key_actions(
            &session,
            &[press(Key::R, Modifiers::NONE), egui::Event::Text("r".into())],
            false,
            24,
            &mut res,
        );
        assert!(retry);
        assert!(res.bytes_to_send.is_empty());
    }

    #[test]
    fn ctrl_r_and_in_flight_reconnect_do_not_trigger_r_retry() {
        let session = test_session();
        session.set_status(SessionStatus::Exited(None));
        let mut res = TerminalWidgetResult::default();
        assert!(!super::dead_terminal_key_actions(
            &session,
            &[press(Key::R, Modifiers::CTRL)],
            false,
            24,
            &mut res,
        ));
        assert!(!super::dead_terminal_key_actions(
            &session,
            &[press(Key::R, Modifiers::NONE)],
            true,
            24,
            &mut res,
        ));
    }
}


/// Turns Ctrl+wheel / pinch zoom into whole font-size steps.
///
/// egui reports a continuous zoom factor spread over many frames, so adjusting the font on
/// every frame made zooming race through the whole range. Here the factor is accumulated and
/// a single point is granted per ~one wheel notch; stale leftovers are dropped after a pause.
pub fn zoom_steps(ctx: &egui::Context) -> i32 {
    const STEP: f32 = 0.30; // ln(zoom) needed per 1 pt (≈ one notch of the wheel)
    let id = egui::Id::unique("ams_zoom_accumulator");
    let (zoom, now) = ctx.input(|i| (i.zoom_delta(), i.time));
    let (mut acc, last): (f32, f64) = ctx.data(|d| d.get_temp(id)).unwrap_or((0.0, now));
    if now - last > 0.35 {
        acc = 0.0;
    }
    if (zoom - 1.0).abs() < 1e-4 {
        ctx.data_mut(|d| d.insert_temp(id, (acc, last)));
        return 0;
    }
    acc += zoom.ln();
    let mut steps = 0;
    while acc >= STEP {
        acc -= STEP;
        steps += 1;
    }
    while acc <= -STEP {
        acc += STEP;
        steps -= 1;
    }
    ctx.data_mut(|d| d.insert_temp(id, (acc, now)));
    steps
}

#[cfg(test)]
mod zoom_tests {
    use super::zoom_steps;

    fn run_zoom(ctx: &egui::Context, factor: f32, time: f64) -> i32 {
        let mut out = 0;
        let raw = egui::RawInput {
            time: Some(time),
            events: vec![egui::Event::Zoom(factor)],
            ..Default::default()
        };
        let mut o = ctx.run_ui(raw, |ui| out = zoom_steps(ui.ctx()));
        o.textures_delta.clear();
        out
    }

    #[test]
    fn one_wheel_notch_is_about_one_point_not_a_runaway() {
        let ctx = egui::Context::default();
        // A notch (≈ +0.25 in ln space) spread over many small frames.
        let total: i32 = (0..20).map(|f| run_zoom(&ctx, 1.0125, f as f64 * 0.016)).sum();
        assert!(total <= 1, "one notch must not jump {total} points");
        // A long scroll accumulates proportionally.
        let long: i32 = (0..200).map(|f| run_zoom(&ctx, 1.0125, 1.0 + f as f64 * 0.016)).sum();
        assert!((6..=9).contains(&long), "got {long}");
        // Zooming out is symmetric.
        let out: i32 = (0..200).map(|f| run_zoom(&ctx, 0.9875, 10.0 + f as f64 * 0.016)).sum();
        assert!((-9..=-6).contains(&out), "got {out}");
    }
}

#[cfg(test)]
mod path_tests {
    use super::{path_span, resolve_terminal_path};

    #[test]
    fn finds_paths_in_terminal_text() {
        let line = "error in /var/log/vfr/vfr-service.log:483569: boom";
        let (p, a, b) = path_span(line, 12).unwrap();
        assert_eq!(p, "/var/log/vfr/vfr-service.log");
        assert_eq!(&line[a..b], p);
        assert_eq!(path_span("see ./src/main.rs:12:5.", 6).unwrap().0, "./src/main.rs");
        assert_eq!(path_span("cat ~/notes.txt now", 8).unwrap().0, "~/notes.txt");
        assert_eq!(path_span(r"open C:\Users\me\a.txt, please", 8).unwrap().0, r"C:\Users\me\a.txt");
        assert!(path_span("ls /s now", 4).is_none(), "a lone flag-like word is not a path");
        assert!(path_span("a / b", 2).is_none());
        assert!(path_span("http://x.com/a", 8).is_none());
        assert!(path_span("hello world", 2).is_none());
        assert!(path_span("", 0).is_none());
    }

    #[test]
    fn resolves_relative_and_home_paths() {
        assert_eq!(resolve_terminal_path("/etc/hosts", None, None).as_deref(), Some("/etc/hosts"));
        assert_eq!(resolve_terminal_path("./a/../b.txt", Some("/var/log"), None).as_deref(), Some("/var/log/b.txt"));
        assert_eq!(resolve_terminal_path("../x", Some("/var/log"), None).as_deref(), Some("/var/x"));
        assert_eq!(resolve_terminal_path("~/n.txt", None, Some("/home/me")).as_deref(), Some("/home/me/n.txt"));
        assert_eq!(resolve_terminal_path("~/n.txt", None, None), None);
        assert_eq!(resolve_terminal_path("a.txt", None, None), None);
    }
}

#[cfg(test)]
mod key_tests {
    use super::{Key, Modifiers, encode_egui_key};

    fn m(ctrl: bool, shift: bool, alt: bool) -> Modifiers {
        Modifiers { ctrl, shift, alt, ..Default::default() }
    }

    #[test]
    fn word_navigation_keys_carry_their_modifiers() {
        assert_eq!(encode_egui_key(Key::ArrowLeft, m(true, false, false), false).unwrap(), b"\x1b[1;5D");
        assert_eq!(encode_egui_key(Key::ArrowRight, m(true, false, false), true).unwrap(), b"\x1b[1;5C");
        assert_eq!(encode_egui_key(Key::ArrowLeft, m(true, true, false), false).unwrap(), b"\x1b[1;6D");
        assert_eq!(encode_egui_key(Key::ArrowLeft, m(false, false, true), false).unwrap(), b"\x1b[1;3D");
        assert_eq!(encode_egui_key(Key::Home, m(true, false, false), false).unwrap(), b"\x1b[1;5H");
        assert_eq!(encode_egui_key(Key::Delete, m(true, false, false), false).unwrap(), b"\x1b[3;5~");
        assert_eq!(encode_egui_key(Key::Backspace, m(true, false, false), false).unwrap(), vec![0x17]);
    }

    #[test]
    fn plain_arrows_are_unchanged() {
        assert_eq!(encode_egui_key(Key::ArrowLeft, Modifiers::NONE, false).unwrap(), b"\x1b[D");
        assert_eq!(encode_egui_key(Key::ArrowLeft, Modifiers::NONE, true).unwrap(), b"\x1bOD");
        assert_eq!(encode_egui_key(Key::Backspace, Modifiers::NONE, false).unwrap(), vec![0x7f]);
    }
}

#[cfg(test)]
mod elide_tests {
    use super::*;

    #[test]
    fn elide_text_edge_cases() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = FontId::monospace(14.0);
            let width_of = |s: &str| {
                ui.fonts_mut(|f| {
                    f.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE)
                        .size()
                        .x
                })
            };
            let w = width_of("hello world");

            // Already fits: returned verbatim (UTF-8 included).
            assert_eq!(elide_text(ui, "hi", &font, w * 10.0), "hi");
            assert_eq!(elide_text(ui, "héllo", &font, w * 10.0), "héllo");

            // Elided result fits, ends with the ellipsis, and is a prefix of the input.
            let max = w * 0.25;
            let s = elide_text(ui, "hello world this is long", &font, max);
            assert!(s.ends_with('…'), "{s:?}");
            assert!(width_of(&s) <= max + 0.5, "{s:?} width {} > {max}", width_of(&s));
            let body = s.strip_suffix('…').unwrap();
            assert!("hello world this is long".starts_with(body));

            // Tight width still yields just the ellipsis (never empty, never panics).
            assert_eq!(elide_text(ui, "hello", &font, 1.0), "…");

            // Empty text / non-positive width.
            assert_eq!(elide_text(ui, "", &font, 100.0), "");
            assert_eq!(elide_text(ui, "hello", &font, 0.0), "");
        });
        output.textures_delta.clear();
    }
}

#[cfg(test)]
mod highlight_map_tests {
    use super::map_char_range_to_columns;

    #[test]
    fn wide_char_highlight_mapping_accounts_for_spacers() {
        // A CJK line: wide char (base + spacer) at cols 0-1, then 'a' at col 2.
        let cells = [(false, 1), (true, 0), (false, 1)];
        // Char 0 = the wide char → columns 0..2 (base + its trailing spacer).
        assert_eq!(map_char_range_to_columns(&cells, 0, 1), Some((0, 2)));
        // Char 1 = 'a' → column 2 only (NOT the spacer).
        assert_eq!(map_char_range_to_columns(&cells, 1, 2), Some((2, 3)));
        // No match.
        assert_eq!(map_char_range_to_columns(&cells, 5, 6), None);
    }

    #[test]
    fn zerowidth_chars_advance_the_searchable_line_index() {
        // Base char + two zerowidth chars occupy one column but three char indices.
        let cells = [(false, 3), (false, 1)];
        assert_eq!(map_char_range_to_columns(&cells, 0, 1), Some((0, 1)));
        // The zerowidth chars belong to the same cell, so indices 1..3 still map to col 0.
        assert_eq!(map_char_range_to_columns(&cells, 1, 3), Some((0, 1)));
        assert_eq!(map_char_range_to_columns(&cells, 3, 4), Some((1, 2)));
    }
}
