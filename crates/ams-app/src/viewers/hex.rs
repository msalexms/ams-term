//! Bytes of a binary file as offset, hex and text columns.

use egui::{Color32, CornerRadius, FontId, Key, Modifiers, Pos2, Rect, Sense, Ui, Vec2};

use crate::theme::AppTheme;

/// Most bytes loaded into the viewer; bigger files show their start.
pub const MAX_HEX_BYTES: usize = 64 * 1024 * 1024;
const ROW_BYTES: usize = 16;

/// A read-only view of a file's bytes with a byte selection.
pub struct HexView {
    bytes: Vec<u8>,
    /// Size of the whole file; more than `bytes.len()` when only its start was loaded.
    total: u64,
    /// Selected bytes: where the selection started and where it ends (inclusive).
    anchor: usize,
    cursor: usize,
    selecting: bool,
    goto: String,
    goto_error: bool,
    scroll_to: Option<usize>,
}

impl HexView {
    pub fn new(bytes: Vec<u8>, total: u64) -> Self {
        Self { bytes, total, anchor: 0, cursor: 0, selecting: false, goto: String::new(), goto_error: false, scroll_to: None }
    }

    /// The bytes held, which are the whole file unless [`Self::truncated`].
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn truncated(&self) -> bool {
        (self.bytes.len() as u64) < self.total
    }

