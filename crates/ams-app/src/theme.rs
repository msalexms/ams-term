use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use ams_core::ThemeName;
use egui::{Color32, CornerRadius, Stroke};

#[derive(Debug, Clone)]
pub struct AppTheme {
    pub kind: ThemeName,
    pub is_dark_ui: bool,
    pub is_dark_term: bool,
    pub bg_ribbon: Color32,
    pub bg_rail: Color32,
    pub bg_panel: Color32,
    pub bg_surface: Color32,
    pub bg_hover: Color32,
    pub bg_terminal: Color32,
    pub tab_active_bg: Color32,
    pub tab_inactive_bg: Color32,
    pub fg_primary: Color32,
    pub fg_muted: Color32,
    pub term_fg: Color32,
    pub term_muted: Color32,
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
            ThemeName::MobaGraphite => Self::moba_graphite(),
            ThemeName::MobaClassic => Self::moba_classic(),
            ThemeName::CarbonMono => Self::carbon_mono(),
            ThemeName::PaperLight => Self::paper_light(),
        }
    }

    /// Neutral charcoal-graphite desktop UI + pure deep charcoal terminal (zero AI blue cast).
    pub fn moba_graphite() -> Self {
        Self {
            kind: ThemeName::MobaGraphite,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(39, 39, 41),
            bg_rail: Color32::from_rgb(28, 28, 30),
            bg_panel: Color32::from_rgb(33, 33, 35),
            bg_surface: Color32::from_rgb(47, 47, 50),
            bg_hover: Color32::from_rgb(60, 60, 64),
            bg_terminal: Color32::from_rgb(17, 17, 18),
            tab_active_bg: Color32::from_rgb(17, 17, 18),
            tab_inactive_bg: Color32::from_rgb(33, 33, 35),
            fg_primary: Color32::from_rgb(228, 228, 230),
            fg_muted: Color32::from_rgb(148, 148, 152),
            term_fg: Color32::from_rgb(228, 228, 230),
            term_muted: Color32::from_rgb(138, 138, 142),
            accent: Color32::from_rgb(224, 145, 50),
            accent_secondary: Color32::from_rgb(63, 185, 80),
            border: Color32::from_rgb(56, 56, 60),
            status_ok: Color32::from_rgb(63, 185, 80),
            status_warn: Color32::from_rgb(224, 145, 50),
            status_err: Color32::from_rgb(224, 82, 82),
            cursor_bg: Color32::from_rgb(224, 145, 50),
            selection_bg: Color32::from_rgba_unmultiplied(224, 145, 50, 64),
            ansi: Self::dark_ansi(),
        }
    }

    /// Authentic MobaXterm signature look: crisp neutral silver-gray chrome + pure dark terminal.
    pub fn moba_classic() -> Self {
        Self {
            kind: ThemeName::MobaClassic,
            is_dark_ui: false,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(236, 236, 238),
            bg_rail: Color32::from_rgb(222, 222, 225),
            bg_panel: Color32::from_rgb(242, 242, 244),
            bg_surface: Color32::from_rgb(255, 255, 255),
            bg_hover: Color32::from_rgb(218, 218, 222),
            bg_terminal: Color32::from_rgb(18, 18, 19),
            tab_active_bg: Color32::from_rgb(18, 18, 19),
            tab_inactive_bg: Color32::from_rgb(226, 226, 229),
            fg_primary: Color32::from_rgb(30, 30, 32),
            fg_muted: Color32::from_rgb(98, 98, 104),
            term_fg: Color32::from_rgb(230, 230, 232),
            term_muted: Color32::from_rgb(142, 142, 148),
            accent: Color32::from_rgb(206, 118, 22),
            accent_secondary: Color32::from_rgb(29, 142, 68),
            border: Color32::from_rgb(196, 196, 200),
            status_ok: Color32::from_rgb(29, 142, 68),
            status_warn: Color32::from_rgb(206, 118, 22),
            status_err: Color32::from_rgb(204, 48, 48),
            cursor_bg: Color32::from_rgb(224, 145, 50),
            selection_bg: Color32::from_rgba_unmultiplied(224, 145, 50, 68),
            ansi: Self::dark_ansi(),
        }
    }

    /// Ultra-minimalist matte black and steel chrome.
    pub fn carbon_mono() -> Self {
        Self {
            kind: ThemeName::CarbonMono,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(22, 22, 23),
            bg_rail: Color32::from_rgb(15, 15, 16),
            bg_panel: Color32::from_rgb(18, 18, 19),
            bg_surface: Color32::from_rgb(32, 32, 34),
            bg_hover: Color32::from_rgb(44, 44, 47),
            bg_terminal: Color32::from_rgb(10, 10, 10),
            tab_active_bg: Color32::from_rgb(10, 10, 10),
            tab_inactive_bg: Color32::from_rgb(22, 22, 23),
            fg_primary: Color32::from_rgb(218, 218, 220),
            fg_muted: Color32::from_rgb(130, 130, 134),
            term_fg: Color32::from_rgb(224, 224, 226),
            term_muted: Color32::from_rgb(122, 122, 128),
            accent: Color32::from_rgb(192, 192, 198),
            accent_secondary: Color32::from_rgb(63, 185, 80),
            border: Color32::from_rgb(42, 42, 45),
            status_ok: Color32::from_rgb(63, 185, 80),
            status_warn: Color32::from_rgb(224, 145, 50),
            status_err: Color32::from_rgb(224, 82, 82),
            cursor_bg: Color32::from_rgb(218, 218, 220),
            selection_bg: Color32::from_rgba_unmultiplied(210, 210, 216, 56),
            ansi: Self::dark_ansi(),
        }
    }

    pub fn paper_light() -> Self {
        Self {
            kind: ThemeName::PaperLight,
            is_dark_ui: false,
            is_dark_term: false,
            bg_ribbon: Color32::from_rgb(236, 236, 238),
            bg_rail: Color32::from_rgb(224, 224, 227),
            bg_panel: Color32::from_rgb(244, 244, 246),
            bg_surface: Color32::from_rgb(255, 255, 255),
            bg_hover: Color32::from_rgb(222, 222, 226),
            bg_terminal: Color32::from_rgb(252, 252, 252),
            tab_active_bg: Color32::from_rgb(252, 252, 252),
            tab_inactive_bg: Color32::from_rgb(228, 228, 231),
            fg_primary: Color32::from_rgb(28, 28, 30),
            fg_muted: Color32::from_rgb(104, 104, 110),
            term_fg: Color32::from_rgb(28, 28, 30),
            term_muted: Color32::from_rgb(104, 104, 110),
            accent: Color32::from_rgb(196, 110, 18),
            accent_secondary: Color32::from_rgb(22, 138, 66),
            border: Color32::from_rgb(200, 200, 204),
            status_ok: Color32::from_rgb(22, 138, 66),
            status_warn: Color32::from_rgb(196, 110, 18),
            status_err: Color32::from_rgb(204, 48, 48),
            cursor_bg: Color32::from_rgb(196, 110, 18),
            selection_bg: Color32::from_rgba_unmultiplied(196, 110, 18, 52),
            ansi: [
                Color32::from_rgb(36, 36, 38),
                Color32::from_rgb(196, 40, 40),
                Color32::from_rgb(32, 132, 58),
                Color32::from_rgb(172, 102, 10),
                Color32::from_rgb(36, 98, 176),
                Color32::from_rgb(142, 62, 168),
                Color32::from_rgb(20, 120, 130),
                Color32::from_rgb(112, 112, 118),
                Color32::from_rgb(82, 82, 88),
                Color32::from_rgb(220, 58, 58),
                Color32::from_rgb(44, 160, 76),
                Color32::from_rgb(198, 122, 14),
                Color32::from_rgb(54, 122, 204),
                Color32::from_rgb(168, 82, 198),
                Color32::from_rgb(28, 148, 158),
                Color32::from_rgb(18, 18, 20),
            ],
        }
    }

    fn dark_ansi() -> [Color32; 16] {
        [
            Color32::from_rgb(28, 28, 30),    // Black
            Color32::from_rgb(224, 92, 92),   // Red
            Color32::from_rgb(86, 196, 110),  // Green
            Color32::from_rgb(228, 182, 74),  // Yellow
            Color32::from_rgb(98, 154, 214),  // Blue
            Color32::from_rgb(184, 124, 204), // Magenta
            Color32::from_rgb(78, 188, 196),  // Cyan
            Color32::from_rgb(204, 204, 208), // White
            Color32::from_rgb(112, 112, 118), // BrightBlack
            Color32::from_rgb(242, 124, 124), // BrightRed
            Color32::from_rgb(116, 220, 138), // BrightGreen
            Color32::from_rgb(244, 204, 102), // BrightYellow
            Color32::from_rgb(128, 182, 238), // BrightBlue
            Color32::from_rgb(208, 154, 228), // BrightMagenta
            Color32::from_rgb(108, 212, 220), // BrightCyan
            Color32::from_rgb(244, 244, 246), // BrightWhite
        ]
    }

    pub fn apply_egui_visuals(&self, ctx: &egui::Context) {
        let mut visuals = if self.is_dark_ui {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let cr = CornerRadius::same(2);
        visuals.panel_fill = self.bg_panel;
        visuals.window_fill = self.bg_ribbon;
        visuals.faint_bg_color = self.bg_surface;
        visuals.extreme_bg_color = self.bg_surface;
        visuals.override_text_color = Some(self.fg_primary);
        visuals.selection.bg_fill = self.accent.gamma_multiply(0.28);
        visuals.selection.stroke = Stroke::new(1.0, self.accent);
        visuals.window_corner_radius = CornerRadius::same(3);
        visuals.menu_corner_radius = CornerRadius::same(2);

        visuals.widgets.noninteractive.bg_fill = self.bg_panel;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.fg_primary);
        visuals.widgets.noninteractive.corner_radius = cr;

        visuals.widgets.inactive.bg_fill = self.bg_surface;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, self.border);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.fg_primary);
        visuals.widgets.inactive.corner_radius = cr;

        visuals.widgets.hovered.bg_fill = self.bg_hover;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, self.accent);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, self.fg_primary);
        visuals.widgets.hovered.corner_radius = cr;

        visuals.widgets.active.bg_fill = self.accent.gamma_multiply(0.26);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0, self.accent);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, self.fg_primary);
        visuals.widgets.active.corner_radius = cr;

        visuals.window_stroke = Stroke::new(1.0, self.border);
        ctx.set_visuals(visuals);
    }

    pub fn resolve_color(&self, color: Color) -> Color32 {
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
                NamedColor::Foreground | NamedColor::BrightForeground => self.term_fg,
                NamedColor::DimForeground => self.term_muted,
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
        let mut fg_c = self.resolve_color(fg);
        let mut bg_opt = match bg {
            Color::Named(NamedColor::Background) => None,
            other => Some(self.resolve_color(other)),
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
