//! Detailed 32x32 and 16x16 retro pixel-art icon engine for `ams-term`.
//!
//! All 44 Windows 2000/XP/MobaXterm-style icons are pre-rendered into compact,
//! zero-dependency raw RGBA atlases (`assets/icons_atlas_32.rgba` and
//! `assets/icons_atlas_16.rgba`) embedded directly in the binary. `PixelIconAtlas`
//! uploads both resolutions lazily on first use with nearest-neighbor
//! magnification so icons remain sharp at 16px, 24px, and 32px UI sizes.

use std::collections::HashMap;

use ams_core::IconPack;
use egui::{
    Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, Sense,
    Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};

use crate::signal_icons::{FileGlyph, draw_file_glyph, draw_signal_icon};

const ICON_COUNT: usize = 44;
const SIZE_32: usize = 32;
const SIZE_16: usize = 16;
const RGBA_LEN_32: usize = SIZE_32 * SIZE_32 * 4;
const RGBA_LEN_16: usize = SIZE_16 * SIZE_16 * 4;

const ATLAS_WIN2K_32: &[u8] = include_bytes!("../../../assets/icons_atlas_32.rgba");
const ATLAS_WIN2K_16: &[u8] = include_bytes!("../../../assets/icons_atlas_16.rgba");
const ATLAS_ISO_BEOS_32: &[u8] = include_bytes!("../../../assets/icons_atlas_iso_beos_32.rgba");
const ATLAS_ISO_BEOS_16: &[u8] = include_bytes!("../../../assets/icons_atlas_iso_beos_16.rgba");
const ATLAS_INDIE_ASEPRITE_32: &[u8] =
    include_bytes!("../../../assets/icons_atlas_indie_aseprite_32.rgba");
const ATLAS_INDIE_ASEPRITE_16: &[u8] =
    include_bytes!("../../../assets/icons_atlas_indie_aseprite_16.rgba");
const ATLAS_PC98_HARDWARE_32: &[u8] =
    include_bytes!("../../../assets/icons_atlas_pc98_hardware_32.rgba");
const ATLAS_PC98_HARDWARE_16: &[u8] =
    include_bytes!("../../../assets/icons_atlas_pc98_hardware_16.rgba");
const ATLAS_CRT_DITHER_32: &[u8] =
    include_bytes!("../../../assets/icons_atlas_crt_dither_32.rgba");
const ATLAS_CRT_DITHER_16: &[u8] =
    include_bytes!("../../../assets/icons_atlas_crt_dither_16.rgba");
const ATLAS_ANOMALY_EDITORIAL_32: &[u8] =
    include_bytes!("../../../assets/icons_atlas_anomaly_editorial_32.rgba");
const ATLAS_ANOMALY_EDITORIAL_16: &[u8] =
    include_bytes!("../../../assets/icons_atlas_anomaly_editorial_16.rgba");
const ATLAS_APPLE_CUPERTINO_32: &[u8] =
    include_bytes!("../../../assets/icons_atlas_apple_cupertino_32.rgba");
const ATLAS_APPLE_CUPERTINO_16: &[u8] =
    include_bytes!("../../../assets/icons_atlas_apple_cupertino_16.rgba");

fn pack_atlases(pack: IconPack) -> (&'static [u8], &'static [u8]) {
    match pack {
        IconPack::Win2kClassic => (ATLAS_WIN2K_32, ATLAS_WIN2K_16),
        IconPack::IsoBeos => (ATLAS_ISO_BEOS_32, ATLAS_ISO_BEOS_16),
        IconPack::IndieAseprite => (ATLAS_INDIE_ASEPRITE_32, ATLAS_INDIE_ASEPRITE_16),
        IconPack::Pc98Hardware => (ATLAS_PC98_HARDWARE_32, ATLAS_PC98_HARDWARE_16),
        IconPack::CrtDither => (ATLAS_CRT_DITHER_32, ATLAS_CRT_DITHER_16),
        IconPack::AnomalyEditorial => (ATLAS_ANOMALY_EDITORIAL_32, ATLAS_ANOMALY_EDITORIAL_16),
        IconPack::AppleCupertino | IconPack::Signal => {
            (ATLAS_APPLE_CUPERTINO_32, ATLAS_APPLE_CUPERTINO_16)
        }
    }
}

const PIXEL_TEX_OPTS: TextureOptions = TextureOptions {
    magnification: egui::TextureFilter::Nearest,
    minification: egui::TextureFilter::Linear,
    wrap_mode: egui::TextureWrapMode::ClampToEdge,
    mipmap_mode: None,
};

/// All 44 pixel-art icons used across the toolbar, activity rail, terminal
/// chrome, and file browser.
#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelIcon {
    // ---- Toolbar & App ----
    Logo = 0,
    NewSession = 1,
    Home = 2,
    SplitSingle = 3,
    SplitH = 4,
    SplitV = 5,
    SplitQuad = 6,
    MultiExec = 7,
    Sftp = 8,
    Tunnel = 9,
    Snippets = 10,
    AiRobot = 11,
    AiSpark = 12,
    Search = 13,
    CommandPalette = 14,
    Settings = 15,
    SidebarDock = 16,
    ExportLog = 17,
    // ---- Protocols & Shells ----
    SshServer = 18,
    ShellPowerShell = 19,
    ShellCmd = 20,
    ShellWsl = 21,
    ShellBash = 22,
    QuickConnect = 23,
    // ---- Tree & File Browser & Actions ----
    FolderClosed = 24,
    FolderOpen = 25,
    FileText = 26,
    FileCode = 27,
    FileArchive = 28,
    FileBinary = 29,
    FileParent = 30,
    StarOutline = 31,
    StarFilled = 32,
    Upload = 33,
    Download = 34,
    NewFolder = 35,
    Trash = 36,
    Refresh = 37,
    Edit = 38,
    Play = 39,
    Copy = 40,
    Key = 41,
    Duplicate = 42,
    Close = 43,
}

