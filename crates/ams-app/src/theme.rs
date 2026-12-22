use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use ams_core::ThemeName;
use egui::{Color32, CornerRadius, FontId, Stroke};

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
    #[allow(dead_code)]
    pub tab_active_bg: Color32,
    #[allow(dead_code)]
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
    /// Makes the background layers see-through independently (`backdrop` for the window
    /// rail/gutters, `panel` for floating side islands, `terminal` for terminal & editor cards).
    /// Text, borders, menus, modals and the dock stay 100% opaque so chrome remains crisp.
    #[allow(dead_code)]
    pub fn with_layered_opacity(mut self, backdrop: f32, panel: f32, terminal: f32) -> Self {
        let scale = |c: Color32, op: f32| {
            if op < 0.999 {
                Color32::from_rgba_unmultiplied(
                    c.r(),
                    c.g(),
                    c.b(),
                    (c.a() as f32 * op).round() as u8,
                )
            } else {
                c
            }
        };
        self.bg_rail = scale(self.bg_rail, backdrop.clamp(0.20, 1.0));
        self.bg_panel = scale(self.bg_panel, panel.clamp(0.35, 1.0));
        self.bg_ribbon = scale(self.bg_ribbon, panel.clamp(0.35, 1.0));
        self.bg_terminal = scale(self.bg_terminal, terminal.clamp(0.35, 1.0));
        self
    }

    /// Makes the big background surfaces (window, islands, terminal) see-through uniformly
    /// (1.0 = solid). Text, borders, modals and the dock are untouched, so only the "glass" fades.
    #[allow(dead_code)]
    pub fn with_surface_opacity(self, opacity: f32) -> Self {
        self.with_layered_opacity(opacity, opacity, opacity)
    }

    pub fn from_name(name: ThemeName) -> Self {
        match name {
            ThemeName::MonoIce => Self::mono_ice(),
            ThemeName::SignalOrange => Self::signal_orange(),
            ThemeName::AcidLime => Self::acid_lime(),
            ThemeName::VioletNight => Self::violet_night(),
            ThemeName::MintPhosphor => Self::mint_phosphor(),
            ThemeName::AmberInstrument => Self::amber_instrument(),
            ThemeName::SignalPaper => Self::signal_paper(),
            ThemeName::CupertinoDark => Self::cupertino_dark(),
            ThemeName::MobaGraphite => Self::moba_graphite(),
            ThemeName::MobaClassic => Self::moba_classic(),
            ThemeName::CarbonMono => Self::carbon_mono(),
            ThemeName::PaperLight => Self::paper_light(),
            ThemeName::GruvboxRetro => Self::gruvbox_retro(),
            ThemeName::Win2kSteel => Self::win2k_steel(),
            ThemeName::ThinkpadCrimson => Self::thinkpad_crimson(),
            ThemeName::PhosphorMoss => Self::phosphor_moss(),
            ThemeName::NordicSlate => Self::nordic_slate(),
            ThemeName::WarmParchment => Self::warm_parchment(),
            ThemeName::ObsidianCopper => Self::obsidian_copper(),
            ThemeName::AnomalyInk => Self::anomaly_ink(),
            ThemeName::CupertinoSilver => Self::cupertino_silver(),
        }
    }

    /// Builds a dark "island" theme from the Signal palette tokens.
    #[allow(clippy::too_many_arguments)]
    fn signal_dark(
        kind: ThemeName,
        base: u32,
        isle: u32,
        isle2: u32,
        scr: u32,
        line: u32,
        fg: u32,
        muted: u32,
        accent: u32,
        ansi6: [u32; 6],
    ) -> Self {
        let c = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        let lift = |col: Color32, t: f32| {
            let m = |a: u8| (a as f32 + (255.0 - a as f32) * t).round() as u8;
            Color32::from_rgb(m(col.r()), m(col.g()), m(col.b()))
        };
        let [red, grn, yel, blu, mag, cyn] = ansi6.map(c);
        let acc = c(accent);
        Self::from_spec(ThemeSpec {
            kind,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: c(isle),
            bg_rail: c(base),
            bg_panel: c(isle),
            bg_surface: c(isle2),
            bg_hover: lift(c(isle2), 0.055),
            bg_terminal: c(scr),
            tab_active_bg: c(isle2),
            tab_inactive_bg: c(isle),
            fg_primary: c(fg),
            fg_muted: c(muted),
            term_fg: Color32::from_rgb(0xD9, 0xDA, 0xDE),
            term_muted: lift(c(muted), 0.0),
            accent: acc,
            accent_secondary: cyn,
            border: c(line),
            status_ok: grn,
            status_warn: yel,
            status_err: red,
            cursor_bg: acc,
            selection_bg: Color32::from_rgba_unmultiplied(acc.r(), acc.g(), acc.b(), 70),
            ansi: [
                c(isle2),
                red,
                grn,
                yel,
                blu,
                mag,
                cyn,
                Color32::from_rgb(0xD4, 0xD5, 0xD9),
                c(muted),
                lift(red, 0.16),
                lift(grn, 0.16),
                lift(yel, 0.16),
                lift(blu, 0.16),
                lift(mag, 0.16),
                lift(cyn, 0.16),
                Color32::WHITE,
            ],
        })
    }

    /// Default. No brand colour: white on graphite. Colour lives in the terminal.
    pub fn mono_ice() -> Self {
        Self::signal_dark(
            ThemeName::MonoIce,
            0x0A0A0A, 0x141414, 0x1E1E1E, 0x070707, 0x222222, 0xF2F2F2, 0x808080, 0xF2F2F2,
            [0xF0615A, 0x6FCF97, 0xE8C068, 0x7AA6E8, 0xB79AE0, 0x6CC4D0],
        )
    }

    /// Orange "signal" accent on neutral graphite.
    pub fn signal_orange() -> Self {
        Self::signal_dark(
            ThemeName::SignalOrange,
            0x0A0A0B, 0x141517, 0x1D1E21, 0x070708, 0x1F2022, 0xECECEE, 0x7C7D84, 0xFF6B2C,
            [0xF0615A, 0x58C787, 0xF2B84B, 0x6AA4F5, 0xC792EA, 0x5CC8D6],
        )
    }

    pub fn acid_lime() -> Self {
        Self::signal_dark(
            ThemeName::AcidLime,
            0x0A0B09, 0x131411, 0x1C1E19, 0x070806, 0x1F211C, 0xEDEEE8, 0x7F8277, 0xC8F24A,
            [0xFF7B72, 0x7EE787, 0xF2CC60, 0x79B8FF, 0xD2A8FF, 0x56D4DD],
        )
    }

    pub fn violet_night() -> Self {
        Self::signal_dark(
            ThemeName::VioletNight,
            0x09090E, 0x131319, 0x1C1C25, 0x06060A, 0x1F1F29, 0xEDEDF4, 0x7C7C8C, 0x8E80FF,
            [0xFF7A8A, 0x5FD7A0, 0xF5C56B, 0x7AA2FF, 0xD69BFF, 0x6FD6E8],
        )
    }

    pub fn mint_phosphor() -> Self {
        Self::signal_dark(
            ThemeName::MintPhosphor,
            0x080C0B, 0x101514, 0x18201E, 0x050807, 0x1A2220, 0xE6EFEC, 0x788884, 0x35E0B0,
            [0xF0766E, 0x4ADE80, 0xE8C75A, 0x6AAAE8, 0xBE9AE8, 0x4FD6D0],
        )
    }

    pub fn amber_instrument() -> Self {
        Self::signal_dark(
            ThemeName::AmberInstrument,
            0x0D0B08, 0x17140F, 0x211D16, 0x090806, 0x26221A, 0xF0EBE0, 0x8D8678, 0xFFB020,
            [0xF2705F, 0x8DCB6A, 0xFFB020, 0x7FA6D8, 0xC99AD0, 0x6FC3B8],
        )
    }

    /// Light sibling: warm paper chassis, the terminal stays a dark screen.
    pub fn signal_paper() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::SignalPaper,
            is_dark_ui: false,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0xEE, 0xED, 0xEA),
            bg_rail: Color32::from_rgb(0xE6, 0xE5, 0xE1),
            bg_panel: Color32::from_rgb(0xF3, 0xF2, 0xEF),
            bg_surface: Color32::from_rgb(0xFF, 0xFF, 0xFE),
            bg_hover: Color32::from_rgb(0xE4, 0xE3, 0xDE),
            bg_terminal: Color32::from_rgb(0x0D, 0x0E, 0x10),
            tab_active_bg: Color32::from_rgb(0xFF, 0xFF, 0xFE),
            tab_inactive_bg: Color32::from_rgb(0xEE, 0xED, 0xEA),
            fg_primary: Color32::from_rgb(0x17, 0x18, 0x1A),
            fg_muted: Color32::from_rgb(0x6C, 0x6D, 0x73),
            term_fg: Color32::from_rgb(0xDD, 0xDE, 0xE2),
            term_muted: Color32::from_rgb(0x7A, 0x7B, 0x82),
            accent: Color32::from_rgb(0xE8, 0x55, 0x14),
            accent_secondary: Color32::from_rgb(0x2F, 0x7F, 0x74),
            border: Color32::from_rgb(0xD8, 0xD7, 0xD2),
            status_ok: Color32::from_rgb(0x1F, 0x8A, 0x4C),
            status_warn: Color32::from_rgb(0xB9, 0x72, 0x0C),
            status_err: Color32::from_rgb(0xC9, 0x3A, 0x33),
            cursor_bg: Color32::from_rgb(0xFF, 0x6B, 0x2C),
            selection_bg: Color32::from_rgba_unmultiplied(0xFF, 0x6B, 0x2C, 78),
            ansi: [
                Color32::from_rgb(0x1A, 0x1B, 0x1E),
                Color32::from_rgb(0xF0, 0x61, 0x5A),
                Color32::from_rgb(0x58, 0xC7, 0x87),
                Color32::from_rgb(0xF2, 0xB8, 0x4B),
                Color32::from_rgb(0x6A, 0xA4, 0xF5),
                Color32::from_rgb(0xC7, 0x92, 0xEA),
                Color32::from_rgb(0x5C, 0xC8, 0xD6),
                Color32::from_rgb(0xD4, 0xD5, 0xD9),
                Color32::from_rgb(0x5A, 0x5B, 0x62),
                Color32::from_rgb(0xFF, 0x7B, 0x72),
                Color32::from_rgb(0x7B, 0xE0, 0xA0),
                Color32::from_rgb(0xFF, 0xD0, 0x70),
                Color32::from_rgb(0x8D, 0xBB, 0xFF),
                Color32::from_rgb(0xDD, 0xA9, 0xFF),
                Color32::from_rgb(0x84, 0xDC, 0xE8),
                Color32::from_rgb(0xFF, 0xFF, 0xFF),
            ],
        })
    }

    /// Cupertino Dark theme: layered graphite, crisp hairlines,
    /// SF-blue accent and generous calm contrast.
    pub fn cupertino_dark() -> Self {
        Self {
            kind: ThemeName::CupertinoDark,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0x16, 0x18, 0x1D),
            bg_rail: Color32::from_rgb(0x0F, 0x11, 0x15),
            bg_panel: Color32::from_rgb(0x14, 0x16, 0x1B),
            bg_surface: Color32::from_rgb(0x1F, 0x23, 0x2C),
            bg_hover: Color32::from_rgb(0x2A, 0x2F, 0x3A),
            bg_terminal: Color32::from_rgb(0x0B, 0x0D, 0x11),
            tab_active_bg: Color32::from_rgb(0x1F, 0x23, 0x2C),
            tab_inactive_bg: Color32::from_rgb(0x14, 0x16, 0x1B),
            fg_primary: Color32::from_rgb(0xF2, 0xF4, 0xF8),
            fg_muted: Color32::from_rgb(0x8E, 0x97, 0xA8),
            term_fg: Color32::from_rgb(0xE6, 0xE9, 0xEF),
            term_muted: Color32::from_rgb(0x7D, 0x86, 0x97),
            accent: Color32::from_rgb(0x4C, 0x9A, 0xFF),
            accent_secondary: Color32::from_rgb(0x30, 0xD1, 0x58),
            border: Color32::from_rgb(0x2A, 0x30, 0x3B),
            status_ok: Color32::from_rgb(0x32, 0xD7, 0x4B),
            status_warn: Color32::from_rgb(0xFF, 0xD6, 0x0A),
            status_err: Color32::from_rgb(0xFF, 0x45, 0x3A),
            cursor_bg: Color32::from_rgb(0x4C, 0x9A, 0xFF),
            selection_bg: Color32::from_rgba_unmultiplied(0x4C, 0x9A, 0xFF, 96),
            ansi: [
                Color32::from_rgb(0x1E, 0x21, 0x28),
                Color32::from_rgb(0xFF, 0x69, 0x61),
                Color32::from_rgb(0x4C, 0xD9, 0x64),
                Color32::from_rgb(0xFF, 0xD6, 0x0A),
                Color32::from_rgb(0x5A, 0xA7, 0xFF),
                Color32::from_rgb(0xC7, 0x92, 0xEA),
                Color32::from_rgb(0x5A, 0xC8, 0xFA),
                Color32::from_rgb(0xD8, 0xDE, 0xE9),
                Color32::from_rgb(0x6B, 0x73, 0x85),
                Color32::from_rgb(0xFF, 0x7B, 0x72),
                Color32::from_rgb(0x6E, 0xE7, 0x87),
                Color32::from_rgb(0xFF, 0xE4, 0x5C),
                Color32::from_rgb(0x82, 0xB8, 0xFF),
                Color32::from_rgb(0xD9, 0xA8, 0xFF),
                Color32::from_rgb(0x7B, 0xDC, 0xFA),
                Color32::from_rgb(0xFF, 0xFF, 0xFF),
            ],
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

    /// Stable colour that identifies one SSH session, so its terminal tab and the files
    /// opened from it can be matched at a glance.
    pub fn session_color(&self, session_id: &str) -> Color32 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        session_id.hash(&mut h);
        let bright = self.is_dark_term;
        let pick = [1usize, 2, 3, 4, 5, 6][(h.finish() % 6) as usize];
        self.ansi[if bright { pick + 8 } else { pick }]
    }

    /// Readable ink for text/icons painted on top of an accent-filled surface.
    pub fn on_accent(&self) -> Color32 {
        let a = self.accent;
        let lum = 0.2126 * a.r() as f32 + 0.7152 * a.g() as f32 + 0.0722 * a.b() as f32;
        if lum > 150.0 {
            Color32::from_rgb(0x0E, 0x0E, 0x10)
        } else {
            Color32::WHITE
        }
    }

    /// Fill and outline of a secondary button. Taken from the text colour, so that it stands
    /// out from every surface of every theme.
    pub fn button_colors(&self, hovered: bool) -> (Color32, Color32) {
        let mix = |t: f32| {
            let l = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
            let (a, b) = (self.bg_surface, self.fg_primary);
            Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
        };
        if hovered { (mix(0.18), mix(0.45)) } else { (mix(0.10), mix(0.28)) }
    }

    pub fn apply_egui_visuals(&self, ctx: &egui::Context) {
        let mut visuals = if self.is_dark_ui {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let cr = CornerRadius::same(6);
        let shadow_alpha = if self.is_dark_ui { 110 } else { 38 };
        visuals.panel_fill = self.bg_panel;
        visuals.window_fill = self.bg_surface;
        visuals.faint_bg_color = self.bg_surface;
        visuals.extreme_bg_color = self.bg_surface;
        visuals.hyperlink_color = self.accent;
        visuals.override_text_color = Some(self.fg_primary);
        visuals.selection.bg_fill = self.accent.gamma_multiply(0.30);
        visuals.selection.stroke = Stroke::new(1.0, self.accent);
        visuals.window_corner_radius = CornerRadius::same(12);
        visuals.menu_corner_radius = CornerRadius::same(10);
        visuals.window_stroke = Stroke::new(1.0, self.border);
        visuals.window_shadow = egui::Shadow {
            offset: [0, 14],
            blur: 36,
            spread: 0,
            color: Color32::from_black_alpha(shadow_alpha),
        };
        visuals.popup_shadow = egui::Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(shadow_alpha),
        };

        visuals.widgets.noninteractive.bg_fill = self.bg_panel;
        visuals.widgets.noninteractive.weak_bg_fill = self.bg_panel;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.fg_primary);
        visuals.widgets.noninteractive.corner_radius = cr;

        visuals.widgets.inactive.bg_fill = self.bg_surface;
        let (fill, outline) = self.button_colors(false);
        visuals.widgets.inactive.weak_bg_fill = fill;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, outline);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.fg_primary);
        visuals.widgets.inactive.corner_radius = cr;

        visuals.widgets.hovered.bg_fill = self.bg_hover;
        visuals.widgets.hovered.weak_bg_fill = self.button_colors(true).0;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, self.border.gamma_multiply(1.6));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, self.fg_primary);
        visuals.widgets.hovered.corner_radius = cr;

        visuals.widgets.active.bg_fill = self.accent.gamma_multiply(0.24);
        visuals.widgets.active.weak_bg_fill = self.accent.gamma_multiply(0.24);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0, self.accent);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, self.fg_primary);
        visuals.widgets.active.corner_radius = cr;

        visuals.widgets.open.bg_fill = self.bg_hover;
        visuals.widgets.open.weak_bg_fill = self.bg_hover;
        visuals.widgets.open.bg_stroke = Stroke::new(1.0, self.border.gamma_multiply(1.6));
        visuals.widgets.open.fg_stroke = Stroke::new(1.0, self.fg_primary);
        visuals.widgets.open.corner_radius = cr;

        // egui keeps a light and a dark style and by default follows Windows: with only one
        // set, menus and dialogs turned white when Windows used the other.
        ctx.set_theme(if self.is_dark_ui { egui::Theme::Dark } else { egui::Theme::Light });
        ctx.all_styles_mut(|style| {
            style.visuals = visuals.clone();
            style.spacing.item_spacing = egui::Vec2::new(8.0, 6.0);
            style.spacing.button_padding = egui::Vec2::new(10.0, 5.5);
            style.spacing.interact_size.y = 26.0;
            style.spacing.window_margin = egui::Margin::same(16);
            style.spacing.menu_margin = egui::Margin::same(6);
            style.spacing.scroll = egui::style::ScrollStyle::floating();
            style.spacing.scroll.bar_width = 8.0;
            style.text_styles.insert(
                egui::TextStyle::Body,
                FontId::proportional(13.0),
            );
            style.text_styles.insert(
                egui::TextStyle::Button,
                FontId::proportional(12.5),
            );
            style.text_styles.insert(
                egui::TextStyle::Small,
                FontId::proportional(11.0),
            );
            style.text_styles.insert(
                egui::TextStyle::Heading,
                FontId::proportional(18.0),
            );
            style.text_styles.insert(
                egui::TextStyle::Monospace,
                FontId::monospace(13.0),
            );
        });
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

    fn gruvbox_retro() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::GruvboxRetro,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0x28, 0x28, 0x28),
            bg_rail: Color32::from_rgb(0x1D, 0x20, 0x21),
            bg_panel: Color32::from_rgb(0x24, 0x22, 0x20),
            bg_surface: Color32::from_rgb(0x32, 0x30, 0x2F),
            bg_hover: Color32::from_rgb(0x3C, 0x38, 0x36),
            bg_terminal: Color32::from_rgb(0x18, 0x18, 0x17),
            tab_active_bg: Color32::from_rgb(0x18, 0x18, 0x17),
            tab_inactive_bg: Color32::from_rgb(0x24, 0x22, 0x20),
            fg_primary: Color32::from_rgb(0xEB, 0xDB, 0xB2),
            fg_muted: Color32::from_rgb(0xA8, 0x99, 0x84),
            term_fg: Color32::from_rgb(0xEB, 0xDB, 0xB2),
            term_muted: Color32::from_rgb(0x92, 0x83, 0x74),
            accent: Color32::from_rgb(0xD7, 0x99, 0x21),
            accent_secondary: Color32::from_rgb(0x83, 0xA5, 0x98),
            border: Color32::from_rgb(0x46, 0x40, 0x3B),
            status_ok: Color32::from_rgb(0x98, 0x97, 0x1A),
            status_warn: Color32::from_rgb(0xFA, 0xBD, 0x2F),
            status_err: Color32::from_rgb(0xFB, 0x49, 0x34),
            cursor_bg: Color32::from_rgb(0xFA, 0xBD, 0x2F),
            selection_bg: Color32::from_rgba_unmultiplied(0xD7, 0x99, 0x21, 76),
            ansi: [
                Color32::from_rgb(0x28, 0x28, 0x28),
                Color32::from_rgb(0xCC, 0x24, 0x1D),
                Color32::from_rgb(0x98, 0x97, 0x1A),
                Color32::from_rgb(0xD7, 0x99, 0x21),
                Color32::from_rgb(0x45, 0x85, 0x88),
                Color32::from_rgb(0xB1, 0x62, 0x86),
                Color32::from_rgb(0x68, 0x9D, 0x6A),
                Color32::from_rgb(0xA8, 0x99, 0x84),
                Color32::from_rgb(0x92, 0x83, 0x74),
                Color32::from_rgb(0xFB, 0x49, 0x34),
                Color32::from_rgb(0xB8, 0xBB, 0x26),
                Color32::from_rgb(0xFA, 0xBD, 0x2F),
                Color32::from_rgb(0x83, 0xA5, 0x98),
                Color32::from_rgb(0xD3, 0x86, 0x9B),
                Color32::from_rgb(0x8E, 0xC0, 0x7C),
                Color32::from_rgb(0xEB, 0xDB, 0xB2),
            ],
        })
    }

    fn win2k_steel() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::Win2kSteel,
            is_dark_ui: false,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0xD4, 0xD0, 0xC8),
            bg_rail: Color32::from_rgb(0xC5, 0xC0, 0xB6),
            bg_panel: Color32::from_rgb(0xDF, 0xDC, 0xD4),
            bg_surface: Color32::from_rgb(0xED, 0xEB, 0xE6),
            bg_hover: Color32::from_rgb(0xCC, 0xC7, 0xBC),
            bg_terminal: Color32::from_rgb(0x0D, 0x0E, 0x10),
            tab_active_bg: Color32::from_rgb(0x0D, 0x0E, 0x10),
            tab_inactive_bg: Color32::from_rgb(0xC8, 0xC3, 0xB9),
            fg_primary: Color32::from_rgb(0x1B, 0x1B, 0x1B),
            fg_muted: Color32::from_rgb(0x55, 0x52, 0x4B),
            term_fg: Color32::from_rgb(0xE4, 0xE4, 0xE0),
            term_muted: Color32::from_rgb(0x8E, 0x8E, 0x88),
            accent: Color32::from_rgb(0x2B, 0x4C, 0x7E),
            accent_secondary: Color32::from_rgb(0x3F, 0x7C, 0xAC),
            border: Color32::from_rgb(0x9E, 0x99, 0x8E),
            status_ok: Color32::from_rgb(0x1E, 0x7A, 0x3E),
            status_warn: Color32::from_rgb(0xB8, 0x6B, 0x14),
            status_err: Color32::from_rgb(0xB8, 0x29, 0x25),
            cursor_bg: Color32::from_rgb(0xE8, 0xB9, 0x54),
            selection_bg: Color32::from_rgba_unmultiplied(0x2B, 0x4C, 0x7E, 108),
            ansi: [
                Color32::from_rgb(0x1B, 0x1D, 0x21),
                Color32::from_rgb(0xC9, 0x3B, 0x36),
                Color32::from_rgb(0x3C, 0xA3, 0x5B),
                Color32::from_rgb(0xD4, 0x9A, 0x2A),
                Color32::from_rgb(0x3B, 0x6C, 0xB7),
                Color32::from_rgb(0x9E, 0x59, 0xB5),
                Color32::from_rgb(0x2E, 0x9A, 0x9E),
                Color32::from_rgb(0xC8, 0xC8, 0xC2),
                Color32::from_rgb(0x6B, 0x6E, 0x75),
                Color32::from_rgb(0xEF, 0x53, 0x50),
                Color32::from_rgb(0x5F, 0xD3, 0x83),
                Color32::from_rgb(0xF2, 0xC2, 0x4B),
                Color32::from_rgb(0x5C, 0x96, 0xE8),
                Color32::from_rgb(0xC4, 0x7E, 0xE0),
                Color32::from_rgb(0x4C, 0xCA, 0xD0),
                Color32::from_rgb(0xF4, 0xF4, 0xEE),
            ],
        })
    }

    fn thinkpad_crimson() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::ThinkpadCrimson,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0x1E, 0x1F, 0x21),
            bg_rail: Color32::from_rgb(0x14, 0x15, 0x17),
            bg_panel: Color32::from_rgb(0x19, 0x1A, 0x1C),
            bg_surface: Color32::from_rgb(0x28, 0x2A, 0x2E),
            bg_hover: Color32::from_rgb(0x34, 0x37, 0x3C),
            bg_terminal: Color32::from_rgb(0x0E, 0x0F, 0x10),
            tab_active_bg: Color32::from_rgb(0x0E, 0x0F, 0x10),
            tab_inactive_bg: Color32::from_rgb(0x19, 0x1A, 0x1C),
            fg_primary: Color32::from_rgb(0xE4, 0xE5, 0xE7),
            fg_muted: Color32::from_rgb(0x8E, 0x92, 0x99),
            term_fg: Color32::from_rgb(0xE4, 0xE5, 0xE7),
            term_muted: Color32::from_rgb(0x7C, 0x80, 0x88),
            accent: Color32::from_rgb(0xD9, 0x38, 0x2E),
            accent_secondary: Color32::from_rgb(0x7F, 0xA4, 0xC8),
            border: Color32::from_rgb(0x33, 0x36, 0x3B),
            status_ok: Color32::from_rgb(0x3F, 0xB9, 0x50),
            status_warn: Color32::from_rgb(0xE0, 0x91, 0x32),
            status_err: Color32::from_rgb(0xE8, 0x4A, 0x43),
            cursor_bg: Color32::from_rgb(0xD9, 0x38, 0x2E),
            selection_bg: Color32::from_rgba_unmultiplied(0xD9, 0x38, 0x2E, 78),
            ansi: [
                Color32::from_rgb(0x1E, 0x1F, 0x21),
                Color32::from_rgb(0xD9, 0x38, 0x2E),
                Color32::from_rgb(0x3F, 0xB9, 0x50),
                Color32::from_rgb(0xE0, 0x91, 0x32),
                Color32::from_rgb(0x52, 0x8B, 0xCC),
                Color32::from_rgb(0xB8, 0x6B, 0xCB),
                Color32::from_rgb(0x4C, 0xAE, 0xB8),
                Color32::from_rgb(0xD0, 0xD2, 0xD6),
                Color32::from_rgb(0x6A, 0x6D, 0x75),
                Color32::from_rgb(0xF2, 0x5C, 0x54),
                Color32::from_rgb(0x5C, 0xD6, 0x6C),
                Color32::from_rgb(0xF4, 0xB0, 0x52),
                Color32::from_rgb(0x78, 0xAA, 0xF0),
                Color32::from_rgb(0xD4, 0x8C, 0xE6),
                Color32::from_rgb(0x68, 0xCB, 0xD6),
                Color32::from_rgb(0xF3, 0xF4, 0xF6),
            ],
        })
    }

    fn phosphor_moss() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::PhosphorMoss,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0x20, 0x25, 0x21),
            bg_rail: Color32::from_rgb(0x17, 0x1B, 0x18),
            bg_panel: Color32::from_rgb(0x1B, 0x20, 0x1C),
            bg_surface: Color32::from_rgb(0x29, 0x30, 0x2B),
            bg_hover: Color32::from_rgb(0x33, 0x3D, 0x35),
            bg_terminal: Color32::from_rgb(0x0E, 0x12, 0x0F),
            tab_active_bg: Color32::from_rgb(0x0E, 0x12, 0x0F),
            tab_inactive_bg: Color32::from_rgb(0x1B, 0x20, 0x1C),
            fg_primary: Color32::from_rgb(0xDC, 0xE5, 0xDC),
            fg_muted: Color32::from_rgb(0x8A, 0x99, 0x8C),
            term_fg: Color32::from_rgb(0xDC, 0xE5, 0xDC),
            term_muted: Color32::from_rgb(0x76, 0x87, 0x79),
            accent: Color32::from_rgb(0x49, 0xC6, 0x6B),
            accent_secondary: Color32::from_rgb(0x6F, 0xB8, 0x8F),
            border: Color32::from_rgb(0x36, 0x40, 0x38),
            status_ok: Color32::from_rgb(0x49, 0xC6, 0x6B),
            status_warn: Color32::from_rgb(0xD6, 0xBA, 0x54),
            status_err: Color32::from_rgb(0xE0, 0x60, 0x5A),
            cursor_bg: Color32::from_rgb(0x49, 0xC6, 0x6B),
            selection_bg: Color32::from_rgba_unmultiplied(0x49, 0xC6, 0x6B, 72),
            ansi: [
                Color32::from_rgb(0x17, 0x1C, 0x18),
                Color32::from_rgb(0xD1, 0x5B, 0x56),
                Color32::from_rgb(0x49, 0xC6, 0x6B),
                Color32::from_rgb(0xD6, 0xBA, 0x54),
                Color32::from_rgb(0x59, 0x98, 0xC5),
                Color32::from_rgb(0xA8, 0x7B, 0xC7),
                Color32::from_rgb(0x4B, 0xB8, 0xA6),
                Color32::from_rgb(0xC5, 0xD1, 0xC5),
                Color32::from_rgb(0x5C, 0x6E, 0x5F),
                Color32::from_rgb(0xEC, 0x78, 0x72),
                Color32::from_rgb(0x6E, 0xE2, 0x8D),
                Color32::from_rgb(0xEC, 0xD3, 0x72),
                Color32::from_rgb(0x7A, 0xB8, 0xE5),
                Color32::from_rgb(0xC4, 0x98, 0xE0),
                Color32::from_rgb(0x6F, 0xD4, 0xC3),
                Color32::from_rgb(0xED, 0xF5, 0xED),
            ],
        })
    }

    fn nordic_slate() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::NordicSlate,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0x2E, 0x34, 0x40),
            bg_rail: Color32::from_rgb(0x23, 0x28, 0x31),
            bg_panel: Color32::from_rgb(0x27, 0x2C, 0x36),
            bg_surface: Color32::from_rgb(0x3B, 0x42, 0x52),
            bg_hover: Color32::from_rgb(0x43, 0x4C, 0x5E),
            bg_terminal: Color32::from_rgb(0x18, 0x1C, 0x23),
            tab_active_bg: Color32::from_rgb(0x18, 0x1C, 0x23),
            tab_inactive_bg: Color32::from_rgb(0x27, 0x2C, 0x36),
            fg_primary: Color32::from_rgb(0xE5, 0xE9, 0xF0),
            fg_muted: Color32::from_rgb(0x9A, 0xA5, 0xB8),
            term_fg: Color32::from_rgb(0xE5, 0xE9, 0xF0),
            term_muted: Color32::from_rgb(0x81, 0x8F, 0xA6),
            accent: Color32::from_rgb(0xEB, 0xCB, 0x8B),
            accent_secondary: Color32::from_rgb(0x88, 0xC0, 0xD0),
            border: Color32::from_rgb(0x43, 0x4C, 0x5E),
            status_ok: Color32::from_rgb(0xA3, 0xBE, 0x8C),
            status_warn: Color32::from_rgb(0xD0, 0x87, 0x70),
            status_err: Color32::from_rgb(0xBF, 0x61, 0x6A),
            cursor_bg: Color32::from_rgb(0xEB, 0xCB, 0x8B),
            selection_bg: Color32::from_rgba_unmultiplied(0x88, 0xC0, 0xD0, 68),
            ansi: [
                Color32::from_rgb(0x3B, 0x42, 0x52),
                Color32::from_rgb(0xBF, 0x61, 0x6A),
                Color32::from_rgb(0xA3, 0xBE, 0x8C),
                Color32::from_rgb(0xEB, 0xCB, 0x8B),
                Color32::from_rgb(0x81, 0xA1, 0xC1),
                Color32::from_rgb(0xB4, 0x8E, 0xAD),
                Color32::from_rgb(0x88, 0xC0, 0xD0),
                Color32::from_rgb(0xE5, 0xE9, 0xF0),
                Color32::from_rgb(0x4C, 0x56, 0x6A),
                Color32::from_rgb(0xD0, 0x72, 0x7B),
                Color32::from_rgb(0xB5, 0xCE, 0x9E),
                Color32::from_rgb(0xF2, 0xD6, 0x9E),
                Color32::from_rgb(0x93, 0xB3, 0xD3),
                Color32::from_rgb(0xC6, 0xA0, 0xBF),
                Color32::from_rgb(0x8F, 0xBC, 0xBB),
                Color32::from_rgb(0xEC, 0xEF, 0xF4),
            ],
        })
    }

    fn warm_parchment() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::WarmParchment,
            is_dark_ui: false,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0xEC, 0xE7, 0xDC),
            bg_rail: Color32::from_rgb(0xDE, 0xD8, 0xCA),
            bg_panel: Color32::from_rgb(0xF3, 0xEF, 0xE6),
            bg_surface: Color32::from_rgb(0xFC, 0xFB, 0xF7),
            bg_hover: Color32::from_rgb(0xDF, 0xD9, 0xCA),
            bg_terminal: Color32::from_rgb(0x16, 0x15, 0x13),
            tab_active_bg: Color32::from_rgb(0x16, 0x15, 0x13),
            tab_inactive_bg: Color32::from_rgb(0xDF, 0xD9, 0xCA),
            fg_primary: Color32::from_rgb(0x26, 0x23, 0x1F),
            fg_muted: Color32::from_rgb(0x6B, 0x64, 0x5A),
            term_fg: Color32::from_rgb(0xED, 0xE8, 0xDE),
            term_muted: Color32::from_rgb(0x96, 0x8E, 0x82),
            accent: Color32::from_rgb(0xC4, 0x6A, 0x1C),
            accent_secondary: Color32::from_rgb(0x5F, 0x8B, 0x8B),
            border: Color32::from_rgb(0xC5, 0xBE, 0xB0),
            status_ok: Color32::from_rgb(0x2A, 0x82, 0x45),
            status_warn: Color32::from_rgb(0xB8, 0x65, 0x16),
            status_err: Color32::from_rgb(0xB8, 0x35, 0x30),
            cursor_bg: Color32::from_rgb(0xE6, 0xB4, 0x50),
            selection_bg: Color32::from_rgba_unmultiplied(0xC4, 0x6A, 0x1C, 90),
            ansi: [
                Color32::from_rgb(0x24, 0x22, 0x1E),
                Color32::from_rgb(0xD4, 0x5B, 0x4E),
                Color32::from_rgb(0x78, 0xB3, 0x64),
                Color32::from_rgb(0xE6, 0xB4, 0x50),
                Color32::from_rgb(0x6B, 0x99, 0xC4),
                Color32::from_rgb(0xB8, 0x7E, 0xB5),
                Color32::from_rgb(0x64, 0xB0, 0xA8),
                Color32::from_rgb(0xDD, 0xD6, 0xC8),
                Color32::from_rgb(0x6B, 0x65, 0x5B),
                Color32::from_rgb(0xEE, 0x78, 0x6B),
                Color32::from_rgb(0x93, 0xCC, 0x7F),
                Color32::from_rgb(0xF4, 0xC9, 0x6C),
                Color32::from_rgb(0x8A, 0xB4, 0xDE),
                Color32::from_rgb(0xD1, 0x9A, 0xCF),
                Color32::from_rgb(0x80, 0xC9, 0xC1),
                Color32::from_rgb(0xF5, 0xF1, 0xE8),
            ],
        })
    }

    fn obsidian_copper() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::ObsidianCopper,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0x15, 0x15, 0x17),
            bg_rail: Color32::from_rgb(0x0E, 0x0E, 0x10),
            bg_panel: Color32::from_rgb(0x11, 0x11, 0x13),
            bg_surface: Color32::from_rgb(0x22, 0x21, 0x24),
            bg_hover: Color32::from_rgb(0x2E, 0x2C, 0x30),
            bg_terminal: Color32::from_rgb(0x09, 0x09, 0x0B),
            tab_active_bg: Color32::from_rgb(0x09, 0x09, 0x0B),
            tab_inactive_bg: Color32::from_rgb(0x11, 0x11, 0x13),
            fg_primary: Color32::from_rgb(0xE2, 0xE0, 0xDC),
            fg_muted: Color32::from_rgb(0x87, 0x84, 0x7E),
            term_fg: Color32::from_rgb(0xE2, 0xE0, 0xDC),
            term_muted: Color32::from_rgb(0x73, 0x70, 0x6B),
            accent: Color32::from_rgb(0xD4, 0x7A, 0x3A),
            accent_secondary: Color32::from_rgb(0x7A, 0xA8, 0x9F),
            border: Color32::from_rgb(0x2C, 0x2B, 0x2F),
            status_ok: Color32::from_rgb(0x46, 0xB5, 0x65),
            status_warn: Color32::from_rgb(0xDF, 0xB0, 0x54),
            status_err: Color32::from_rgb(0xDE, 0x59, 0x52),
            cursor_bg: Color32::from_rgb(0xD4, 0x7A, 0x3A),
            selection_bg: Color32::from_rgba_unmultiplied(0xD4, 0x7A, 0x3A, 82),
            ansi: [
                Color32::from_rgb(0x1D, 0x1C, 0x1F),
                Color32::from_rgb(0xDE, 0x59, 0x52),
                Color32::from_rgb(0x46, 0xB5, 0x65),
                Color32::from_rgb(0xDF, 0xB0, 0x54),
                Color32::from_rgb(0x5C, 0x8F, 0xD1),
                Color32::from_rgb(0xB6, 0x78, 0xC9),
                Color32::from_rgb(0x5A, 0xB2, 0xA8),
                Color32::from_rgb(0xD1, 0xCE, 0xC8),
                Color32::from_rgb(0x62, 0x60, 0x66),
                Color32::from_rgb(0xF2, 0x78, 0x71),
                Color32::from_rgb(0x62, 0xCF, 0x80),
                Color32::from_rgb(0xF2, 0xC6, 0x6E),
                Color32::from_rgb(0x7B, 0xAE, 0xED),
                Color32::from_rgb(0xCD, 0x94, 0xDF),
                Color32::from_rgb(0x75, 0xCC, 0xC2),
                Color32::from_rgb(0xF2, 0xF0, 0xEC),
            ],
        })
    }

    fn anomaly_ink() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::AnomalyInk,
            is_dark_ui: true,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0x14, 0x13, 0x17),
            bg_rail: Color32::from_rgb(0x0E, 0x0E, 0x11),
            bg_panel: Color32::from_rgb(0x12, 0x11, 0x16),
            bg_surface: Color32::from_rgb(0x1E, 0x1D, 0x24),
            bg_hover: Color32::from_rgb(0x29, 0x28, 0x32),
            bg_terminal: Color32::from_rgb(0x0B, 0x0B, 0x0E),
            tab_active_bg: Color32::from_rgb(0x0B, 0x0B, 0x0E),
            tab_inactive_bg: Color32::from_rgb(0x16, 0x15, 0x1B),
            fg_primary: Color32::from_rgb(0xFA, 0xF7, 0xF0),
            fg_muted: Color32::from_rgb(0xA3, 0xA0, 0x9A),
            term_fg: Color32::from_rgb(0xEC, 0xEC, 0xEF),
            term_muted: Color32::from_rgb(0x8B, 0x8A, 0x94),
            accent: Color32::from_rgb(0xFF, 0x5A, 0x1F),
            accent_secondary: Color32::from_rgb(0x25, 0x63, 0xEB),
            border: Color32::from_rgb(0x2D, 0x2B, 0x36),
            status_ok: Color32::from_rgb(0x10, 0xB9, 0x81),
            status_warn: Color32::from_rgb(0xF5, 0x9E, 0x0B),
            status_err: Color32::from_rgb(0xEF, 0x44, 0x44),
            cursor_bg: Color32::from_rgb(0xFF, 0x5A, 0x1F),
            selection_bg: Color32::from_rgba_unmultiplied(0xFF, 0x5A, 0x1F, 82),
            // Colorblind-safe Okabe-Ito inspired editorial terminal ANSI palette
            ansi: [
                Color32::from_rgb(0x1E, 0x1B, 0x24),
                Color32::from_rgb(0xEF, 0x44, 0x44),
                Color32::from_rgb(0x10, 0xB9, 0x81),
                Color32::from_rgb(0xF5, 0x9E, 0x0B),
                Color32::from_rgb(0x3B, 0x82, 0xF6),
                Color32::from_rgb(0xEC, 0x48, 0x99),
                Color32::from_rgb(0x14, 0xB8, 0xA6),
                Color32::from_rgb(0xE4, 0xDD, 0xD0),
                Color32::from_rgb(0x6B, 0x67, 0x75),
                Color32::from_rgb(0xFF, 0x6B, 0x4A),
                Color32::from_rgb(0x34, 0xD3, 0x99),
                Color32::from_rgb(0xFB, 0xBF, 0x24),
                Color32::from_rgb(0x60, 0xA5, 0xFA),
                Color32::from_rgb(0xF4, 0x72, 0xB6),
                Color32::from_rgb(0x2D, 0xD4, 0xBF),
                Color32::from_rgb(0xFA, 0xF7, 0xF0),
            ],
        })
    }

    pub fn cupertino_silver() -> Self {
        Self::from_spec(ThemeSpec {
            kind: ThemeName::CupertinoSilver,
            is_dark_ui: false,
            is_dark_term: true,
            bg_ribbon: Color32::from_rgb(0xEE, 0xF1, 0xF6),
            bg_rail: Color32::from_rgb(0xE5, 0xE9, 0xF0),
            bg_panel: Color32::from_rgb(0xF5, 0xF7, 0xFA),
            bg_surface: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            bg_hover: Color32::from_rgb(0xE3, 0xE8, 0xF1),
            bg_terminal: Color32::from_rgb(0x10, 0x13, 0x19),
            tab_active_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            tab_inactive_bg: Color32::from_rgb(0xEE, 0xF1, 0xF6),
            fg_primary: Color32::from_rgb(0x1C, 0x1F, 0x26),
            fg_muted: Color32::from_rgb(0x69, 0x73, 0x86),
            term_fg: Color32::from_rgb(0xF2, 0xF5, 0xFA),
            term_muted: Color32::from_rgb(0x8A, 0x93, 0xA6),
            accent: Color32::from_rgb(0x00, 0x7A, 0xFF),
            accent_secondary: Color32::from_rgb(0x28, 0xCD, 0x41),
            border: Color32::from_rgb(0xD6, 0xDD, 0xE8),
            status_ok: Color32::from_rgb(0x28, 0xCD, 0x41),
            status_warn: Color32::from_rgb(0xFF, 0x9F, 0x0A),
            status_err: Color32::from_rgb(0xFF, 0x3B, 0x30),
            cursor_bg: Color32::from_rgb(0x00, 0x7A, 0xFF),
            selection_bg: Color32::from_rgba_unmultiplied(0x00, 0x7A, 0xFF, 96),
            // Apple accessible system ANSI palette
            ansi: [
                Color32::from_rgb(0x22, 0x2D, 0x40),
                Color32::from_rgb(0xFF, 0x45, 0x3A),
                Color32::from_rgb(0x30, 0xD1, 0x58),
                Color32::from_rgb(0xFF, 0x9F, 0x0A),
                Color32::from_rgb(0x0A, 0x84, 0xFF),
                Color32::from_rgb(0x5E, 0x5C, 0xE6),
                Color32::from_rgb(0x5A, 0xC8, 0xFA),
                Color32::from_rgb(0xE5, 0xEA, 0xF2),
                Color32::from_rgb(0x63, 0x6E, 0x82),
                Color32::from_rgb(0xFF, 0x69, 0x61),
                Color32::from_rgb(0x5D, 0xE2, 0x7A),
                Color32::from_rgb(0xFF, 0xD6, 0x0A),
                Color32::from_rgb(0x40, 0x9C, 0xFF),
                Color32::from_rgb(0x89, 0x88, 0xF3),
                Color32::from_rgb(0x70, 0xD7, 0xFF),
                Color32::from_rgb(0xFF, 0xFF, 0xFF),
            ],
        })
    }

    fn from_spec(spec: ThemeSpec) -> Self {
        Self {
            kind: spec.kind,
            is_dark_ui: spec.is_dark_ui,
            is_dark_term: spec.is_dark_term,
            bg_ribbon: spec.bg_ribbon,
            bg_rail: spec.bg_rail,
            bg_panel: spec.bg_panel,
            bg_surface: spec.bg_surface,
            bg_hover: spec.bg_hover,
            bg_terminal: spec.bg_terminal,
            tab_active_bg: spec.tab_active_bg,
            tab_inactive_bg: spec.tab_inactive_bg,
            fg_primary: spec.fg_primary,
            fg_muted: spec.fg_muted,
            term_fg: spec.term_fg,
            term_muted: spec.term_muted,
            accent: spec.accent,
            accent_secondary: spec.accent_secondary,
            border: spec.border,
            status_ok: spec.status_ok,
            status_warn: spec.status_warn,
            status_err: spec.status_err,
            cursor_bg: spec.cursor_bg,
            selection_bg: spec.selection_bg,
            ansi: spec.ansi,
        }
    }
}

