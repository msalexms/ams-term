use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use ams_core::ThemeName;
use egui::Color32;

#[derive(Debug, Clone)]
pub struct AppTheme {
    pub kind: ThemeName,
    pub is_dark: bool,
    pub bg_window: Color32,
    pub bg_panel: Color32,
    pub bg_surface: Color32,
    pub bg_hover: Color32,
    pub bg_terminal: Color32,
    pub fg_primary: Color32,
    pub fg_muted: Color32,
    pub accent: Color32,
    pub accent_secondary: Color32,
    pub border: Color32,
    pub status_ok: Color32,
    pub status_warn: Color32,
    pub status_err: Color32,
    pub cursor_bg: Color32,
    pub selection_bg: Color32,
    pub ansi: [Color32; 16],
}

impl AppTheme {
    pub fn from_name(name: ThemeName) -> Self {
        match name {
            ThemeName::Obsidian => Self::obsidian(),
            ThemeName::TokyoNight => Self::tokyo_night(),
            ThemeName::MobaDark => Self::moba_dark(),
            ThemeName::PaperLight => Self::paper_light(),
        }
    }

    pub fn obsidian() -> Self {
        Self {
            kind: ThemeName::Obsidian,
            is_dark: true,
            bg_window: Color32::from_rgb(13, 17, 23),
            bg_panel: Color32::from_rgb(17, 22, 30),
            bg_surface: Color32::from_rgb(26, 33, 46),
            bg_hover: Color32::from_rgb(35, 45, 62),
            bg_terminal: Color32::from_rgb(11, 14, 20),
            fg_primary: Color32::from_rgb(230, 237, 243),
            fg_muted: Color32::from_rgb(139, 148, 158),
            accent: Color32::from_rgb(56, 189, 248),
            accent_secondary: Color32::from_rgb(192, 132, 252),
            border: Color32::from_rgb(38, 48, 64),
            status_ok: Color32::from_rgb(52, 211, 153),
            status_warn: Color32::from_rgb(251, 191, 36),
            status_err: Color32::from_rgb(248, 113, 113),
            cursor_bg: Color32::from_rgb(56, 189, 248),
            selection_bg: Color32::from_rgba_unmultiplied(56, 189, 248, 72),
            ansi: [
                Color32::from_rgb(24, 29, 38),    // Black
                Color32::from_rgb(248, 113, 113), // Red
                Color32::from_rgb(74, 222, 128),  // Green
                Color32::from_rgb(250, 204, 21),  // Yellow
                Color32::from_rgb(96, 165, 250),  // Blue
                Color32::from_rgb(192, 132, 252), // Magenta
                Color32::from_rgb(34, 211, 238),  // Cyan
                Color32::from_rgb(203, 213, 225), // White
                Color32::from_rgb(100, 116, 139), // BrightBlack
                Color32::from_rgb(252, 165, 165), // BrightRed
                Color32::from_rgb(134, 239, 172), // BrightGreen
                Color32::from_rgb(253, 224, 71),  // BrightYellow
                Color32::from_rgb(147, 197, 253), // BrightBlue
                Color32::from_rgb(216, 180, 254), // BrightMagenta
                Color32::from_rgb(103, 232, 249), // BrightCyan
                Color32::from_rgb(248, 250, 252), // BrightWhite
            ],
        }
    }

    pub fn tokyo_night() -> Self {
        Self {
            kind: ThemeName::TokyoNight,
            is_dark: true,
            bg_window: Color32::from_rgb(22, 22, 30),
            bg_panel: Color32::from_rgb(26, 27, 38),
            bg_surface: Color32::from_rgb(36, 40, 59),
            bg_hover: Color32::from_rgb(47, 51, 77),
            bg_terminal: Color32::from_rgb(26, 27, 38),
            fg_primary: Color32::from_rgb(192, 202, 245),
            fg_muted: Color32::from_rgb(86, 95, 137),
            accent: Color32::from_rgb(122, 162, 247),
            accent_secondary: Color32::from_rgb(187, 154, 247),
            border: Color32::from_rgb(41, 46, 66),
            status_ok: Color32::from_rgb(158, 206, 106),
            status_warn: Color32::from_rgb(224, 175, 104),
            status_err: Color32::from_rgb(247, 118, 142),
            cursor_bg: Color32::from_rgb(125, 207, 255),
            selection_bg: Color32::from_rgba_unmultiplied(122, 162, 247, 72),
            ansi: [
                Color32::from_rgb(21, 22, 30),
                Color32::from_rgb(247, 118, 142),
                Color32::from_rgb(158, 206, 106),
                Color32::from_rgb(224, 175, 104),
                Color32::from_rgb(122, 162, 247),
                Color32::from_rgb(187, 154, 247),
                Color32::from_rgb(125, 207, 255),
                Color32::from_rgb(169, 177, 214),
                Color32::from_rgb(65, 72, 104),
                Color32::from_rgb(255, 137, 157),
                Color32::from_rgb(158, 206, 106),
                Color32::from_rgb(240, 198, 116),
                Color32::from_rgb(137, 180, 250),
                Color32::from_rgb(203, 166, 247),
                Color32::from_rgb(137, 220, 235),
                Color32::from_rgb(213, 220, 248),
            ],
        }
    }