impl PixelIcon {
    /// Every icon variant, in display and atlas order.
    pub const ALL: &'static [PixelIcon] = &[
        PixelIcon::Logo,
        PixelIcon::NewSession,
        PixelIcon::Home,
        PixelIcon::SplitSingle,
        PixelIcon::SplitH,
        PixelIcon::SplitV,
        PixelIcon::SplitQuad,
        PixelIcon::MultiExec,
        PixelIcon::Sftp,
        PixelIcon::Tunnel,
        PixelIcon::Snippets,
        PixelIcon::AiRobot,
        PixelIcon::AiSpark,
        PixelIcon::Search,
        PixelIcon::CommandPalette,
        PixelIcon::Settings,
        PixelIcon::SidebarDock,
        PixelIcon::ExportLog,
        PixelIcon::SshServer,
        PixelIcon::ShellPowerShell,
        PixelIcon::ShellCmd,
        PixelIcon::ShellWsl,
        PixelIcon::ShellBash,
        PixelIcon::QuickConnect,
        PixelIcon::FolderClosed,
        PixelIcon::FolderOpen,
        PixelIcon::FileText,
        PixelIcon::FileCode,
        PixelIcon::FileArchive,
        PixelIcon::FileBinary,
        PixelIcon::FileParent,
        PixelIcon::StarOutline,
        PixelIcon::StarFilled,
        PixelIcon::Upload,
        PixelIcon::Download,
        PixelIcon::NewFolder,
        PixelIcon::Trash,
        PixelIcon::Refresh,
        PixelIcon::Edit,
        PixelIcon::Play,
        PixelIcon::Copy,
        PixelIcon::Key,
        PixelIcon::Duplicate,
        PixelIcon::Close,
    ];

    /// Atlas slot index (`0..44`).
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Stable snake_case identifier used for texture names, diagnostics, and tests.
    pub const fn name(self) -> &'static str {
        match self {
            PixelIcon::Logo => "logo",
            PixelIcon::NewSession => "new_session",
            PixelIcon::Home => "home",
            PixelIcon::SplitSingle => "split_single",
            PixelIcon::SplitH => "split_h",
            PixelIcon::SplitV => "split_v",
            PixelIcon::SplitQuad => "split_quad",
            PixelIcon::MultiExec => "multi_exec",
            PixelIcon::Sftp => "sftp",
            PixelIcon::Tunnel => "tunnel",
            PixelIcon::Snippets => "snippets",
            PixelIcon::AiRobot => "ai_robot",
            PixelIcon::AiSpark => "ai_spark",
            PixelIcon::Search => "search",
            PixelIcon::CommandPalette => "command_palette",
            PixelIcon::Settings => "settings",
            PixelIcon::SidebarDock => "sidebar_dock",
            PixelIcon::ExportLog => "export_log",
            PixelIcon::SshServer => "ssh_server",
            PixelIcon::ShellPowerShell => "shell_power_shell",
            PixelIcon::ShellCmd => "shell_cmd",
            PixelIcon::ShellWsl => "shell_wsl",
            PixelIcon::ShellBash => "shell_bash",
            PixelIcon::QuickConnect => "quick_connect",
            PixelIcon::FolderClosed => "folder_closed",
            PixelIcon::FolderOpen => "folder_open",
            PixelIcon::FileText => "file_text",
            PixelIcon::FileCode => "file_code",
            PixelIcon::FileArchive => "file_archive",
            PixelIcon::FileBinary => "file_binary",
            PixelIcon::FileParent => "file_parent",
            PixelIcon::StarOutline => "star_outline",
            PixelIcon::StarFilled => "star_filled",
            PixelIcon::Upload => "upload",
            PixelIcon::Download => "download",
            PixelIcon::NewFolder => "new_folder",
            PixelIcon::Trash => "trash",
            PixelIcon::Refresh => "refresh",
            PixelIcon::Edit => "edit",
            PixelIcon::Play => "play",
            PixelIcon::Copy => "copy",
            PixelIcon::Key => "key",
            PixelIcon::Duplicate => "duplicate",
            PixelIcon::Close => "close",
        }
    }
}

/// Module-level alias for [`PixelIcon::ALL`].
#[allow(dead_code)]
pub const ALL: &[PixelIcon] = PixelIcon::ALL;

fn slice_icon_rgba(atlas: &[u8], stride: usize, index: usize) -> &[u8] {
    let start = index * stride;
    &atlas[start..start + stride]
}

/// Returns the 32x32 RGBA pixel buffer (`4096` bytes) for `icon` in `pack`.
#[allow(dead_code)]
pub fn icon_rgba_for_pack(pack: IconPack, icon: PixelIcon) -> Vec<u8> {
    let (a32, _) = pack_atlases(pack);
    debug_assert_eq!(a32.len(), ICON_COUNT * RGBA_LEN_32);
    slice_icon_rgba(a32, RGBA_LEN_32, icon.index()).to_vec()
}

/// Returns the 16x16 RGBA pixel buffer (`1024` bytes) for `icon` in `pack`.
#[allow(dead_code)]
pub fn icon_rgba_16_for_pack(pack: IconPack, icon: PixelIcon) -> Vec<u8> {
    let (_, a16) = pack_atlases(pack);
    debug_assert_eq!(a16.len(), ICON_COUNT * RGBA_LEN_16);
    slice_icon_rgba(a16, RGBA_LEN_16, icon.index()).to_vec()
}

/// Builds the 32x32 [`ColorImage`] for an icon in `pack`.
pub fn icon_image_for_pack(pack: IconPack, icon: PixelIcon) -> ColorImage {
    let (a32, _) = pack_atlases(pack);
    debug_assert_eq!(a32.len(), ICON_COUNT * RGBA_LEN_32);
    let bytes = slice_icon_rgba(a32, RGBA_LEN_32, icon.index());
    ColorImage::from_rgba_unmultiplied([SIZE_32, SIZE_32], bytes)
}

/// Builds the 16x16 [`ColorImage`] for an icon in `pack`.
pub fn icon_image_16_for_pack(pack: IconPack, icon: PixelIcon) -> ColorImage {
    let (_, a16) = pack_atlases(pack);
    debug_assert_eq!(a16.len(), ICON_COUNT * RGBA_LEN_16);
    let bytes = slice_icon_rgba(a16, RGBA_LEN_16, icon.index());
    ColorImage::from_rgba_unmultiplied([SIZE_16, SIZE_16], bytes)
}

/// Returns the 32x32 RGBA pixel buffer (`4096` bytes) for `icon`.
#[allow(dead_code)]
pub fn icon_rgba(icon: PixelIcon) -> Vec<u8> {
    icon_rgba_for_pack(IconPack::Win2kClassic, icon)
}

/// Returns the 16x16 RGBA pixel buffer (`1024` bytes) for `icon`.
#[allow(dead_code)]
pub fn icon_rgba_16(icon: PixelIcon) -> Vec<u8> {
    icon_rgba_16_for_pack(IconPack::Win2kClassic, icon)
}

/// Builds the 32x32 [`ColorImage`] for an icon.
#[allow(dead_code)]
pub fn icon_image(icon: PixelIcon) -> ColorImage {
    icon_image_for_pack(IconPack::Win2kClassic, icon)
}

/// Builds the 16x16 [`ColorImage`] for crisp sidebar/tab rendering.
#[allow(dead_code)]
pub fn icon_image_16(icon: PixelIcon) -> ColorImage {
    icon_image_16_for_pack(IconPack::Win2kClassic, icon)
}

// ============================================================================
// Dual-Resolution Atlas (32x32 + 16x16)
// ============================================================================

/// Lazily-populated cache of dual-resolution (`32x32` and `16x16`) retro pixel
/// icon textures supporting live [`IconPack`] switching.
///
/// Call [`PixelIconAtlas::ensure_loaded_pack`] once per frame (idempotent and
/// cheap after the first call), then paint icons via [`PixelIconAtlas::paint`],
/// [`PixelIconAtlas::image`], or [`PixelIconAtlas::image_tinted`].
pub struct PixelIconAtlas {
    active_pack: IconPack,
    loaded_pack: Option<IconPack>,
    textures_32: HashMap<PixelIcon, TextureHandle>,
    textures_16: HashMap<PixelIcon, TextureHandle>,
    preview_textures: HashMap<(IconPack, PixelIcon), TextureHandle>,
    vector_tint: Color32,
}

impl Default for PixelIconAtlas {
    fn default() -> Self {
        Self {
            active_pack: IconPack::default(),
            loaded_pack: None,
            textures_32: HashMap::new(),
            textures_16: HashMap::new(),
            preview_textures: HashMap::new(),
            vector_tint: Color32::from_rgb(0xE6, 0xE9, 0xEF),
        }
    }
}

