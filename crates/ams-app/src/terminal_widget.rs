use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::CursorShape;
use ams_core::{SearchMatch, SessionHandle, ThemeName};
use egui::text::LayoutJob;
use egui::{
    Color32, FontId, Galley, Key, Modifiers, Pos2, Rect, RichText, Sense, Stroke, TextFormat, Vec2,
};

use crate::actions::AppAction;
use crate::home::icon_for_shell_type;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas, icon_button};
use crate::split_pane::{PaneId, SplitDir};
use crate::theme::AppTheme;

#[derive(Default)]
pub struct TerminalViewState {
    cached_rows: Vec<(u64, Arc<Galley>)>,
    cached_font_size: f32,
    cached_theme: Option<ThemeName>,
    cached_cols: usize,
    last_resize_dims: (u16, u16),
    last_resize_at: Option<Instant>,
    selecting: bool,
    last_click_at: Option<Instant>,
    click_streak: u8,
}

pub struct TerminalPaneOpts<'a> {
    pub pane_id: PaneId,
    pub is_split: bool,
    pub font_size: f32,
    pub is_focused: bool,
    pub multi_exec_active: bool,
    pub search_matches: &'a [SearchMatch],
    pub active_search_idx: Option<usize>,
    pub copy_on_select: bool,
    pub right_click_paste: bool,
    pub allow_keyboard_capture: bool,
}