struct ThemeSpec {
    kind: ThemeName,
    is_dark_ui: bool,
    is_dark_term: bool,
    bg_ribbon: Color32,
    bg_rail: Color32,
    bg_panel: Color32,
    bg_surface: Color32,
    bg_hover: Color32,
    bg_terminal: Color32,
    tab_active_bg: Color32,
    tab_inactive_bg: Color32,
    fg_primary: Color32,
    fg_muted: Color32,
    term_fg: Color32,
    term_muted: Color32,
    accent: Color32,
    accent_secondary: Color32,
    border: Color32,
    status_ok: Color32,
    status_warn: Color32,
    status_err: Color32,
    cursor_bg: Color32,
    selection_bg: Color32,
    ansi: [Color32; 16],
}

fn dim_color(c: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c.r() as u16 * 2 / 3) as u8,
        (c.g() as u16 * 2 / 3) as u8,
        (c.b() as u16 * 2 / 3) as u8,
        c.a(),
    )
}

/// Generates the built-in ambient backdrop texture painted behind floating islands.
pub fn generate_backdrop_image(style: ams_core::BackdropStyle, is_dark_ui: bool) -> egui::ColorImage {
    use ams_core::BackdropStyle;
    if matches!(style, BackdropStyle::Solid | BackdropStyle::Custom) {
        return egui::ColorImage::from_rgba_unmultiplied([2, 2], &[0u8; 16]);
    }
    const W: usize = 320;
    const H: usize = 200;
    let mut rgba = vec![0u8; W * H * 4];
    let blob = |nx: f32, ny: f32, cx: f32, cy: f32, sx: f32, sy: f32, falloff: f32| -> f32 {
        let dx = (nx - cx) * sx;
        let dy = (ny - cy) * sy;
        (-falloff * (dx * dx + dy * dy)).exp()
    };

    for y in 0..H {
        let ny = y as f32 / (H - 1) as f32;
        for x in 0..W {
            let nx = x as f32 / (W - 1) as f32;
            let (r, g, b) = match (style, is_dark_ui) {
                (BackdropStyle::Midnight, true) => {
                    let g1 = blob(nx, ny, 0.20, 0.14, 1.40, 1.25, 3.2);
                    let g2 = blob(nx, ny, 0.80, 0.84, 1.25, 1.30, 3.6);
                    let g3 = blob(nx, ny, 0.48, 0.08, 1.20, 1.35, 4.8);
                    (
                        11.0 + ny * 1.5 + g1 * 3.8 + g2 * 7.2 + g3 * 4.5,
                        12.0 + (1.0 - ny) * 2.5 + g1 * 9.5 + g2 * 4.2 + g3 * 10.0,
                        16.0 + (1.0 - ny) * 4.5 + g1 * 14.5 + g2 * 11.5 + g3 * 15.5,
                    )
                }
                (BackdropStyle::Midnight, false) => {
                    let g1 = blob(nx, ny, 0.20, 0.14, 1.40, 1.25, 3.2);
                    let g2 = blob(nx, ny, 0.80, 0.84, 1.25, 1.30, 3.6);
                    (
                        228.0 - g1 * 9.0 - g2 * 4.0,
                        232.0 - g1 * 4.0 - g2 * 7.0,
                        239.0 + g1 * 6.0 + g2 * 5.0,
                    )
                }
                (BackdropStyle::Nebula, true) => {
                    let g1 = blob(nx, ny, 0.16, 0.22, 1.35, 1.05, 3.0);
                    let g2 = blob(nx, ny, 0.82, 0.74, 1.15, 1.25, 3.2);
                    let g3 = blob(nx, ny, 0.52, 0.12, 1.10, 1.20, 4.4);
                    let g4 = blob(nx, ny, 0.26, 0.82, 1.25, 1.15, 4.0);
                    (
                        12.0 + ny * 7.0 + g1 * 18.0 + g2 * 68.0 + g3 * 36.0 + g4 * 42.0,
                        15.0 + nx * 6.0 + g1 * 56.0 + g2 * 28.0 + g3 * 42.0 + g4 * 22.0,
                        28.0 + (1.0 - ny) * 10.0 + g1 * 104.0 + g2 * 114.0 + g3 * 92.0 + g4 * 82.0,
                    )
                }
                (BackdropStyle::Nebula, false) => {
                    let g1 = blob(nx, ny, 0.18, 0.22, 1.30, 1.05, 3.0);
                    let g2 = blob(nx, ny, 0.82, 0.76, 1.15, 1.20, 3.2);
                    (
                        226.0 - ny * 6.0 - g1 * 16.0 - g2 * 4.0,
                        230.0 - nx * 4.0 - g1 * 6.0 - g2 * 14.0,
                        240.0 + g1 * 12.0 + g2 * 10.0,
                    )
                }
                (BackdropStyle::Aurora, true) => {
                    let g1 = blob(nx, ny, 0.18, 0.22, 1.35, 1.10, 3.0);
                    let g2 = blob(nx, ny, 0.80, 0.72, 1.20, 1.25, 3.4);
                    let g3 = blob(nx, ny, 0.50, 0.14, 1.15, 1.25, 4.8);
                    (
                        10.0 + ny * 5.0 + g1 * 12.0 + g2 * 20.0 + g3 * 14.0,
                        18.0 + nx * 8.0 + g1 * 76.0 + g2 * 56.0 + g3 * 64.0,
                        26.0 + (1.0 - ny) * 10.0 + g1 * 74.0 + g2 * 102.0 + g3 * 88.0,
                    )
                }
                (BackdropStyle::Aurora, false) => {
                    let g1 = blob(nx, ny, 0.20, 0.24, 1.30, 1.10, 3.0);
                    let g2 = blob(nx, ny, 0.80, 0.74, 1.20, 1.20, 3.2);
                    (
                        224.0 - g1 * 18.0 - g2 * 12.0,
                        236.0 + g1 * 10.0 - g2 * 2.0,
                        238.0 + g1 * 8.0 + g2 * 12.0,
                    )
                }
                (BackdropStyle::Ember, true) => {
                    let g1 = blob(nx, ny, 0.20, 0.22, 1.30, 1.10, 3.2);
                    let g2 = blob(nx, ny, 0.82, 0.74, 1.20, 1.25, 3.2);
                    let g3 = blob(nx, ny, 0.48, 0.14, 1.15, 1.20, 4.8);
                    (
                        16.0 + ny * 6.0 + g1 * 56.0 + g2 * 92.0 + g3 * 46.0,
                        12.0 + nx * 4.0 + g1 * 28.0 + g2 * 46.0 + g3 * 24.0,
                        24.0 + (1.0 - ny) * 8.0 + g1 * 76.0 + g2 * 30.0 + g3 * 54.0,
                    )
                }
                (BackdropStyle::Ember, false) => {
                    let g1 = blob(nx, ny, 0.22, 0.24, 1.25, 1.10, 3.0);
                    let g2 = blob(nx, ny, 0.80, 0.74, 1.20, 1.20, 3.2);
                    (
                        238.0 + g1 * 6.0 + g2 * 10.0,
                        232.0 - g1 * 6.0 - g2 * 8.0,
                        228.0 + g1 * 8.0 - g2 * 14.0,
                    )
                }
                (BackdropStyle::Solid | BackdropStyle::Custom, _) => unreachable!(),
            };
            // Subtle deterministic 1-LSB dither to prevent smooth dark gradient banding.
            let h = (x as u32)
                .wrapping_mul(0x9E37_79B1)
                ^ (y as u32).wrapping_mul(0x85EB_CA77);
            let h = (h ^ (h >> 15)).wrapping_mul(0xC2B2_AE35);
            let dither = ((h & 0xFF) as f32 / 255.0) - 0.5;
            let idx = (y * W + x) * 4;
            rgba[idx] = (r + dither).clamp(0.0, 255.0).round() as u8;
            rgba[idx + 1] = (g + dither).clamp(0.0, 255.0).round() as u8;
            rgba[idx + 2] = (b + dither).clamp(0.0, 255.0).round() as u8;
            rgba[idx + 3] = 255;
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([W, H], &rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_light_mode_does_not_change_the_app_theme() {
        let ctx = egui::Context::default();
        let theme = AppTheme::mono_ice();
        theme.apply_egui_visuals(&ctx);
        for system in [egui::Theme::Light, egui::Theme::Dark] {
            let input = egui::RawInput { system_theme: Some(system), ..Default::default() };
            let mut seen = None;
            ctx.run_ui(input, |ui| seen = Some((ui.visuals().window_fill, ui.visuals().dark_mode))).textures_delta.clear();
            assert_eq!(seen, Some((theme.bg_surface, true)), "{system:?}");
        }
    }

    #[test]
    fn secondary_buttons_stand_out_in_every_theme() {
        let (light, dark) = themes_by_brightness();
        for name in light.into_iter().chain(dark) {
            let t = AppTheme::from_name(name);
            let lum = |c: Color32| 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32;
            let (fill, outline) = t.button_colors(false);
            assert!((lum(outline) - lum(t.bg_surface)).abs() > 30.0, "{name:?} outline");
            assert!((lum(fill) - lum(t.fg_primary)).abs() > 90.0, "{name:?} label");
        }
    }

    #[test]
    fn all_themes_construct_and_cycle_cleanly() {
        assert_eq!(ThemeName::ALL.len(), 21);

        let mut cur = ThemeName::MonoIce;
        for expected in ThemeName::ALL {
            assert_eq!(cur, expected);
            let built = AppTheme::from_name(expected);
            assert_eq!(built.kind, expected);
            assert!(!expected.label().is_empty());
            assert_eq!(
                built.is_dark_ui,
                !matches!(
                    expected,
                    ThemeName::PaperLight
                        | ThemeName::SignalPaper
                        | ThemeName::MobaClassic
                        | ThemeName::Win2kSteel
                        | ThemeName::WarmParchment
                        | ThemeName::CupertinoSilver
                )
            );
            assert_eq!(built.is_dark_term, expected != ThemeName::PaperLight);
            cur = cur.next();
        }
        assert_eq!(cur, ThemeName::MonoIce);
    }

    #[test]
    fn layered_opacity_scales_only_intended_layers() {
        let base = AppTheme::mono_ice();
        let layered = base.clone().with_layered_opacity(0.75, 0.90, 1.0);
        assert_eq!(layered.bg_rail.a(), (255.0_f32 * 0.75).round() as u8);
        assert_eq!(layered.bg_panel.a(), (255.0_f32 * 0.90).round() as u8);
        assert_eq!(layered.bg_ribbon.a(), (255.0_f32 * 0.90).round() as u8);
        assert_eq!(layered.bg_terminal.a(), 255);
        // Modals, hover backgrounds, borders and typography must stay 100% opaque.
        assert_eq!(layered.bg_surface.a(), 255);
        assert_eq!(layered.bg_hover.a(), 255);
        assert_eq!(layered.fg_primary.a(), 255);
        assert_eq!(layered.border.a(), 255);
    }

    #[test]
    fn nebula_backdrop_generates_smooth_opaque_image() {
        let midnight = generate_backdrop_image(ams_core::BackdropStyle::Midnight, true);
        assert_eq!(midnight.resolution(), [320, 200]);
        assert!(midnight.pixels().iter().all(|c| c.a() == 255));
        let top_center = midnight.pixels()[154 + 16 * 320];
        let bot_right = midnight.pixels()[256 + 168 * 320];
        assert!(top_center.b() <= 52 && top_center.r() <= 24, "subtle dark midnight: {top_center:?}");
        assert!(top_center.b() > top_center.r(), "cool slate-blue bias: {top_center:?}");
        assert_ne!(top_center, bot_right);

        let img = generate_backdrop_image(ams_core::BackdropStyle::Nebula, true);
        assert_eq!(img.resolution(), [320, 200]);
        assert!(img.pixels().iter().all(|c| c.a() == 255));
        let top_left = img.pixels()[32 + 40 * 320];
        let bot_right = img.pixels()[265 + 150 * 320];
        assert!(top_left.b() > top_left.r(), "sapphire glow: {top_left:?}");
        assert!(bot_right.r() > top_left.r(), "purple glow: {bot_right:?}");
        assert_ne!(top_left, bot_right);
    }
}

/// Themes split into (dark, light) groups, keeping their usual order.
pub fn themes_by_brightness() -> (Vec<ams_core::ThemeName>, Vec<ams_core::ThemeName>) {
    ams_core::ThemeName::ALL
        .into_iter()
        .partition(|t| AppTheme::from_name(*t).is_dark_ui)
}