    pub fn moba_dark() -> Self {
        Self {
            kind: ThemeName::MobaDark,
            is_dark: true,
            bg_window: Color32::from_rgb(22, 28, 36),
            bg_panel: Color32::from_rgb(29, 36, 46),
            bg_surface: Color32::from_rgb(40, 50, 64),
            bg_hover: Color32::from_rgb(52, 64, 82),
            bg_terminal: Color32::from_rgb(14, 19, 25),
            fg_primary: Color32::from_rgb(228, 234, 242),
            fg_muted: Color32::from_rgb(142, 156, 176),
            accent: Color32::from_rgb(59, 158, 238),
            accent_secondary: Color32::from_rgb(217, 70, 239),
            border: Color32::from_rgb(50, 62, 78),
            status_ok: Color32::from_rgb(64, 196, 128),
            status_warn: Color32::from_rgb(245, 180, 65),
            status_err: Color32::from_rgb(239, 98, 98),
            cursor_bg: Color32::from_rgb(96, 185, 255),
            selection_bg: Color32::from_rgba_unmultiplied(59, 158, 238, 76),
            ansi: Self::obsidian().ansi,
        }
    }

    pub fn paper_light() -> Self {
        Self {
            kind: ThemeName::PaperLight,
            is_dark: false,
            bg_window: Color32::from_rgb(244, 246, 249),
            bg_panel: Color32::from_rgb(235, 239, 245),
            bg_surface: Color32::from_rgb(224, 230, 238),
            bg_hover: Color32::from_rgb(210, 218, 228),
            bg_terminal: Color32::from_rgb(252, 253, 255),
            fg_primary: Color32::from_rgb(24, 30, 41),
            fg_muted: Color32::from_rgb(94, 106, 125),
            accent: Color32::from_rgb(2, 132, 199),
            accent_secondary: Color32::from_rgb(147, 51, 234),
            border: Color32::from_rgb(203, 213, 225),
            status_ok: Color32::from_rgb(16, 145, 90),
            status_warn: Color32::from_rgb(202, 138, 4),
            status_err: Color32::from_rgb(220, 38, 38),
            cursor_bg: Color32::from_rgb(2, 132, 199),
            selection_bg: Color32::from_rgba_unmultiplied(2, 132, 199, 55),
            ansi: [
                Color32::from_rgb(30, 41, 59),
                Color32::from_rgb(200, 40, 41),
                Color32::from_rgb(36, 138, 61),
                Color32::from_rgb(180, 110, 0),
                Color32::from_rgb(29, 100, 210),
                Color32::from_rgb(137, 63, 190),
                Color32::from_rgb(14, 116, 144),
                Color32::from_rgb(100, 116, 139),
                Color32::from_rgb(71, 85, 105),
                Color32::from_rgb(225, 60, 60),
                Color32::from_rgb(45, 165, 80),
                Color32::from_rgb(205, 130, 10),
                Color32::from_rgb(55, 130, 235),
                Color32::from_rgb(165, 85, 220),
                Color32::from_rgb(20, 150, 180),
                Color32::from_rgb(15, 23, 42),
            ],
        }
    }