pub struct TerminalWidgetResult {
    pub clicked: bool,
    pub resized_to: Option<(u16, u16)>,
    pub bytes_to_send: Vec<u8>,
    pub copied_text: Option<String>,
    pub paste_requested: bool,
    pub open_url: Option<String>,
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
    let mut result = TerminalWidgetResult {
        clicked: false,
        resized_to: None,
        bytes_to_send: Vec::new(),
        copied_text: None,
        paste_requested: false,
        open_url: None,
    };

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme.bg_terminal);

    // Subtle crisp pane border
    let border_color = if opts.multi_exec_active {
        theme.status_warn
    } else if opts.is_focused && opts.is_split {
        theme.accent.gamma_multiply(0.8)
    } else {
        theme.border
    };
    painter.rect_stroke(
        rect.shrink(0.5),
        0.0,
        Stroke::new(
            if (opts.is_focused && opts.is_split) || opts.multi_exec_active {
                1.5
            } else {
                1.0
            },
            border_color,
        ),
        egui::StrokeKind::Inside,
    );

    // Mini header strip when multiple split panes exist in this tab
    let mut term_rect = rect;
    if opts.is_split && rect.height() > 64.0 {
        let header_h = 22.0;
        let header_rect =
            Rect::from_min_size(rect.min, Vec2::new(rect.width(), header_h));
        painter.rect_filled(
            header_rect,
            0.0,
            if opts.is_focused {
                theme.bg_ribbon
            } else {
                theme.bg_panel
            },
        );
        painter.line_segment(
            [
                Pos2::new(header_rect.left(), header_rect.bottom()),
                Pos2::new(header_rect.right(), header_rect.bottom()),
            ],
            Stroke::new(1.0, theme.border),
        );

        ui.scope_builder(egui::UiBuilder::new().max_rect(header_rect), |ui| {
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                atlas.image(ui, icon_for_shell_type(&session.shell_type), 13.0);
                ui.label(
                    RichText::new(session.display_title())
                        .size(11.0)
                        .color(if opts.is_focused {
                            theme.fg_primary
                        } else {
                            theme.fg_muted
                        }),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(4.0);
                    if icon_button(ui, atlas, PixelIcon::Close, 11.0, "Close pane").clicked() {
                        actions.push(AppAction::ClosePane(opts.pane_id));
                    }
                    if icon_button(ui, atlas, PixelIcon::SplitV, 11.0, "Split Vertical").clicked()
                    {
                        actions.push(AppAction::SplitActivePane(SplitDir::Vertical));
                    }
                    if icon_button(ui, atlas, PixelIcon::SplitH, 11.0, "Split Horizontal")
                        .clicked()
                    {
                        actions.push(AppAction::SplitActivePane(SplitDir::Horizontal));
                    }
                });
            });
        });

        term_rect = Rect::from_min_max(
            Pos2::new(rect.min.x, rect.min.y + header_h),
            rect.max,
        );
    }

    let pad = Vec2::new(8.0, 6.0);
    let inner = term_rect.shrink2(pad);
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
    if (target_cols, target_rows) != cur_dims {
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
            if ui.button("Copy Selection").clicked() {
                let term = session.terminal.term.lock();
                if let Some(txt) = term.selection_to_string()
                    && !txt.is_empty()
                {
                    result.copied_text = Some(txt);
                }
                ui.close();
            }
            if ui.button("Paste").clicked() {
                result.paste_requested = true;
                ui.close();
            }
            ui.separator();
            if ui.button("Clear Screen").clicked() {
                actions.push(AppAction::ClearTerminal(session.id.clone()));
                ui.close();
            }
            if ui.button("Search Scrollback (Ctrl+F)").clicked() {
                actions.push(AppAction::OpenSearchOverlay);
                ui.close();
            }
            if ui.button("Export Terminal Log...").clicked() {
                actions.push(AppAction::ExportTerminalLog(session.id.clone()));
                ui.close();
            }
            ui.separator();
            if ui.button("Split Horizontal").clicked() {
                actions.push(AppAction::SplitActivePane(SplitDir::Horizontal));
                ui.close();
            }
            if ui.button("Split Vertical").clicked() {
                actions.push(AppAction::SplitActivePane(SplitDir::Vertical));
                ui.close();
            }
            if ui.button("Toggle MultiExec").clicked() {
                actions.push(AppAction::ToggleMultiExec);
                ui.close();
            }
        });
    }

    let (term_mode, display_offset, cols, rows) = {
        let mut term = session.terminal.term.lock();
        let grid = term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let display_offset = grid.display_offset();
        let mode = *term.mode();

        if (view_state.cached_font_size - opts.font_size).abs() > f32::EPSILON
            || view_state.cached_theme != Some(theme.kind)
            || view_state.cached_cols != cols
        {
            view_state.cached_rows.clear();
            view_state.cached_font_size = opts.font_size;
            view_state.cached_theme = Some(theme.kind);
            view_state.cached_cols = cols;
        }
        if view_state.cached_rows.len() != rows {
            view_state.cached_rows.resize_with(rows, || (0, empty_galley(ui)));
        }

        let pointer_pos = ui.input(|i| i.pointer.interact_pos());
        let mods = ui.input(|i| i.modifiers);

        let pos_to_cell = |pos: Pos2| -> (usize, usize, Side) {
            let rel_x = (pos.x - inner.min.x).max(0.0);
            let rel_y = (pos.y - inner.min.y).max(0.0);
            let col = ((rel_x / cell_w).floor() as usize).min(cols.saturating_sub(1));
            let row = ((rel_y / cell_h).floor() as usize).min(rows.saturating_sub(1));
            let side = if (rel_x - col as f32 * cell_w) > cell_w * 0.5 {
                Side::Right
            } else {
                Side::Left
            };
            (col, row, side)
        };

        if response.clicked() && mods.ctrl
            && let Some(pos) = pointer_pos
        {
            let (col, row, _) = pos_to_cell(pos);
            let grid_line = Line(row as i32 - display_offset as i32);
            if let Some(url) = extract_url_at(&term, grid_line, col, cols) {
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

        if response.clicked_by(egui::PointerButton::Primary) && !mods.ctrl && !view_state.selecting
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

        let mut row_cells: Vec<(char, Color32, Option<Color32>, Flags)> = Vec::with_capacity(cols);
        let grid = term.grid();

        for (vis_row, cache_slot) in view_state.cached_rows.iter_mut().enumerate().take(rows) {
            let line_i32 = vis_row as i32 - display_offset as i32;
            let grid_line = Line(line_i32);
            let row = &grid[grid_line];
            row_cells.clear();

            let mut hash: u64 = 14695981039346656037;
            let mut has_non_space = false;

            for c in 0..cols {
                let cell = &row[Column(c)];
                let (fg_c, mut bg_opt) = theme.resolve_cell_colors(cell.fg, cell.bg, cell.flags);

                let pt = Point::new(grid_line, Column(c));
                if let Some(sel_range) = selection
                    && sel_range.contains(pt)
                {
                    bg_opt = Some(theme.selection_bg);
                }

                if let Some(highlights) = line_highlights.get(&line_i32) {
                    for &(s, e, active_hit) in highlights {
                        if c >= s && c < e {
                            bg_opt = Some(if active_hit {
                                theme.status_warn.gamma_multiply(0.7)
                            } else {
                                theme.accent.gamma_multiply(0.35)
                            });
                        }
                    }
                }

                let ch = if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    ' '
                } else {
                    cell.c
                };
                if ch != ' ' {
                    has_non_space = true;
                }

                hash ^= ch as u64;
                hash = hash.wrapping_mul(1099511628211);
                hash ^= ((fg_c.r() as u64) << 24)
                    | ((fg_c.g() as u64) << 16)
                    | ((fg_c.b() as u64) << 8)
                    | (cell.flags.bits() as u64);
                hash = hash.wrapping_mul(1099511628211);

                row_cells.push((ch, fg_c, bg_opt, cell.flags));
            }

            let y = inner.min.y + vis_row as f32 * cell_h;
            let mut col_idx = 0;
            while col_idx < row_cells.len() {
                if let Some(bg_c) = row_cells[col_idx].2 {
                    let start_c = col_idx;
                    while col_idx + 1 < row_cells.len() && row_cells[col_idx + 1].2 == Some(bg_c) {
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

            if has_non_space
                || row_cells
                    .iter()
                    .any(|(_, _, _, f)| f.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT))
            {
                let (ref mut cached_hash, ref mut cached_galley) = *cache_slot;
                if *cached_hash != hash {
                    let mut job = LayoutJob::default();
                    job.wrap.max_width = f32::INFINITY;

                    let mut i = 0;
                    while i < row_cells.len() {
                        let (_, fg_c, _, flags) = row_cells[i];
                        let style_mask = flags
                            & (Flags::ITALIC | Flags::UNDERLINE | Flags::STRIKEOUT | Flags::BOLD);
                        let mut run_text = String::new();
                        while i < row_cells.len() {
                            let (ch2, fg2, _, flags2) = row_cells[i];
                            let sm2 = flags2
                                & (Flags::ITALIC
                                    | Flags::UNDERLINE
                                    | Flags::STRIKEOUT
                                    | Flags::BOLD);
                            if fg2 != fg_c || sm2 != style_mask {
                                break;
                            }
                            run_text.push(ch2);
                            i += 1;
                        }
                        let display_str = if i == row_cells.len()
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

                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    *cached_hash = hash;
                    *cached_galley = galley;
                }

                painter.galley(
                    Pos2::new(inner.min.x, y),
                    cached_galley.clone(),
                    Color32::TRANSPARENT,
                );
            }
        }

        let cur_row = cursor.point.line.0 + display_offset as i32;
        if show_cursor && cur_row >= 0 && (cur_row as usize) < rows {
            let cur_col = cursor.point.column.0.min(cols.saturating_sub(1));
            let cx = inner.min.x + cur_col as f32 * cell_w;
            let cy = inner.min.y + cur_row as f32 * cell_h;
            let cursor_rect = Rect::from_min_size(Pos2::new(cx, cy), Vec2::new(cell_w, cell_h));

            match cursor.shape {
                CursorShape::Beam => {
                    painter.rect_filled(
                        Rect::from_min_size(Pos2::new(cx, cy), Vec2::new(2.0, cell_h)),
                        0.0,
                        theme.cursor_bg,
                    );
                }
                CursorShape::Underline => {
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(cx, cy + cell_h - 2.0),
                            Vec2::new(cell_w, 2.0),
                        ),
                        0.0,
                        theme.cursor_bg,
                    );
                }
                CursorShape::HollowBlock => {
                    painter.rect_stroke(
                        cursor_rect,
                        0.0,
                        Stroke::new(1.2, theme.cursor_bg),
                        egui::StrokeKind::Inside,
                    );
                }
                CursorShape::Hidden => {}
                CursorShape::Block => {
                    if opts.is_focused {
                        painter.rect_filled(
                            cursor_rect,
                            1.0,
                            theme.cursor_bg.gamma_multiply(0.55),
                        );
                        painter.rect_stroke(
                            cursor_rect,
                            1.0,
                            Stroke::new(1.0, theme.cursor_bg),
                            egui::StrokeKind::Inside,
                        );
                    } else {
                        painter.rect_stroke(
                            cursor_rect,
                            1.0,
                            Stroke::new(1.0, theme.cursor_bg.gamma_multiply(0.7)),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }
        }

        (mode, display_offset, cols, rows)
    };

    if display_offset > 0 {
        let pill_rect = Rect::from_min_size(
            Pos2::new(inner.max.x - 90.0, inner.min.y + 4.0),
            Vec2::new(86.0, 20.0),
        );
        painter.rect_filled(pill_rect, 2.0, theme.bg_surface);
        painter.rect_stroke(
            pill_rect,
            2.0,
            Stroke::new(1.0, theme.border),
            egui::StrokeKind::Inside,
        );
        painter.text(
            pill_rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("+{display_offset} lines"),
            FontId::proportional(11.0),
            theme.accent,
        );
    }

    if response.hovered() {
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

    if opts.is_focused && opts.allow_keyboard_capture {
        let app_cursor = term_mode.contains(TermMode::APP_CURSOR);
        let bracketed_paste = term_mode.contains(TermMode::BRACKETED_PASTE);

        let events = ui.input(|i| i.events.clone());
        for ev in events {
            match ev {
                egui::Event::Copy => {
                    let term = session.terminal.term.lock();
                    if let Some(txt) = term.selection_to_string()
                        && !txt.is_empty()
                    {
                        result.copied_text = Some(txt);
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
                egui::Event::Text(text) => {
                    let mods = ui.input(|i| i.modifiers);
                    if !mods.ctrl && !mods.command && !text.is_empty() {
                        result.bytes_to_send.extend_from_slice(text.as_bytes());
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if is_reserved_app_shortcut(key, modifiers) {
                        if modifiers.ctrl && modifiers.shift && key == Key::C {
                            let term = session.terminal.term.lock();
                            if let Some(txt) = term.selection_to_string()
                                && !txt.is_empty()
                            {
                                result.copied_text = Some(txt);
                            }
                        } else if modifiers.ctrl && modifiers.shift && key == Key::V {
                            result.paste_requested = true;
                        }
                        continue;
                    }

                    if modifiers.shift && key == Key::PageUp {
                        session
                            .terminal
                            .scroll_display(Scroll::Delta((rows as i32 / 2).max(1)));
                        continue;
                    }
                    if modifiers.shift && key == Key::PageDown {
                        session
                            .terminal
                            .scroll_display(Scroll::Delta(-((rows as i32 / 2).max(1))));
                        continue;
                    }

                    if modifiers.ctrl && !modifiers.shift && !modifiers.alt && key == Key::C {
                        let mut term = session.terminal.term.lock();
                        if let Some(txt) = term.selection_to_string()
                            && !txt.is_empty()
                        {
                            result.copied_text = Some(txt);
                            term.selection = None;
                            continue;
                        }
                    }

                    if let Some(bytes) = encode_egui_key(key, modifiers, app_cursor) {
                        result.bytes_to_send.extend_from_slice(&bytes);
                    }
                }
                _ => {}
            }
        }
    }

    let _ = cols;
    result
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

fn empty_galley(ui: &egui::Ui) -> Arc<Galley> {
    ui.fonts_mut(|f| f.layout_no_wrap(String::new(), FontId::monospace(14.0), Color32::TRANSPARENT))
}

fn brighten(c: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        c.r().saturating_add(24),
        c.g().saturating_add(24),
        c.b().saturating_add(24),
        c.a(),
    )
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

fn encode_egui_key(key: Key, mods: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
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

fn extract_url_at(
    term: &alacritty_terminal::Term<ams_core::terminal::TermEventProxy>,
    line: Line,
    col: usize,
    cols: usize,
) -> Option<String> {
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
                return Some(text[abs_start..abs_end].to_string());
            }
            search = abs_end.max(abs_start + 1);
        }
    }
    None
}