impl PixelIconAtlas {
    /// Four representative icons rendered on Settings pack-picker cards.
    pub const PREVIEW_ICONS: [PixelIcon; 4] = [
        PixelIcon::Logo,
        PixelIcon::ShellPowerShell,
        PixelIcon::Sftp,
        PixelIcon::AiRobot,
    ];

    /// Currently active icon pack.
    #[allow(dead_code)]
    pub fn active_pack(&self) -> IconPack {
        self.active_pack
    }

    /// Uploads every 32x32 and 16x16 icon texture once on first use for the active pack.
    #[allow(dead_code)]
    pub fn ensure_loaded(&mut self, ctx: &egui::Context) {
        self.ensure_loaded_pack(ctx, self.active_pack);
    }

    /// Ensures all 44 dual-res textures are loaded for `pack`, swapping packs cleanly.
    pub fn ensure_loaded_pack(&mut self, ctx: &egui::Context, pack: IconPack) {
        if self.loaded_pack == Some(pack)
            && self.textures_32.len() == PixelIcon::ALL.len()
            && self.textures_16.len() == PixelIcon::ALL.len()
        {
            return;
        }
        if self.loaded_pack != Some(pack) {
            self.textures_32.clear();
            self.textures_16.clear();
        }
        self.active_pack = pack;
        self.loaded_pack = Some(pack);

        for &icon in PixelIcon::ALL {
            if !self.textures_32.contains_key(&icon) {
                let tex_name = if pack == IconPack::Win2kClassic {
                    format!("ams_pixel_icon32_{}", icon.name())
                } else {
                    format!("ams_pixel_icon32_{}_{}", pack.slug(), icon.name())
                };
                let handle =
                    ctx.load_texture(tex_name, icon_image_for_pack(pack, icon), PIXEL_TEX_OPTS);
                self.textures_32.insert(icon, handle);
            }
            if !self.textures_16.contains_key(&icon) {
                let tex_name = if pack == IconPack::Win2kClassic {
                    format!("ams_pixel_icon16_{}", icon.name())
                } else {
                    format!("ams_pixel_icon16_{}_{}", pack.slug(), icon.name())
                };
                let handle = ctx.load_texture(
                    tex_name,
                    icon_image_16_for_pack(pack, icon),
                    PIXEL_TEX_OPTS,
                );
                self.textures_16.insert(icon, handle);
            }
        }
    }

    /// Loads small Settings preview thumbnails for every [`IconPack`] once on demand.
    pub fn ensure_previews_loaded(&mut self, ctx: &egui::Context) {
        if self.preview_textures.len() == IconPack::ALL.len() * Self::PREVIEW_ICONS.len() {
            return;
        }
        for pack in IconPack::ALL {
            for &icon in &Self::PREVIEW_ICONS {
                self.preview_textures.entry((pack, icon)).or_insert_with(|| {
                    ctx.load_texture(
                        format!("ams_pixel_preview32_{}_{}", pack.slug(), icon.name()),
                        icon_image_for_pack(pack, icon),
                        PIXEL_TEX_OPTS,
                    )
                });
            }
        }
    }

    /// Sets the fallback tint used by the crisp vector icon pack (`AppleCupertino`).
    pub fn set_vector_tint(&mut self, tint: Color32) {
        self.vector_tint = tint;
    }

    /// Paints an icon in `tint`. Crisp vector packs take the colour as is; pixel-art packs keep
    /// their own palette but are washed with a hint of it so categories still read apart.
    pub fn paint_tinted(&self, painter: &egui::Painter, icon: PixelIcon, rect: Rect, tint: Color32) {
        if icon == PixelIcon::Logo {
            crate::signal_icons::draw_app_logo(painter, rect);
            return;
        }
        if is_vector_pack(self.active_pack) {
            draw_vector_icon(self.active_pack, painter, icon, rect, tint);
        } else {
            let wash = |c: u8| (255.0 - (255.0 - c as f32) * 0.6) as u8;
            self.paint(painter, icon, rect, Color32::from_rgb(wash(tint.r()), wash(tint.g()), wash(tint.b())));
        }
    }

    /// Paints the icon of the file `name`, whose category is `icon`. Vector packs draw a glyph
    /// for each kind of file; pixel-art packs have only the categories.
    pub fn paint_file(&self, painter: &egui::Painter, icon: PixelIcon, name: &str, rect: Rect, tint: Color32) {
        let folder = matches!(icon, PixelIcon::FolderClosed | PixelIcon::FileParent);
        if folder || !is_vector_pack(self.active_pack) {
            self.paint_tinted(painter, icon, rect, tint);
            return;
        }
        let tint = if tint == Color32::WHITE { self.vector_tint } else { tint };
        let tint = if self.active_pack == IconPack::AppleCupertino { cupertino_tint(icon, tint) } else { tint };
        draw_file_glyph(painter, FileGlyph::of(name), rect, tint);
    }

    /// Box for the dock's icons. The Signal glyphs leave a margin inside theirs, so they need a
    /// bigger one to look the same size as the other packs.
    pub fn dock_icon_size(&self, size: f32) -> f32 {
        if self.active_pack == IconPack::Signal { size * 1.2 } else { size }
    }

    /// Paints an icon in an explicit semantic color when the active pack supports
    /// tinting (Cupertino SF). Legacy pixel-art packs keep their original palette.
    pub fn paint_colored(&self, painter: &egui::Painter, icon: PixelIcon, rect: Rect, color: Color32) {
        if icon == PixelIcon::Logo {
            crate::signal_icons::draw_app_logo(painter, rect);
            return;
        }
        if is_vector_pack(self.active_pack) {
            draw_vector_icon(self.active_pack, painter, icon, rect, color);
        } else {
            self.paint(painter, icon, rect, Color32::WHITE);
        }
    }