    fn selection(&self) -> (usize, usize) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }

    /// Short text for the status bar: where the cursor is, its value, the selection.
    pub fn status(&self) -> String {
        if self.bytes.is_empty() {
            return "Empty file".into();
        }
        let (a, b) = self.selection();
        let v = self.bytes[self.cursor];
        let mut s = format!("Offset 0x{:X} ({})  ·  0x{v:02X} = {v}", self.cursor, self.cursor);
        if b > a {
            s.push_str(&format!("  ·  {} bytes selected", b - a + 1));
        }
        if self.truncated() {
            s.push_str(&format!("  ·  first {} MB shown", MAX_HEX_BYTES / (1024 * 1024)));
        }
        s
    }

    /// Draws the view in `ui`; it fills the space it is given.
    pub fn show(&mut self, ui: &mut Ui, theme: &AppTheme) {
        let font = FontId::monospace(12.5);
        let cw = ui.ctx().fonts_mut(|f| f.glyph_width(&font, '0'));
        let row_h = (font.size * 1.45).round();
        let rows = self.bytes.len().div_ceil(ROW_BYTES).max(1);
        let offset_digits = format!("{:X}", self.total.max(1) - 1).len().max(8);

        self.toolbar(ui, theme);
        ui.add_space(4.0);

        let (keys_here, copy) = ui.input_mut(|i| {
            let here = i.pointer.hover_pos().is_some_and(|p| ui.max_rect().contains(p));
            (here, here && i.consume_key(Modifiers::COMMAND, Key::C))
        });
        if keys_here {
            self.keyboard(ui, rows);
        }
        if copy {
            let (a, b) = self.selection();
            let hex: Vec<String> = self.bytes[a..=b].iter().map(|v| format!("{v:02X}")).collect();
            ui.ctx().copy_text(hex.join(" "));
        }

        // Columns: offset | 16 hex bytes (a gap after 8) | the same bytes as text.
        let x_hex = (offset_digits as f32 + 2.0) * cw;
        let hex_x = |i: usize| x_hex + (i as f32 * 3.0 + if i >= 8 { 1.0 } else { 0.0 }) * cw;
        let x_text = hex_x(ROW_BYTES) + 1.5 * cw;
        let width = x_text + ROW_BYTES as f32 * cw + cw;

        let mut area = egui::ScrollArea::both().auto_shrink([false, false]).id_salt("hex_view");
        if let Some(at) = self.scroll_to.take() {
            let row = at / ROW_BYTES;
            let visible = ui.available_height();
            area = area.vertical_scroll_offset((row as f32 * row_h - visible / 2.0).max(0.0));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        area.show_rows(ui, row_h, rows, |ui, range| {
            // `show_rows` already starts at the first row of `range`.
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(width + 8.0, range.len() as f32 * row_h), Sense::click_and_drag());
            let (top, left) = (rect.top(), rect.left() + 8.0);
            let (sel_a, sel_b) = self.selection();
            let sel_fill = theme.accent.gamma_multiply(0.35);
            let painter = ui.painter();
            for row in range.clone() {
                let y = top + (row - range.start) as f32 * row_h;
                let start = row * ROW_BYTES;
                if row % 2 == 1 {
                    painter.rect_filled(Rect::from_min_size(Pos2::new(left - 6.0, y), Vec2::new(width + 4.0, row_h)), CornerRadius::ZERO, theme.fg_primary.gamma_multiply(0.025));
                }
                painter.text(Pos2::new(left, y + row_h / 2.0), egui::Align2::LEFT_CENTER, format!("{start:0offset_digits$X}"), font.clone(), theme.fg_muted);
                for i in 0..ROW_BYTES {
                    let idx = start + i;
                    let Some(&v) = self.bytes.get(idx) else { break };
                    let hx = left + hex_x(i);
                    let tx = left + x_text + i as f32 * cw;
                    if idx >= sel_a && idx <= sel_b {
                        painter.rect_filled(Rect::from_min_size(Pos2::new(hx - 1.0, y + 1.0), Vec2::new(2.0 * cw + 2.0, row_h - 2.0)), CornerRadius::same(2), sel_fill);
                        painter.rect_filled(Rect::from_min_size(Pos2::new(tx, y + 1.0), Vec2::new(cw, row_h - 2.0)), CornerRadius::same(2), sel_fill);
                    }
                    let ink = byte_color(v, theme);
                    painter.text(Pos2::new(hx, y + row_h / 2.0), egui::Align2::LEFT_CENTER, format!("{v:02X}"), font.clone(), ink);
                    let ch = if (0x20..0x7f).contains(&v) { v as char } else { '·' };
                    painter.text(Pos2::new(tx, y + row_h / 2.0), egui::Align2::LEFT_CENTER, ch.to_string(), font.clone(), ink);
                }
            }
            // Clicks and drags pick bytes in either column.
            let hit = |p: Pos2| -> Option<usize> {
                let row = range.start + ((p.y - top) / row_h).floor().max(0.0) as usize;
                let x = p.x - left;
                let col = if x >= x_text - 0.5 * cw {
                    ((x - x_text) / cw).floor()
                } else {
                    let rel = x - x_hex;
                    let gap = if rel >= hex_x(8) - x_hex - 0.5 * cw { cw } else { 0.0 };
                    ((rel - gap) / (3.0 * cw)).floor()
                };
                let col = col.clamp(0.0, (ROW_BYTES - 1) as f32) as usize;
                Some((row * ROW_BYTES + col).min(self.bytes.len().saturating_sub(1)))
            };
            if let Some(p) = resp.interact_pointer_pos().filter(|_| !self.bytes.is_empty())
                && let Some(idx) = hit(p)
            {
                if resp.drag_started() || resp.clicked() {
                    if !ui.input(|i| i.modifiers.shift) {
                        self.anchor = idx;
                    }
                    self.selecting = true;
                }
                if self.selecting {
                    self.cursor = idx;
                }
            }
            if !resp.is_pointer_button_down_on() {
                self.selecting = false;
            }
        });
    }

    fn toolbar(&mut self, ui: &mut Ui, theme: &AppTheme) {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(egui::RichText::new("Go to offset").size(11.5).color(theme.fg_muted));
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.goto)
                    .desired_width(110.0)
                    .hint_text("0x1F40 or 8000")
                    .font(FontId::monospace(12.0))
                    .text_color(if self.goto_error { theme.status_err } else { theme.fg_primary }),
            );
            if edit.changed() {
                self.goto_error = false;
            }
            if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                match parse_offset(&self.goto) {
                    Some(off) if (off as usize) < self.bytes.len() => {
                        self.anchor = off as usize;
                        self.cursor = off as usize;
                        self.scroll_to = Some(off as usize);
                    }
                    _ => self.goto_error = true,
                }
            }
            ui.add_space(10.0);
            ui.label(egui::RichText::new("Ctrl+C copies the selection as hex").size(11.0).color(theme.fg_muted.gamma_multiply(0.8)));
        });
    }

    fn keyboard(&mut self, ui: &Ui, rows: usize) {
        if self.bytes.is_empty() || ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let last = self.bytes.len() - 1;
        let page = 16 * ROW_BYTES;
        let (moved, shift) = ui.input(|i| {
            let mut to = None;
            if i.key_pressed(Key::ArrowRight) {
                to = Some((self.cursor + 1).min(last));
            } else if i.key_pressed(Key::ArrowLeft) {
                to = Some(self.cursor.saturating_sub(1));
            } else if i.key_pressed(Key::ArrowDown) {
                to = Some((self.cursor + ROW_BYTES).min(last));
            } else if i.key_pressed(Key::ArrowUp) {
                to = Some(self.cursor.saturating_sub(ROW_BYTES));
            } else if i.key_pressed(Key::PageDown) {
                to = Some((self.cursor + page).min(last));
            } else if i.key_pressed(Key::PageUp) {
                to = Some(self.cursor.saturating_sub(page));
            } else if i.key_pressed(Key::Home) {
                to = Some(if i.modifiers.command { 0 } else { self.cursor - self.cursor % ROW_BYTES });
            } else if i.key_pressed(Key::End) {
                to = Some(if i.modifiers.command { last } else { (self.cursor - self.cursor % ROW_BYTES + ROW_BYTES - 1).min(last) });
            }
            (to, i.modifiers.shift)
        });
        let _ = rows;
        if let Some(to) = moved {
            self.cursor = to;
            if !shift {
                self.anchor = to;
            }
            self.scroll_to = Some(to);
        }
    }
}