    pub fn apply_egui_visuals(&self, ctx: &egui::Context) {
        let mut visuals = if self.is_dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.panel_fill = self.bg_panel;
        visuals.window_fill = self.bg_window;
        visuals.faint_bg_color = self.bg_surface;
        visuals.extreme_bg_color = self.bg_terminal;
        visuals.selection.bg_fill = self.accent.gamma_multiply(0.32);
        visuals.selection.stroke = egui::Stroke::new(1.0, self.accent);
        visuals.widgets.noninteractive.bg_fill = self.bg_panel;
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, self.border);
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, self.fg_primary);
        visuals.widgets.inactive.bg_fill = self.bg_surface;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, self.border);
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, self.fg_primary);
        visuals.widgets.hovered.bg_fill = self.bg_hover;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, self.accent);
        visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, self.fg_primary);
        visuals.widgets.active.bg_fill = self.accent.gamma_multiply(0.28);
        visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, self.accent);
        visuals.window_stroke = egui::Stroke::new(1.0, self.border);
        ctx.set_visuals(visuals);
    }

    pub fn resolve_color(&self, color: Color, is_fg: bool) -> Color32 {
        match color {
            Color::Spec(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            Color::Indexed(idx) => self.resolve_indexed(idx),
            Color::Named(named) => match named {
                NamedColor::Black => self.ansi[0],
                NamedColor::Red => self.ansi[1],
                NamedColor::Green => self.ansi[2],
                NamedColor::Yellow => self.ansi[3],
                NamedColor::Blue => self.ansi[4],
                NamedColor::Magenta => self.ansi[5],
                NamedColor::Cyan => self.ansi[6],
                NamedColor::White => self.ansi[7],
                NamedColor::BrightBlack => self.ansi[8],
                NamedColor::BrightRed => self.ansi[9],
                NamedColor::BrightGreen => self.ansi[10],
                NamedColor::BrightYellow => self.ansi[11],
                NamedColor::BrightBlue => self.ansi[12],
                NamedColor::BrightMagenta => self.ansi[13],
                NamedColor::BrightCyan => self.ansi[14],
                NamedColor::BrightWhite => self.ansi[15],
                NamedColor::Foreground | NamedColor::BrightForeground => self.fg_primary,
                NamedColor::DimForeground => self.fg_muted,
                NamedColor::Background => self.bg_terminal,
                NamedColor::Cursor => self.cursor_bg,
                NamedColor::DimBlack => dim_color(self.ansi[0]),
                NamedColor::DimRed => dim_color(self.ansi[1]),
                NamedColor::DimGreen => dim_color(self.ansi[2]),
                NamedColor::DimYellow => dim_color(self.ansi[3]),
                NamedColor::DimBlue => dim_color(self.ansi[4]),
                NamedColor::DimMagenta => dim_color(self.ansi[5]),
                NamedColor::DimCyan => dim_color(self.ansi[6]),
                NamedColor::DimWhite => dim_color(self.ansi[7]),
                _ => {
                    if is_fg {
                        self.fg_primary
                    } else {
                        self.bg_terminal
                    }
                }
            },
        }
    }

    fn resolve_indexed(&self, idx: u8) -> Color32 {
        if idx < 16 {
            return self.ansi[idx as usize];
        }
        if idx < 232 {
            let v = idx - 16;
            let r = v / 36;
            let g = (v % 36) / 6;
            let b = v % 6;
            let comp = |c: u8| if c == 0 { 0 } else { 55 + c * 40 };
            return Color32::from_rgb(comp(r), comp(g), comp(b));
        }
        let gray = 8 + (idx - 232) * 10;
        Color32::from_rgb(gray, gray, gray)
    }

    pub fn resolve_cell_colors(
        &self,
        fg: Color,
        bg: Color,
        flags: Flags,
    ) -> (Color32, Option<Color32>) {
        let mut fg_c = self.resolve_color(fg, true);
        let mut bg_opt = match bg {
            Color::Named(NamedColor::Background) => None,
            other => Some(self.resolve_color(other, false)),
        };
        if flags.contains(Flags::DIM) {
            fg_c = dim_color(fg_c);
        }
        if flags.contains(Flags::INVERSE) {
            let new_fg = bg_opt.unwrap_or(self.bg_terminal);
            let new_bg = fg_c;
            fg_c = new_fg;
            bg_opt = Some(new_bg);
        }
        if flags.contains(Flags::HIDDEN) {
            fg_c = bg_opt.unwrap_or(self.bg_terminal);
        }
        (fg_c, bg_opt)
    }
}

fn dim_color(c: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c.r() as u16 * 2 / 3) as u8,
        (c.g() as u16 * 2 / 3) as u8,
        (c.b() as u16 * 2 / 3) as u8,
        c.a(),
    )
}