    /// Paints a preview icon belonging to any `pack` (used in Settings cards).
    pub fn paint_preview(
        &self,
        painter: &egui::Painter,
        pack: IconPack,
        icon: PixelIcon,
        rect: Rect,
    ) {
        if icon == PixelIcon::Logo {
            crate::signal_icons::draw_app_logo(painter, rect);
            return;
        }
        if pack == IconPack::Signal {
            let tint = Color32::from_rgb(0xDD, 0xDE, 0xE2);
            draw_signal_icon(painter, icon, rect, tint);
            return;
        }
        if pack == IconPack::AppleCupertino {
            let tint = match icon {
                PixelIcon::Logo | PixelIcon::ShellPowerShell | PixelIcon::ShellCmd
                | PixelIcon::ShellWsl | PixelIcon::ShellBash => Color32::WHITE,
                _ => Color32::from_rgb(0x5A, 0xA7, 0xFF),
            };
            draw_cupertino_icon(painter, icon, rect, tint);
            return;
        }
        if let Some(tex) = self.preview_textures.get(&(pack, icon)) {
            painter.image(
                tex.id(),
                rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }

    /// Returns the loaded 32x32 texture handle for `icon`, if
    /// [`Self::ensure_loaded`] has already run.
    #[allow(dead_code)]
    pub fn get(&self, icon: PixelIcon) -> Option<&TextureHandle> {
        self.textures_32.get(&icon)
    }

    /// Returns the loaded 16x16 texture handle for `icon`, if
    /// [`Self::ensure_loaded`] has already run.
    #[allow(dead_code)]
    pub fn get_16(&self, icon: PixelIcon) -> Option<&TextureHandle> {
        self.textures_16.get(&icon)
    }

    /// Blits an icon into `rect` with a multiplicative `tint`
    /// (`Color32::WHITE` keeps the original retro colors).
    ///
    /// Uses the `16x16` sprite sheet when painted at `<= 18px` and the `32x32`
    /// sprite sheet for ribbon and larger sizes.
    pub fn paint(&self, painter: &egui::Painter, icon: PixelIcon, rect: Rect, tint: Color32) {
        if icon == PixelIcon::Logo {
            crate::signal_icons::draw_app_logo(painter, rect);
            return;
        }
        if is_vector_pack(self.active_pack) {
            let color = if tint == Color32::WHITE {
                self.vector_tint
            } else {
                tint
            };
            draw_vector_icon(self.active_pack, painter, icon, rect, color);
            return;
        }
        let tex = if rect.width().max(rect.height()) <= 18.0 {
            self.textures_16
                .get(&icon)
                .or_else(|| self.textures_32.get(&icon))
        } else {
            self.textures_32.get(&icon)
        };
        if let Some(tex) = tex {
            painter.image(
                tex.id(),
                rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                tint,
            );
        }
    }

    /// Renders crisp, un-tinted pixel art at `size` x `size` and returns the
    /// allocated [`Response`].
    pub fn image(&self, ui: &mut Ui, icon: PixelIcon, size: f32) -> Response {
        self.image_tinted(ui, icon, size, Color32::WHITE)
    }

    /// Renders crisp pixel art at `size` x `size` multiplied by `tint`.
    pub fn image_tinted(
        &self,
        ui: &mut Ui,
        icon: PixelIcon,
        size: f32,
        tint: Color32,
    ) -> Response {
        let (rect, response) =
            ui.allocate_exact_size(Vec2::splat(size.max(1.0)), Sense::hover());
        self.paint(ui.painter(), icon, rect, tint);
        response
    }

    /// Picks the most fitting pixel icon for a file-browser row.
    ///
    /// Directories use the amber folder, `..` uses the parent-folder sprite,
    /// and files are categorized by extension (source/config, archive, binary,
    /// or plain text). Matching is ASCII case-insensitive.
    #[allow(dead_code)]
    pub fn file_icon_for_name(name: &str, is_dir: bool) -> PixelIcon {
        let trimmed = name.trim();
        if trimmed == ".." || trimmed == "." {
            return PixelIcon::FileParent;
        }
        if is_dir {
            return PixelIcon::FolderClosed;
        }

        let lower = trimmed.to_ascii_lowercase();
        let base = lower
            .rsplit(|c| c == '/' || c == '\\')
            .next()
            .unwrap_or(lower.as_str());
        let ext = match base.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => ext,
            _ => "",
        };

        match ext {
            // Source code, scripts, markup, data/config formats
            "rs" | "py" | "pyw" | "pyi" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "c"
            | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "go" | "java" | "kt" | "kts" | "cs"
            | "rb" | "php" | "pl" | "pm" | "sh" | "bash" | "zsh" | "fish" | "ps1" | "psm1"
            | "psd1" | "bat" | "cmd" | "html" | "htm" | "css" | "scss" | "sass" | "less"
            | "json" | "jsonc" | "yaml" | "yml" | "toml" | "xml" | "ini" | "cfg" | "conf"
            | "sql" | "vue" | "svelte" | "lua" | "swift" | "dart" | "scala" | "gradle"
            | "dockerfile" | "makefile" | "mk" => PixelIcon::FileCode,
            // Archives and packaged bundles
            "zip" | "tar" | "gz" | "gzip" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "zst"
            | "lz4" | "cab" | "jar" | "whl" | "deb" | "rpm" => PixelIcon::FileArchive,
            // Compiled / binary blobs
            "bin" | "exe" | "dll" | "so" | "dylib" | "o" | "obj" | "a" | "lib" | "class"
            | "pyc" | "pyo" | "pdb" | "dmg" | "msi" | "wasm" | "dat" | "iso" | "img" => {
                PixelIcon::FileBinary
            }
            // Plain text, logs, documentation, and anything unknown
            _ => match base {
                "makefile" | "dockerfile" | "cmakelists.txt" | "cargo.lock" | "cargo.toml"
                | "justfile" | "rakefile" | "gemfile" | "vagrantfile" | "procfile" => {
                    PixelIcon::FileCode
                }
                _ => PixelIcon::FileText,
            },
        }
    }
}

/// Free-function convenience wrapper around [`PixelIconAtlas::file_icon_for_name`].
#[allow(dead_code)]
pub fn file_icon_for_name(name: &str, is_dir: bool) -> PixelIcon {
    PixelIconAtlas::file_icon_for_name(name, is_dir)
}

// ============================================================================
// Reusable toolbar / rail widgets
// ============================================================================

/// Renders a MobaXterm-style ribbon button with a 32x32 (or 16x16 compact)
/// retro pixel-art icon and a crisp 10px label.
#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
pub fn toolbar_button(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    label: &str,
    active: bool,
    compact: bool,
    accent: Color32,
    fg: Color32,
    muted: Color32,
    bg_active: Color32,
    bg_hover: Color32,
    border: Color32,
) -> Response {
    let font = FontId::proportional(10.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::WHITE);
    let label_size = galley.size();

    let (icon_size, pad_x, pad_y, gap, width, height) = if compact {
        let icon_size = 16.0_f32;
        let pad_x = 6.0_f32;
        let gap = 4.0_f32;
        let width = pad_x + icon_size + gap + label_size.x + pad_x;
        let height = 24.0_f32.max(label_size.y + 8.0);
        (icon_size, pad_x, 0.0_f32, gap, width, height)
    } else {
        let icon_size = 32.0_f32;
        let pad_x = 5.0_f32;
        let pad_y = 3.0_f32;
        let gap = 2.0_f32;
        let content_w = label_size.x.max(icon_size);
        let width = (content_w + pad_x * 2.0).max(46.0);
        let height = pad_y + icon_size + gap + label_size.y + pad_y;
        (icon_size, pad_x, pad_y, gap, width, height)
    };

    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(7);
    let text_color = if active || hovered { fg } else { muted };

    let painter = ui.painter();
    let fill = if active {
        bg_active
    } else if hovered {
        bg_hover
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, radius, fill);
    }
    if active {
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, accent),
            StrokeKind::Inside,
        );
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 6.0, rect.bottom() - 3.0),
            Pos2::new(rect.right() - 6.0, rect.bottom() - 1.0),
        );
        painter.rect_filled(bar, CornerRadius::same(8), accent);
    } else if hovered {
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
    }

    if compact {
        let icon_min = Pos2::new(
            (rect.left() + pad_x).round(),
            (rect.center().y - icon_size * 0.5).round(),
        );
        let icon_rect = Rect::from_min_size(icon_min, Vec2::splat(icon_size));
        atlas.paint(painter, icon, icon_rect, Color32::WHITE);
        let text_pos = Pos2::new(
            (icon_rect.right() + gap).round(),
            (rect.center().y - label_size.y * 0.5).round(),
        );
        painter.galley_with_override_text_color(text_pos, galley, text_color);
    } else {
        let icon_min = Pos2::new(
            (rect.center().x - icon_size * 0.5).round(),
            (rect.top() + pad_y).round(),
        );
        let icon_rect = Rect::from_min_size(icon_min, Vec2::splat(icon_size));
        atlas.paint(painter, icon, icon_rect, Color32::WHITE);
        let text_pos = Pos2::new(
            (rect.center().x - label_size.x * 0.5).round(),
            (icon_rect.bottom() + gap).round(),
        );
        painter.galley_with_override_text_color(text_pos, galley, text_color);
    }

    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Renders a compact icon-only button (`size` x `size` pixel icon inside a
/// `size + 8` clickable square, at least 24x24) with a subtle hover plate and
/// the given tooltip.
pub fn icon_button(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    size: f32,
    tooltip: &str,
) -> Response {
    let icon_size = size.max(8.0);
    let button_size = (icon_size + 8.0).max(24.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(button_size), Sense::click());
    let hovered = response.hovered();
    let (hover_fill, hover_stroke) = {
        let visuals = ui.visuals();
        (
            visuals.widgets.hovered.bg_fill,
            visuals.widgets.hovered.bg_stroke.color,
        )
    };

    let painter = ui.painter();
    if hovered {
        let radius = CornerRadius::same(8);
        painter.rect_filled(rect, radius, hover_fill);
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, hover_stroke),
            StrokeKind::Inside,
        );
    }

    let icon_rect = Rect::from_min_size(
        Pos2::new(
            (rect.center().x - icon_size * 0.5).round(),
            (rect.center().y - icon_size * 0.5).round(),
        ),
        Vec2::splat(icon_size),
    );
    atlas.paint(painter, icon, icon_rect, Color32::WHITE);

    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