/// `0x1F40`, `1F40h` or `8000`.
fn parse_offset(s: &str) -> Option<u64> {
    let s = s.trim().replace(['_', ' '], "");
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).or_else(|| s.strip_suffix(['h', 'H'])) {
        return u64::from_str_radix(h, 16).ok();
    }
    s.parse().ok()
}

/// Zero bytes fade, printable text is plain, the rest is tinted, so structure shows at a glance.
fn byte_color(v: u8, theme: &AppTheme) -> Color32 {
    match v {
        0 => theme.fg_muted.gamma_multiply(0.55),
        0x20..=0x7e => theme.fg_primary,
        0xff => theme.status_warn,
        _ => theme.accent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolled_down_the_rows_still_fill_the_view() {
        let ctx = egui::Context::default();
        let theme = AppTheme::mono_ice();
        let mut v = HexView::new(vec![0x41; 64 * 1024], 64 * 1024);
        v.scroll_to = Some(32 * 1024);
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0))), ..Default::default() };
        for _ in 0..2 {
            let mut out = ctx.run_ui(input(), |ui| v.show(ui, &theme));
            out.textures_delta.clear();
            let ys: Vec<f32> = out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "41" => Some(t.pos.y),
                _ => None,
            }).collect();
            let (lo, hi) = ys.iter().fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(*y), b.max(*y)));
            assert!(lo < 80.0 && hi > 560.0, "rows from {lo} to {hi}");
        }
    }

    #[test]
    fn offsets_parse_in_hex_or_decimal() {
        assert_eq!(parse_offset("0x1F40"), Some(0x1F40));
        assert_eq!(parse_offset("1f40h"), Some(0x1F40));
        assert_eq!(parse_offset(" 8000 "), Some(8000));
        assert_eq!(parse_offset("zz"), None);
        let v = HexView::new(vec![0x41, 0, 0xff], 10);
        assert!(v.truncated());
        assert!(v.status().starts_with("Offset 0x0 (0)  ·  0x41 = 65"));
    }
}