// ============================================================================
// Cupertino SF vector icon set
// ============================================================================

fn is_vector_pack(pack: IconPack) -> bool {
    matches!(pack, IconPack::Signal | IconPack::AppleCupertino)
}

fn draw_vector_icon(
    pack: IconPack,
    painter: &egui::Painter,
    icon: PixelIcon,
    rect: Rect,
    tint: Color32,
) {
    if pack == IconPack::Signal {
        draw_signal_icon(painter, icon, rect, tint);
    } else {
        draw_cupertino_icon(painter, icon, rect, tint);
    }
}

fn cupertino_arc(cx: f32, cy: f32, r: f32, start_deg: f32, end_deg: f32, steps: usize) -> Vec<(f32, f32)> {
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps.max(1) as f32;
            let a = (start_deg + (end_deg - start_deg) * t).to_radians();
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

fn cupertino_star_points(cx: f32, cy: f32, outer: f32, inner: f32) -> Vec<(f32, f32)> {
    (0..10)
        .map(|i| {
            let a = (-90.0 + i as f32 * 36.0).to_radians();
            let r = if i % 2 == 0 { outer } else { inner };
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// Some Cupertino icons have a colour of their own.
fn cupertino_tint(icon: PixelIcon, tint: Color32) -> Color32 {
    match icon {
        PixelIcon::FolderClosed
        | PixelIcon::FolderOpen
        | PixelIcon::FileParent
        | PixelIcon::NewFolder => Color32::from_rgb(0x5A, 0xA7, 0xFF),
        PixelIcon::StarFilled => Color32::from_rgb(0xFF, 0xD6, 0x0A),
        PixelIcon::FileCode => Color32::from_rgb(0x64, 0xD2, 0xFF),
        PixelIcon::FileArchive => Color32::from_rgb(0xF5, 0xA6, 0x23),
        PixelIcon::FileBinary => Color32::from_rgb(0xC7, 0x92, 0xEA),
        _ => tint,
    }
}

fn draw_cupertino_icon(painter: &egui::Painter, icon: PixelIcon, rect: Rect, tint: Color32) {
    let tint = cupertino_tint(icon, tint);
    let s = rect.width().min(rect.height()).max(4.0);
    let ox = rect.center().x - s * 0.5;
    let oy = rect.center().y - s * 0.5;
    let p = |x: f32, y: f32| Pos2::new(ox + x / 24.0 * s, oy + y / 24.0 * s);
    let sw = (s * 0.072).clamp(1.25, 2.0);
    let stroke = Stroke::new(sw, tint);
    let line = |a: (f32, f32), b: (f32, f32)| {
        painter.line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
    };
    let poly = |points: &[(f32, f32)]| {
        let pts = points.iter().map(|&(x, y)| p(x, y)).collect::<Vec<_>>();
        painter.add(Shape::line(pts, stroke));
    };
    let closed = |points: &[(f32, f32)]| {
        let pts = points.iter().map(|&(x, y)| p(x, y)).collect::<Vec<_>>();
        painter.add(Shape::closed_line(pts, Stroke::new(sw, tint)));
    };
    let fill_poly = |points: &[(f32, f32)]| {
        let pts = points.iter().map(|&(x, y)| p(x, y)).collect::<Vec<_>>();
        painter.add(Shape::convex_polygon(pts, tint, Stroke::NONE));
    };
    let circle = |cx: f32, cy: f32, r: f32| {
        painter.circle_stroke(p(cx, cy), r / 24.0 * s, Stroke::new(sw, tint));
    };
    let dot = |cx: f32, cy: f32, r: f32| {
        painter.circle_filled(p(cx, cy), r / 24.0 * s, tint);
    };
    let radius_px = |units: f32| -> u8 { (units / 24.0 * s).round().clamp(1.0, 255.0) as u8 };
    let rrect = |x: f32, y: f32, w: f32, h: f32, rad: f32| {
        let rr = Rect::from_min_max(p(x, y), p(x + w, y + h));
        painter.rect_stroke(
            rr,
            CornerRadius::same(radius_px(rad)),
            Stroke::new(sw, tint),
            StrokeKind::Inside,
        );
    };
    let fill_rrect = |x: f32, y: f32, w: f32, h: f32, rad: f32, fill: Color32| {
        let rr = Rect::from_min_max(p(x, y), p(x + w, y + h));
        painter.rect_filled(rr, CornerRadius::same(radius_px(rad)), fill);
    };
    let prompt_glyph = |color: Color32| {
        let color = if color == Color32::WHITE && tint != Color32::WHITE {
            tint
        } else {
            color
        };
        let st = Stroke::new((s * 0.085).clamp(1.4, 2.3), color);
        painter.line_segment([p(7.0, 8.4), p(10.8, 12.0)], st);
        painter.line_segment([p(10.8, 12.0), p(7.0, 15.6)], st);
        painter.line_segment([p(13.0, 15.8), p(17.0, 15.8)], st);
    };

    match icon {
        PixelIcon::Logo => crate::signal_icons::draw_app_logo(painter, rect),
        PixelIcon::ShellPowerShell => {
            fill_rrect(2.0, 2.5, 20.0, 19.0, 5.0, Color32::from_rgb(0x1F, 0x6F, 0xE5));
            prompt_glyph(Color32::WHITE);
        }
        PixelIcon::ShellCmd => {
            fill_rrect(2.0, 2.5, 20.0, 19.0, 5.0, Color32::from_rgb(0x4B, 0x52, 0x61));
            prompt_glyph(Color32::WHITE);
        }
        PixelIcon::ShellWsl => {
            fill_rrect(2.0, 2.5, 20.0, 19.0, 5.0, Color32::from_rgb(0x14, 0x17, 0x1D));
            let rr = Rect::from_min_max(p(2.0, 2.5), p(22.0, 21.5));
            painter.rect_stroke(
                rr,
                CornerRadius::same(radius_px(5.0)),
                Stroke::new(1.0, Color32::from_white_alpha(40)),
                StrokeKind::Inside,
            );
            let st = Stroke::new((s * 0.085).clamp(1.4, 2.3), Color32::from_rgb(0xF6, 0xA6, 0x23));
            painter.line_segment([p(7.0, 8.4), p(10.8, 12.0)], st);
            painter.line_segment([p(10.8, 12.0), p(7.0, 15.6)], st);
            painter.line_segment([p(13.0, 15.8), p(17.0, 15.8)], st);
        }
        PixelIcon::ShellBash => {
            fill_rrect(2.0, 2.5, 20.0, 19.0, 5.0, Color32::from_rgb(0x2E, 0x34, 0x40));
            prompt_glyph(Color32::from_rgb(0x6E, 0xE7, 0x87));
        }
        PixelIcon::Home => {
            poly(&[(3.2, 11.2), (12.0, 3.8), (20.8, 11.2)]);
            poly(&[(5.6, 9.6), (5.6, 20.2), (18.4, 20.2), (18.4, 9.6)]);
            poly(&[(10.0, 20.2), (10.0, 14.4), (14.0, 14.4), (14.0, 20.2)]);
        }
        PixelIcon::NewSession => {
            line((12.0, 5.0), (12.0, 19.0));
            line((5.0, 12.0), (19.0, 12.0));
        }
        PixelIcon::SplitSingle => rrect(3.5, 4.5, 17.0, 15.0, 3.5),
        PixelIcon::SplitH => {
            rrect(3.0, 4.5, 18.0, 15.0, 3.5);
            line((12.0, 4.5), (12.0, 19.5));
        }
        PixelIcon::SplitV => {
            rrect(3.0, 4.5, 18.0, 15.0, 3.5);
            line((3.0, 12.0), (21.0, 12.0));
        }
        PixelIcon::SplitQuad => {
            rrect(3.0, 4.5, 18.0, 15.0, 3.5);
            line((12.0, 4.5), (12.0, 19.5));
            line((3.0, 12.0), (21.0, 12.0));
        }
        PixelIcon::MultiExec => {
            dot(12.0, 12.0, 2.1);
            let right1 = cupertino_arc(12.0, 12.0, 5.2, -52.0, 52.0, 8);
            let left1 = cupertino_arc(12.0, 12.0, 5.2, 128.0, 232.0, 8);
            let right2 = cupertino_arc(12.0, 12.0, 9.0, -48.0, 48.0, 10);
            let left2 = cupertino_arc(12.0, 12.0, 9.0, 132.0, 228.0, 10);
            poly(&right1);
            poly(&left1);
            poly(&right2);
            poly(&left2);
        }
        PixelIcon::Sftp => {
            closed(&[
                (3.0, 7.0),
                (9.0, 7.0),
                (11.0, 9.5),
                (21.0, 9.5),
                (21.0, 19.0),
                (3.0, 19.0),
            ]);
            line((9.3, 16.5), (9.3, 12.0));
            poly(&[(7.5, 13.7), (9.3, 11.9), (11.1, 13.7)]);
            line((14.7, 12.0), (14.7, 16.5));
            poly(&[(12.9, 14.8), (14.7, 16.6), (16.5, 14.8)]);
        }
        PixelIcon::Tunnel => {
            line((4.5, 8.5), (19.0, 8.5));
            poly(&[(15.8, 5.6), (19.2, 8.5), (15.8, 11.4)]);
            line((19.5, 15.5), (5.0, 15.5));
            poly(&[(8.2, 12.6), (4.8, 15.5), (8.2, 18.4)]);
        }
        PixelIcon::Snippets => {
            poly(&[(9.0, 6.5), (4.5, 12.0), (9.0, 17.5)]);
            poly(&[(15.0, 6.5), (19.5, 12.0), (15.0, 17.5)]);
            line((13.4, 5.6), (10.6, 18.4));
        }
        PixelIcon::AiRobot | PixelIcon::AiSpark => {
            let big = icon == PixelIcon::AiRobot;
            let (cx, cy, outer) = if big { (10.5, 11.2, 6.8) } else { (12.0, 12.0, 8.5) };
            let spark = |cx: f32, cy: f32, outer: f32| {
                let inner = outer * 0.30;
                closed(&[
                    (cx, cy - outer),
                    (cx + inner, cy - inner),
                    (cx + outer, cy),
                    (cx + inner, cy + inner),
                    (cx, cy + outer),
                    (cx - inner, cy + inner),
                    (cx - outer, cy),
                    (cx - inner, cy - inner),
                ]);
            };
            spark(cx, cy, outer);
            if big {
                spark(18.0, 18.2, 3.2);
                dot(18.0, 5.2, 1.2);
            } else {
                dot(cx, cy, 1.8);
            }
        }
        PixelIcon::Search => {
            circle(10.3, 10.3, 5.6);
            line((14.6, 14.6), (20.2, 20.2));
        }
        PixelIcon::CommandPalette => {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "⌘",
                FontId::proportional(s * 0.94),
                tint,
            );
        }
        PixelIcon::Settings => {
            line((4.0, 6.5), (8.8, 6.5));
            line((13.2, 6.5), (20.0, 6.5));
            circle(11.0, 6.5, 2.1);
            line((4.0, 12.0), (13.3, 12.0));
            line((17.7, 12.0), (20.0, 12.0));
            circle(15.5, 12.0, 2.1);
            line((4.0, 17.5), (6.3, 17.5));
            line((10.7, 17.5), (20.0, 17.5));
            circle(8.5, 17.5, 2.1);
        }
        PixelIcon::SidebarDock => {
            rrect(3.0, 4.5, 18.0, 15.0, 4.0);
            line((9.0, 4.5), (9.0, 19.5));
        }
        PixelIcon::ExportLog => {
            poly(&[(4.0, 14.5), (4.0, 20.0), (20.0, 20.0), (20.0, 14.5)]);
            line((12.0, 16.0), (12.0, 4.0));
            poly(&[(7.4, 8.6), (12.0, 4.0), (16.6, 8.6)]);
        }
        PixelIcon::SshServer => {
            rrect(3.5, 4.0, 17.0, 6.5, 2.8);
            rrect(3.5, 13.5, 17.0, 6.5, 2.8);
            dot(7.2, 7.25, 1.1);
            dot(7.2, 16.75, 1.1);
            line((11.0, 7.25), (17.2, 7.25));
            line((11.0, 16.75), (17.2, 16.75));
        }
        PixelIcon::QuickConnect => {
            closed(&[
                (13.2, 2.6),
                (5.2, 13.4),
                (11.0, 13.4),
                (10.4, 21.4),
                (18.8, 10.2),
                (13.0, 10.2),
            ]);
        }
        PixelIcon::FolderClosed => {
            closed(&[
                (3.0, 7.0),
                (9.0, 7.0),
                (11.0, 9.4),
                (21.0, 9.4),
                (21.0, 19.0),
                (3.0, 19.0),
            ]);
            line((3.0, 11.2), (21.0, 11.2));
        }
        PixelIcon::FolderOpen => {
            closed(&[
                (3.0, 7.0),
                (9.0, 7.0),
                (11.0, 9.4),
                (20.2, 9.4),
                (18.6, 19.0),
                (3.0, 19.0),
            ]);
            line((3.0, 11.4), (20.4, 11.4));
        }
        PixelIcon::FileText => {
            closed(&[(6.0, 3.2), (14.2, 3.2), (19.0, 8.0), (19.0, 20.8), (6.0, 20.8)]);
            poly(&[(14.2, 3.2), (14.2, 8.0), (19.0, 8.0)]);
            line((9.0, 12.2), (16.0, 12.2));
            line((9.0, 15.4), (16.0, 15.4));
            line((9.0, 18.4), (13.5, 18.4));
        }
        PixelIcon::FileCode => {
            closed(&[(6.0, 3.2), (14.2, 3.2), (19.0, 8.0), (19.0, 20.8), (6.0, 20.8)]);
            poly(&[(14.2, 3.2), (14.2, 8.0), (19.0, 8.0)]);
            poly(&[(10.2, 12.6), (8.0, 15.4), (10.2, 18.2)]);
            poly(&[(14.8, 12.6), (17.0, 15.4), (14.8, 18.2)]);
        }
        PixelIcon::FileArchive => {
            closed(&[(6.0, 3.2), (14.2, 3.2), (19.0, 8.0), (19.0, 20.8), (6.0, 20.8)]);
            poly(&[(14.2, 3.2), (14.2, 8.0), (19.0, 8.0)]);
            poly(&[(10.6, 11.2), (13.2, 12.8), (10.6, 14.4), (13.2, 16.0), (10.6, 17.6)]);
            line((12.0, 17.6), (12.0, 19.2));
        }
        PixelIcon::FileBinary => {
            closed(&[(6.0, 3.2), (14.2, 3.2), (19.0, 8.0), (19.0, 20.8), (6.0, 20.8)]);
            poly(&[(14.2, 3.2), (14.2, 8.0), (19.0, 8.0)]);
            rrect(9.2, 12.2, 6.6, 5.0, 1.3);
            line((10.2, 12.2), (10.2, 10.8));
            line((14.8, 12.2), (14.8, 10.8));
            line((10.2, 17.2), (10.2, 18.6));
            line((14.8, 17.2), (14.8, 18.6));
        }
        PixelIcon::FileParent => {
            closed(&[
                (3.0, 7.0),
                (9.0, 7.0),
                (11.0, 9.4),
                (21.0, 9.4),
                (21.0, 19.0),
                (3.0, 19.0),
            ]);
            line((12.0, 16.4), (12.0, 11.8));
            poly(&[(9.8, 13.8), (12.0, 11.6), (14.2, 13.8)]);
        }
        PixelIcon::StarOutline => {
            let pts = cupertino_star_points(12.0, 12.4, 8.6, 3.9);
            closed(&pts);
        }
        PixelIcon::StarFilled => {
            let pts = cupertino_star_points(12.0, 12.4, 8.6, 3.9);
            let center = p(12.0, 12.4);
            for i in 0..10 {
                let a = p(pts[i].0, pts[i].1);
                let b = p(pts[(i + 1) % 10].0, pts[(i + 1) % 10].1);
                painter.add(Shape::convex_polygon(vec![center, a, b], tint, Stroke::NONE));
            }
        }
        PixelIcon::Upload => {
            poly(&[(4.0, 14.8), (4.0, 20.0), (20.0, 20.0), (20.0, 14.8)]);
            line((12.0, 16.0), (12.0, 4.0));
            poly(&[(7.4, 8.6), (12.0, 4.0), (16.6, 8.6)]);
        }
        PixelIcon::Download => {
            poly(&[(4.0, 14.8), (4.0, 20.0), (20.0, 20.0), (20.0, 14.8)]);
            line((12.0, 4.0), (12.0, 16.0));
            poly(&[(7.4, 11.4), (12.0, 16.0), (16.6, 11.4)]);
        }
        PixelIcon::NewFolder => {
            closed(&[
                (3.0, 7.0),
                (9.0, 7.0),
                (11.0, 9.4),
                (21.0, 9.4),
                (21.0, 19.0),
                (3.0, 19.0),
            ]);
            line((16.2, 11.8), (16.2, 16.6));
            line((13.8, 14.2), (18.6, 14.2));
        }
        PixelIcon::Trash => {
            line((5.0, 7.0), (19.0, 7.0));
            poly(&[(9.2, 7.0), (9.9, 4.4), (14.1, 4.4), (14.8, 7.0)]);
            poly(&[(6.5, 7.0), (7.4, 20.0), (16.6, 20.0), (17.5, 7.0)]);
            line((10.2, 10.6), (10.2, 16.8));
            line((13.8, 10.6), (13.8, 16.8));
        }
        PixelIcon::Refresh => {
            let arc = cupertino_arc(12.0, 12.0, 7.0, -55.0, 235.0, 22);
            let pts = arc.iter().map(|&(x, y)| p(x, y)).collect::<Vec<_>>();
            painter.add(Shape::line(pts, stroke));
            let (ex, ey) = *arc.last().unwrap();
            let end = p(ex, ey);
            let back = p(ex - 3.4, ey + 2.6);
            let side = p(ex + 2.4, ey + 3.4);
            painter.line_segment([end, back], stroke);
            painter.line_segment([end, side], stroke);
        }
        PixelIcon::Edit => {
            closed(&[
                (4.0, 20.0),
                (4.9, 15.4),
                (15.4, 4.9),
                (19.1, 8.6),
                (8.6, 19.1),
            ]);
            line((13.2, 7.1), (16.9, 10.8));
        }
        PixelIcon::Play => {
            fill_poly(&[(8.0, 5.0), (19.0, 12.0), (8.0, 19.0)]);
        }
        PixelIcon::Copy | PixelIcon::Duplicate => {
            rrect(3.8, 3.8, 11.4, 11.4, 2.8);
            rrect(8.8, 8.8, 11.4, 11.4, 2.8);
            if icon == PixelIcon::Duplicate {
                line((14.5, 12.0), (14.5, 17.0));
                line((12.0, 14.5), (17.0, 14.5));
            }
        }
        PixelIcon::Key => {
            circle(8.2, 15.8, 4.2);
            line((11.3, 12.7), (20.2, 3.8));
            line((16.4, 7.6), (18.7, 9.9));
            line((18.4, 5.6), (20.4, 7.6));
        }
        PixelIcon::Close => {
            line((6.2, 6.2), (17.8, 17.8));
            line((17.8, 6.2), (6.2, 17.8));
        }
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_valid_32x32_and_16x16_rgba_without_magenta_leaks() {
        assert_eq!(PixelIcon::ALL.len(), ICON_COUNT, "expected all 44 icons");
        assert_eq!(ALL.len(), PixelIcon::ALL.len());
        assert_eq!(IconPack::ALL.len(), 8);

        let mut seen = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for (expected_idx, &icon) in PixelIcon::ALL.iter().enumerate() {
            assert_eq!(icon.index(), expected_idx);
            assert!(seen.insert(icon), "duplicate icon: {icon:?}");
            assert!(names.insert(icon.name()), "duplicate name: {}", icon.name());
        }

        for pack in IconPack::ALL {
            let (a32, a16) = pack_atlases(pack);
            assert_eq!(a32.len(), ICON_COUNT * RGBA_LEN_32, "32px len for {pack:?}");
            assert_eq!(a16.len(), ICON_COUNT * RGBA_LEN_16, "16px len for {pack:?}");
            for &icon in PixelIcon::ALL {
                let rgba32 = icon_rgba_for_pack(pack, icon);
                assert_eq!(rgba32.len(), RGBA_LEN_32);
                let visible32 = rgba32.chunks_exact(4).filter(|px| px[3] > 0).count();
                assert!(
                    visible32 >= 60,
                    "{pack:?} {icon:?} 32x32 has too few visible pixels ({visible32})"
                );
                for px in rgba32.chunks_exact(4) {
                    let is_magenta = px[0] > 215 && px[2] > 215 && px[1] < 60 && px[3] > 200;
                    assert!(
                        !is_magenta,
                        "{pack:?} {icon:?} 32x32 contains unkeyed magenta pixel {px:?}"
                    );
                }

                let rgba16 = icon_rgba_16_for_pack(pack, icon);
                assert_eq!(rgba16.len(), RGBA_LEN_16);
                let visible16 = rgba16.chunks_exact(4).filter(|px| px[3] > 0).count();
                assert!(
                    visible16 >= 12,
                    "{pack:?} {icon:?} 16x16 has too few visible pixels ({visible16})"
                );

                let im32 = icon_image_for_pack(pack, icon);
                assert_eq!(im32.resolution(), [SIZE_32, SIZE_32]);
                let im16 = icon_image_16_for_pack(pack, icon);
                assert_eq!(im16.resolution(), [SIZE_16, SIZE_16]);
            }
        }
    }

    #[test]
    fn atlas_switches_packs_and_loads_previews() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        assert_eq!(atlas.active_pack(), IconPack::Signal);
        atlas.ensure_loaded_pack(&ctx, IconPack::IsoBeos);
        assert_eq!(atlas.active_pack(), IconPack::IsoBeos);
        let t32 = atlas.get(PixelIcon::Logo).expect("beos logo should load");
        assert_eq!(t32.name(), "ams_pixel_icon32_iso_beos_logo");

        atlas.ensure_previews_loaded(&ctx);
        assert_eq!(
            atlas.preview_textures.len(),
            IconPack::ALL.len() * PixelIconAtlas::PREVIEW_ICONS.len()
        );
    }

    #[test]
    fn file_icon_mapping_works() {
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("src", true),
            PixelIcon::FolderClosed
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("Documents", true),
            PixelIcon::FolderClosed
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("..", true),
            PixelIcon::FileParent
        );
        assert_eq!(file_icon_for_name("..", true), PixelIcon::FileParent);

        assert_eq!(
            PixelIconAtlas::file_icon_for_name("main.rs", false),
            PixelIcon::FileCode
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("Cargo.toml", false),
            PixelIcon::FileCode
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("CARGO.TOML", false),
            PixelIcon::FileCode
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("Cargo.lock", false),
            PixelIcon::FileCode
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("Makefile", false),
            PixelIcon::FileCode
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("deploy.ps1", false),
            PixelIcon::FileCode
        );

        assert_eq!(
            PixelIconAtlas::file_icon_for_name("release.zip", false),
            PixelIcon::FileArchive
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("backup.tar.gz", false),
            PixelIcon::FileArchive
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("bundle.7z", false),
            PixelIcon::FileArchive
        );

        assert_eq!(
            PixelIconAtlas::file_icon_for_name("session.log", false),
            PixelIcon::FileText
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("README.md", false),
            PixelIcon::FileText
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("notes.txt", false),
            PixelIcon::FileText
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("unknown.xyz", false),
            PixelIcon::FileText
        );

        assert_eq!(
            PixelIconAtlas::file_icon_for_name("firmware.bin", false),
            PixelIcon::FileBinary
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("ams-term.exe", false),
            PixelIcon::FileBinary
        );
        assert_eq!(
            PixelIconAtlas::file_icon_for_name("module.dll", false),
            PixelIcon::FileBinary
        );
    }

    #[test]
    fn atlas_loads_all_icons_once() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        assert!(atlas.get(PixelIcon::Logo).is_none());
        assert!(atlas.get_16(PixelIcon::Logo).is_none());

        atlas.ensure_loaded(&ctx);
        assert_eq!(atlas.textures_32.len(), PixelIcon::ALL.len());
        assert_eq!(atlas.textures_16.len(), PixelIcon::ALL.len());
        for &icon in PixelIcon::ALL {
            let t32 = atlas.get(icon).expect("32x32 icon should be loaded");
            assert_eq!(t32.resolution(), [32, 32]);
            assert_eq!(
                t32.name(),
                format!("ams_pixel_icon32_signal_{}", icon.name())
            );

            let t16 = atlas.get_16(icon).expect("16x16 icon should be loaded");
            assert_eq!(t16.resolution(), [16, 16]);
            assert_eq!(
                t16.name(),
                format!("ams_pixel_icon16_signal_{}", icon.name())
            );
        }

        let ids_before: Vec<_> = PixelIcon::ALL
            .iter()
            .map(|&icon| atlas.get(icon).unwrap().id())
            .collect();
        atlas.ensure_loaded(&ctx);
        let ids_after: Vec<_> = PixelIcon::ALL
            .iter()
            .map(|&icon| atlas.get(icon).unwrap().id())
            .collect();
        assert_eq!(ids_before, ids_after);
    }

    #[test]
    fn widgets_render_in_a_headless_frame() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        let accent = Color32::from_rgb(224, 145, 50);
        let fg = Color32::from_rgb(228, 228, 230);
        let muted = Color32::from_rgb(148, 148, 152);
        let bg_active = Color32::from_rgb(47, 47, 50);
        let bg_hover = Color32::from_rgb(60, 60, 64);
        let border = Color32::from_rgb(56, 56, 60);

        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 480.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            atlas.ensure_loaded(ui.ctx());
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| {
                    for &icon in &PixelIcon::ALL[..4] {
                        let response = toolbar_button(
                            ui,
                            &atlas,
                            icon,
                            "Sessions",
                            icon == PixelIcon::Home,
                            false,
                            accent,
                            fg,
                            muted,
                            bg_active,
                            bg_hover,
                            border,
                        );
                        assert!(response.rect.width() >= 46.0);
                        assert!(response.rect.height() >= 46.0);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for &icon in PixelIcon::ALL {
                        let chip = toolbar_button(
                            ui,
                            &atlas,
                            icon,
                            icon.name(),
                            false,
                            true,
                            accent,
                            fg,
                            muted,
                            bg_active,
                            bg_hover,
                            border,
                        );
                        assert!(chip.rect.width() > 30.0);
                        assert!(chip.rect.height() >= 24.0);
                        let img = atlas.image(ui, icon, 16.0);
                        assert_eq!(img.rect.size(), Vec2::splat(16.0));
                        let tinted =
                            atlas.image_tinted(ui, icon, 32.0, Color32::from_rgb(255, 200, 0));
                        assert_eq!(tinted.rect.size(), Vec2::splat(32.0));
                    }
                });
                ui.horizontal(|ui| {
                    let close = icon_button(ui, &atlas, PixelIcon::Close, 16.0, "Close");
                    assert_eq!(close.rect.size(), Vec2::splat(24.0));
                    let settings = icon_button(ui, &atlas, PixelIcon::Settings, 24.0, "Settings");
                    assert_eq!(settings.rect.size(), Vec2::splat(32.0));
                });
            });
        });
        assert!(
            !output.shapes.is_empty(),
            "headless widget frame should emit painted shapes"
        );
        output.textures_delta.clear();
    }
}
