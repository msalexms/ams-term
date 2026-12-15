//! Hand-crafted 16x16 pixel-art icon engine for `ams-term`.
//!
//! Every icon is authored as a 16x16 ASCII pixel-art grid mapped onto one
//! shared retro palette (dark 1px outlines, inner body colors, shading and
//! crisp specular highlights). The grids are decoded to RGBA, uploaded once as
//! nearest-filtered textures (`TextureOptions::NEAREST`) so they stay razor
//! sharp at any display scale, and blitted through [`PixelIconAtlas`].

use std::collections::HashMap;

use egui::{
    Color32, ColorImage, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};

const ICON_SIZE: usize = 16;
const RGBA_LEN: usize = ICON_SIZE * ICON_SIZE * 4;

/// All 44 pixel-art icons used across the toolbar, activity rail, terminal
/// chrome and file browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelIcon {
    // ---- Toolbar & App ----
    Logo,
    NewSession,
    Home,
    SplitSingle,
    SplitH,
    SplitV,
    SplitQuad,
    MultiExec,
    Sftp,
    Tunnel,
    Snippets,
    AiRobot,
    AiSpark,
    Search,
    CommandPalette,
    Settings,
    SidebarDock,
    ExportLog,
    // ---- Protocols & Shells ----
    SshServer,
    ShellPowerShell,
    ShellCmd,
    ShellWsl,
    ShellBash,
    QuickConnect,
    // ---- Tree & File Browser & Actions ----
    FolderClosed,
    FolderOpen,
    FileText,
    FileCode,
    FileArchive,
    FileBinary,
    FileParent,
    StarOutline,
    StarFilled,
    Upload,
    Download,
    NewFolder,
    Trash,
    Refresh,
    Edit,
    Play,
    Copy,
    Key,
    Duplicate,
    Close,
}

impl PixelIcon {
    /// Every icon variant, in display order.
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

    /// Stable snake_case identifier used for texture names, diagnostics and tests.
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

    /// The hand-crafted 16x16 ASCII pixel grid for this icon.
    ///
    /// Every row is exactly 16 ASCII characters; characters map to colors via
    /// [`palette_color`], with `.` as transparent.
    pub const fn grid(self) -> &'static [&'static str; ICON_SIZE] {
        match self {
            PixelIcon::Logo => &GRID_LOGO,
            PixelIcon::NewSession => &GRID_NEW_SESSION,
            PixelIcon::Home => &GRID_HOME,
            PixelIcon::SplitSingle => &GRID_SPLIT_SINGLE,
            PixelIcon::SplitH => &GRID_SPLIT_H,
            PixelIcon::SplitV => &GRID_SPLIT_V,
            PixelIcon::SplitQuad => &GRID_SPLIT_QUAD,
            PixelIcon::MultiExec => &GRID_MULTI_EXEC,
            PixelIcon::Sftp => &GRID_SFTP,
            PixelIcon::Tunnel => &GRID_TUNNEL,
            PixelIcon::Snippets => &GRID_SNIPPETS,
            PixelIcon::AiRobot => &GRID_AI_ROBOT,
            PixelIcon::AiSpark => &GRID_AI_SPARK,
            PixelIcon::Search => &GRID_SEARCH,
            PixelIcon::CommandPalette => &GRID_COMMAND_PALETTE,
            PixelIcon::Settings => &GRID_SETTINGS,
            PixelIcon::SidebarDock => &GRID_SIDEBAR_DOCK,
            PixelIcon::ExportLog => &GRID_EXPORT_LOG,
            PixelIcon::SshServer => &GRID_SSH_SERVER,
            PixelIcon::ShellPowerShell => &GRID_SHELL_POWER_SHELL,
            PixelIcon::ShellCmd => &GRID_SHELL_CMD,
            PixelIcon::ShellWsl => &GRID_SHELL_WSL,
            PixelIcon::ShellBash => &GRID_SHELL_BASH,
            PixelIcon::QuickConnect => &GRID_QUICK_CONNECT,
            PixelIcon::FolderClosed => &GRID_FOLDER_CLOSED,
            PixelIcon::FolderOpen => &GRID_FOLDER_OPEN,
            PixelIcon::FileText => &GRID_FILE_TEXT,
            PixelIcon::FileCode => &GRID_FILE_CODE,
            PixelIcon::FileArchive => &GRID_FILE_ARCHIVE,
            PixelIcon::FileBinary => &GRID_FILE_BINARY,
            PixelIcon::FileParent => &GRID_FILE_PARENT,
            PixelIcon::StarOutline => &GRID_STAR_OUTLINE,
            PixelIcon::StarFilled => &GRID_STAR_FILLED,
            PixelIcon::Upload => &GRID_UPLOAD,
            PixelIcon::Download => &GRID_DOWNLOAD,
            PixelIcon::NewFolder => &GRID_NEW_FOLDER,
            PixelIcon::Trash => &GRID_TRASH,
            PixelIcon::Refresh => &GRID_REFRESH,
            PixelIcon::Edit => &GRID_EDIT,
            PixelIcon::Play => &GRID_PLAY,
            PixelIcon::Copy => &GRID_COPY,
            PixelIcon::Key => &GRID_KEY,
            PixelIcon::Duplicate => &GRID_DUPLICATE,
            PixelIcon::Close => &GRID_CLOSE,
        }
    }
}

/// Module-level alias for [`PixelIcon::ALL`].
#[allow(dead_code)]
pub const ALL: &'static [PixelIcon] = PixelIcon::ALL;

// ============================================================================
// Pixel grids (16 rows x 16 columns each)
//
// Palette legend:
//   .  transparent          K  outline (near-black)    k  soft dark outline
//   D  charcoal dark        d  slate-700               G  slate-600
//   g  slate-500            S  slate-400               s  slate-300
//   W  slate-200            w  pure white
//   m  magenta #c026d3      M  bright magenta          p  deep magenta
//   P  pale magenta         q  deep pink               Q  hot pink
//   c  cyan #22d3ee         C  bright cyan             t  teal
//   T  deep teal            b  blue                    B  light blue
//   u  deep blue            U  navy
//   e  emerald green        E  light green             f  deep green
//   F  forest green         l  lime
//   a  amber                A  gold                    y  yellow
//   Y  pale yellow          o  light orange            O  deep orange
//   h  warm brown           H  dark brown
//   r  red                  R  light red               x  dark red
//   X  deepest red
//   v  violet               V  light violet
//   i  indigo               I  deep indigo             j  darkest indigo
//   J  light indigo
// ============================================================================

/// 16x16 pixel-art grid for [`PixelIcon::Logo`].
const GRID_LOGO: [&str; ICON_SIZE] = [
    "................",
    "..KKKKKKKKKKKK..",
    ".KaaaaaaaaaaaaK.",
    ".KdGGGGGGGGGGDK.",
    ".KGG.w...wwwwwK.",
    ".KG.w.w....w..K.",
    ".KGw...w...w..K.",
    ".KGwwwww...w..K.",
    ".KGw...w...w..K.",
    ".KGw...w...w..K.",
    ".KGw...w...w..K.",
    ".KDddddddddddDK.",
    ".KeeeeeeeeeeeeK.",
    "..KKKKKKKKKKKK..",
    "................",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::NewSession`].
const GRID_NEW_SESSION: [&str; ICON_SIZE] = [
    "................",
    "................",
    ".KKKKKKKKKK.....",
    ".KGGGGGGGGK.....",
    ".KggggggggK.....",
    ".KDDDDDDDDK.....",
    ".KDcDDDDDDK.....",
    ".KDDcDDDDDKKKK..",
    ".KDDDcDDDKEwCeK.",
    ".KDDcDDDKEEwCeeK",
    ".KDcDDssKwwwCCCK",
    ".KDDDDDDKwwwCCCK",
    ".KKKKKKKKeewCffK",
    ".........KfwCfK.",
    "..........KKKK..",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Home`].
const GRID_HOME: [&str; ICON_SIZE] = [
    "................",
    ".......KK.......",
    "......KoOKKhhK..",
    ".....KooOOKhhK..",
    "....KoooOOOK....",
    "...KooooOOOOK...",
    "..KoooooOOOOOK..",
    ".KooooooOOOOOOK.",
    ".KKKKKKKKKKKKKK.",
    "..KwwwwwwwwwwK..",
    "..KwWWWWWWWWsK..",
    "..KwWKCccbKWsK..",
    "..KwWKccAbKWsK..",
    "..KwWKcctbKWsK..",
    "..KKKKKKKKKKKK..",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::SplitSingle`].
const GRID_SPLIT_SINGLE: [&str; ICON_SIZE] = [
    "................",
    "................",
    "..KKKKKKKKKKKK..",
    ".KCCccccccccttK.",
    ".KCDDDDDDDDDDtK.",
    ".KCDcDDDDDDDDtK.",
    ".KCDDcDDDDDDDtK.",
    ".KCDDDcDDDDDDtK.",
    ".KCDDcDDDDDDDtK.",
    ".KCDcDsssDDDDtK.",
    ".KCDDDDDDDDDDtK.",
    ".KCddddddddddtK.",
    ".KttttttttttttK.",
    "..KKKKKKKKKKKK..",
    "................",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::SplitH`].
const GRID_SPLIT_H: [&str; ICON_SIZE] = [
    "................",
    "................",
    ".KKKKKK..KKKKKK.",
    ".KCCctK..KCCctK.",
    ".KDDDDK..KDDDDK.",
    ".KcDDDK..KcDDDK.",
    ".KDcDDK..KDcDDK.",
    ".KDDcDK..KDDcDK.",
    ".KDcDDK..KDcDDK.",
    ".KcDDDK..KcDDDK.",
    ".KDDDDK..KDDDDK.",
    ".KddddK..KddddK.",
    ".KttttK..KttttK.",
    ".KKKKKK..KKKKKK.",
    "................",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::SplitV`].
const GRID_SPLIT_V: [&str; ICON_SIZE] = [
    "................",
    ".KKKKKKKKKKKKKK.",
    ".KCCccccccccttK.",
    ".KCDcDDDDDDDDtK.",
    ".KCDDcDDDDDDDtK.",
    ".KCDcDDsssDDDtK.",
    ".KKKKKKKKKKKKKK.",
    "................",
    "................",
    ".KKKKKKKKKKKKKK.",
    ".KCCccccccccttK.",
    ".KCDcDDDDDDDDtK.",
    ".KCDDcDDDDDDDtK.",
    ".KCDcDDsssDDDtK.",
    ".KKKKKKKKKKKKKK.",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::SplitQuad`].
const GRID_SPLIT_QUAD: [&str; ICON_SIZE] = [
    "................",
    ".KKKKKK..KKKKKK.",
    ".KCCctK..KCCctK.",
    ".KcDDDK..KcDDDK.",
    ".KDcDDK..KDcDDK.",
    ".KddddK..KddddK.",
    ".KKKKKK..KKKKKK.",
    "................",
    "................",
    ".KKKKKK..KKKKKK.",
    ".KCCctK..KCCctK.",
    ".KcDDDK..KcDDDK.",
    ".KDcDDK..KDcDDK.",
    ".KddddK..KddddK.",
    ".KKKKKK..KKKKKK.",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::MultiExec`].
const GRID_MULTI_EXEC: [&str; ICON_SIZE] = [
    "................",
    ".KKKKKK..KKKKKK.",
    ".KSGGGK..KSGGGK.",
    ".KDDDDK..KDDDDK.",
    ".KwDDDKaaKwDDDK.",
    ".KDDwwKaaKDDwwK.",
    ".KddddK..KddddK.",
    ".KKKKKK..KKKKKK.",
    "....K......K....",
    "....KKKKKKKK....",
    "......KAAK......",
    "......KaaK......",
    ".......KK.......",
    "................",
    "................",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Sftp`].
const GRID_SFTP: [&str; ICON_SIZE] = [
    "................",
    "........KK......",
    "........KyK.....",
    "..KKKKKKKYyK....",
    ".KAAaaaaaaaaK...",
    ".KAAaaaaaaaK....",
    "..KKKKKKKaK.....",
    "........KK......",
    "......KK........",
    ".....KEK........",
    "....KEeKKKKKKKK.",
    "...KEeeeeeeeeeK.",
    "....KeEEEEEEEEk.",
    ".....KeKKKKKKK..",
    "......KK........",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Tunnel`].
const GRID_TUNNEL: [&str; ICON_SIZE] = [
    "................",
    ".....KKKKKK.....",
    "....KssssssK....",
    "...KsSSSSSSgK...",
    "..KsSsssssssgK..",
    ".KsSSKKKKKKggdK.",
    ".KsSKkkkkkkKgdK.",
    ".KSSKDDDDDDKgdK.",
    ".KSSKDDDcDDKgdK.",
    ".KSSKDDDcCDKgdK.",
    ".KSSKeeEcCCKgdK.",
    ".KSSKeeEccCKgdK.",
    ".KgSKDDDccDKgdK.",
    ".KggKDDDcDDKgdK.",
    ".KKKKKKKKKKKKKK.",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Snippets`].
const GRID_SNIPPETS: [&str; ICON_SIZE] = [
    "................",
    "................",
    "....KKKKKK......",
    "..KcCCccccwK....",
    "..KwwwwwwKKKK...",
    "..KwcgggwKYAK...",
    "..KwwwwwKKYAK...",
    "..KwggmKKYAKK...",
    "..KwwwwKYaKKKK..",
    "..KweegKYAAAaK..",
    "..KwwwwKKKKYaK..",
    "..KwgggwKKYaKK..",
    "..KssssKKYaKK...",
    "....KKKKYaKK....",
    ".......KKKK.....",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::AiRobot`].
const GRID_AI_ROBOT: [&str; ICON_SIZE] = [
    ".......KK.......",
    ".......Ay.......",
    ".......aA.......",
    ".......KK.......",
    ".....KKKKKK.....",
    "....SssssssS....",
    "..KKsKKKKKKgKK..",
    ".KKKKCcDDCcKKKK.",
    ".AaKKcCDDcCKKaA.",
    ".AhKKDDDDDDKKha.",
    ".KKKsKKKKKKgKKK.",
    "..KKssKsKKggKK..",
    "...KsSggggSgK...",
    "....SggggggS....",
    ".....KKKKKK.....",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::AiSpark`].
const GRID_AI_SPARK: [&str; ICON_SIZE] = [
    "................",
    ".............Y..",
    ".......CC.......",
    ".......CC...ywy.",
    "......CCcM......",
    ".....CCCcMM..A..",
    "....CCCccMMM....",
    "..ccCCCwwMMMmm..",
    "..cccccwwmmmmm..",
    "....ccccMmmm....",
    ".....tttpmm.....",
    "......ttpm......",
    "..c....tt.......",
    ".CCc...tt.......",
    "..t.............",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Search`].
const GRID_SEARCH: [&str; ICON_SIZE] = [
    "................",
    "...KKKKKKK......",
    "..KKCCCccKK.....",
    ".KKCCCccccKK....",
    ".KCCCCCBcccK....",
    ".KCCCCBbbctK....",
    ".KCcCBbbbttK....",
    ".KccBbbbbttK....",
    ".KcccbbbKKKK....",
    ".KKcccttKKKKK...",
    "..KKctttKKSSKK..",
    "...KKKKKKKKSgKK.",
    "..........KKggKK",
    "...........KKddK",
    "............KKdK",
    ".............KKK",
];

/// 16x16 pixel-art grid for [`PixelIcon::CommandPalette`].
const GRID_COMMAND_PALETTE: [&str; ICON_SIZE] = [
    "..........KKKK..",
    "...KKKKKKKKYAK..",
    ".KddddddKKYAKKK.",
    ".KDGGGGGKYAKKKK.",
    ".KGdddddKYAAaKK.",
    ".KGCDDDDKKKYAKK.",
    ".KGDCDDDKKYAKKK.",
    ".KGDDcDDKYAKKkK.",
    ".KGDcDDDKKKKDkK.",
    ".KGtDDDwwwwDDkK.",
    ".KGDDDDssssDDkK.",
    ".KGDDDDDDDDDDkK.",
    ".KDkkkkkkkkkkDK.",
    ".KDDDDDDDDDDDDK.",
    "...KKKKKKKKKK...",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Settings`].
const GRID_SETTINGS: [&str; ICON_SIZE] = [
    ".....KKKKK......",
    "...KKKsssKKK....",
    "..KKsKsssKsKK...",
    ".KKssssssSSSKK..",
    ".KssssssSSSSgK..",
    "KKKssssSSSSSKKK.",
    "Ksssss...SSgggK.",
    "KssssS...SggggK.",
    "KsssSS...gggggK.",
    "KKKSSSSSggggKKK.",
    ".KsSSSSggggggK..",
    ".KKSSSggggggKK..",
    "..KKgKgggKgKK...",
    "...KKKgggKKK....",
    ".....KKKKK......",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::SidebarDock`].
const GRID_SIDEBAR_DOCK: [&str; ICON_SIZE] = [
    "................",
    "................",
    "..KKKKKKKKKKKK..",
    ".KGGrGaGeGGGGGK.",
    ".KddddddddddddK.",
    ".KCCcKDDDDDDDDK.",
    ".KCwcKDDDDDDDDK.",
    ".KCccKDgggggDDK.",
    ".KCwcKDDDDDDDDK.",
    ".KCccKDgggDDDDK.",
    ".KCwcKDDDDDDDDK.",
    ".KtctKDggggDDDK.",
    ".KtttKddddddddK.",
    "..KKKKKKKKKKKK..",
    "................",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::ExportLog`].
const GRID_EXPORT_LOG: [&str; ICON_SIZE] = [
    "................",
    "...KKKKKK.......",
    "..KwwwwwK.......",
    "..KwggggsK......",
    "..KwwwwwsK......",
    "..KwggggsK.KKK..",
    "..Kwwww..KKKCK..",
    "..Kwggg..KKCCKK.",
    "..KwwwKKKKKCCCKK",
    "..KwggKcccccKCCK",
    "..KwwwKcccccKKcK",
    "..KwggKKKKKttCKK",
    "..Kwwww...KttKK.",
    "..Kwwww...KKtK..",
    "...KKKKKK..KKK..",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::SshServer`].
const GRID_SSH_SERVER: [&str; ICON_SIZE] = [
    "................",
    "...KKKKKKKKKK...",
    "..KSssssssssgK..",
    "..KSDDDDDDDDgK..",
    "..KSDeDcDADDgK..",
    "..KSddddddddgK..",
    "..KSssssssssgK..",
    "..KSDDDDDDDDgK..",
    "..KSDeDc..KKK...",
    "..KSdddd.K...K..",
    "..KSssss.K...K..",
    "..KSDDDDKKKKKKK.",
    "..KSDeDcKAYYYaK.",
    "..KSddddKAYKYAK.",
    "...KKKKKKKKKKKK.",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::ShellPowerShell`].
const GRID_SHELL_POWER_SHELL: [&str; ICON_SIZE] = [
    "................",
    "....KKKKKKKK....",
    "..KbbbbbbbbbbK..",
    ".KbbbbbuuuuuuuK.",
    ".KbbbbuuuuuuuuK.",
    ".KbwwuuuuuuuuuK.",
    ".KubwwuuuuuuuuK.",
    ".KuuuwwuuuuuuuK.",
    ".KuuuwwuuuuuuuK.",
    ".KuuwwuuwwwwuUK.",
    ".KuwwuuussssUUK.",
    ".KuuuuuuuuuUUUK.",
    ".KuuuuuuuuUUUUK.",
    "..KuuuuuuUUUUK..",
    "....KKKKKKKK....",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::ShellCmd`].
const GRID_SHELL_CMD: [&str; ICON_SIZE] = [
    "................",
    "....KKKKKKKK....",
    "..KddddddddddK..",
    ".KdkkkkkkkkkDDK.",
    ".KdWWWDDDDWWDDK.",
    ".KWDDDDWWDWWDDK.",
    ".KWDDDDWWDDWWDK.",
    ".KWDDDDDDDDWWDK.",
    ".KWDDDDWWDDDWWK.",
    ".KWDDDDWWDDDWWK.",
    ".KDWWWDDDDDDWWK.",
    ".KDkkkkkkkkkkkK.",
    ".KdkkkkkkkkkkkK.",
    "..KDDDDDDkkkkK..",
    "....KKKKKKKK....",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::ShellWsl`].
const GRID_SHELL_WSL: [&str; ICON_SIZE] = [
    "................",
    "......KKKK......",
    ".....KddddK.....",
    "....KwwddwwK....",
    "....KwKddKwK....",
    "....KddAAddK....",
    "....KdoAyodK....",
    "...KdwwwwwwdK...",
    "..KdKwwwwwsKdK..",
    "..KdKwwWWWsKdK..",
    "..KdKwWWWWsKdK..",
    "..KdKwWWWWsKdK..",
    "..KdKwWWWWsKdK..",
    "..KoAoKddKoAoK..",
    "..KKoAoKKoAoKK..",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::ShellBash`].
const GRID_SHELL_BASH: [&str; ICON_SIZE] = [
    "................",
    "....KKKKKKKK....",
    "..KddddddddddK..",
    ".KdkkkkkkkkkDDK.",
    ".KdDDYDDDDDDDDK.",
    ".KGDAYADDDDDDDK.",
    ".KGADYDDDDDDDDK.",
    ".KGDAYADDDDDDDK.",
    ".KDDDYDaDDDDDDK.",
    ".KDDAaADDwwwwkK.",
    ".KDDDYDDDsssskK.",
    ".KDkkkkkkkkkkkK.",
    ".KDkkkkkkkkkkkK.",
    "..KDDDDDDkkkkK..",
    "....KKKKKKKK....",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::QuickConnect`].
const GRID_QUICK_CONNECT: [&str; ICON_SIZE] = [
    "....KKKKKKKK....",
    "....KCcKKCcK....",
    "....KCcKKCcK....",
    "...KKCcKKCcKK...",
    "...KCCCcccttK...",
    "...KCCCcccttK...",
    "...KKKKKyyKKK...",
    ".....KKYyKK.....",
    "....KKYYKKK.....",
    "....KYYYyyK.....",
    "....KKKKAAK.....",
    ".....KKAAKK.....",
    "....KKyaKK......",
    "....KaaKK.......",
    "....KaKK........",
    "....KKK.........",
];

/// 16x16 pixel-art grid for [`PixelIcon::FolderClosed`].
const GRID_FOLDER_CLOSED: [&str; ICON_SIZE] = [
    "................",
    "................",
    "...KKKKKK.......",
    "..KAAAaaK.......",
    ".KKKKKKKKKKKKKK.",
    ".KAAAAAAAAAAAAK.",
    ".KAaaaaaaaaaahK.",
    ".KAaaaaaaaaaahK.",
    ".KAaaaaaaaaaahK.",
    ".KAaaaaaaaaaahK.",
    ".KAaaaaaaaaaahK.",
    ".KaaaaaaaaaaahK.",
    ".KaaaahhhhhhhhK.",
    ".KKKKKKKKKKKKKK.",
    "................",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::FolderOpen`].
const GRID_FOLDER_OPEN: [&str; ICON_SIZE] = [
    "................",
    "................",
    "...KKKK..KKKKK..",
    "..KAAaaKKwwwwsK.",
    ".KKKKKKKKwgggsK.",
    ".KAAaaaaKwwwwsK.",
    ".KAAaaaaKwgggsK.",
    ".KAAaaaaKwwwwsK.",
    "...KKKKKKKKKKKK.",
    "...KAAAAAAAAAAK.",
    "...KAaaaaaaaahK.",
    "..KAaaaaaaaahK..",
    "..KaaaaaaaaahK..",
    ".KaaahhhhhhhK...",
    ".KKKKKKKKKKKK...",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::FileText`].
const GRID_FILE_TEXT: [&str; ICON_SIZE] = [
    "................",
    "..KKKKKKKK......",
    "..KwwwwwwKK.....",
    "..KwwwwwwKsK....",
    "..KwwwwwwKssK...",
    "..KwwwwwwwssK...",
    "..KwgggggggsK...",
    "..KwwwwwwwssK...",
    "..KwgggggggsK...",
    "..KwwwwwwwssK...",
    "..KwgggggggsK...",
    "..KwwwwwwwssK...",
    "..KwgggggggsK...",
    "..KwwwwwwwssK...",
    "..KKKKKKKKKKK...",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::FileCode`].
const GRID_FILE_CODE: [&str; ICON_SIZE] = [
    "................",
    ".KKKKKKKKKK.....",
    ".KGGGGGGGGKK....",
    ".KGGGGGGGGKgK...",
    ".KGGGGGGGGKggK..",
    ".KGGGGGGGGGGgK..",
    ".KGGGGGGGGGGgK..",
    ".KGGCGGGCGCGgK..",
    ".KGCGGGcGGGCgK..",
    ".KCGGGGcGGGGCK..",
    ".KGcGGcGGGGcgK..",
    ".KGGtGtGGGtGgK..",
    ".KGGGGGGGGGGgK..",
    ".KGGGGGGGGGGgK..",
    ".KKKKKKKKKKKKK..",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::FileArchive`].
const GRID_FILE_ARCHIVE: [&str; ICON_SIZE] = [
    "................",
    "......KKKK......",
    "......KWsK......",
    "..KKKKKKKKKKKK..",
    "..KAAAAYKAAAAK..",
    "..KAAAaKYAAaaK..",
    "..KAaaaYKaaahK..",
    "..KAaaaKYaaahK..",
    "..KAaaaYKaaahK..",
    "..KAaaaKYaaahK..",
    "..KAaaaYKaaahK..",
    "..KAaaaKYaaahK..",
    "..KaaaaYKaaahK..",
    "..KaaahKYhhhhK..",
    "..KKKKKKKKKKKK..",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::FileBinary`].
const GRID_FILE_BINARY: [&str; ICON_SIZE] = [
    "................",
    "..KKKKKKKK......",
    "..KiiiiiiKK.....",
    "..KiiiiiiKIK....",
    "..KiiiiiiKIIK...",
    "..KJiiiiiiiIK...",
    "..KJiiCCciiIK...",
    "..KJiCCcctiIK...",
    "..KJCcjjjctIK...",
    "..KJccjjjctIK...",
    "..KJctjjjttIK...",
    "..KJicccttiIK...",
    "..KJiicttiiIK...",
    "..KJiiiiiiiIK...",
    "..KKKKKKKKKKK...",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::FileParent`].
const GRID_FILE_PARENT: [&str; ICON_SIZE] = [
    "KKKKKKK.........",
    "KCCCCCK.........",
    "KCCCCKK.........",
    "KCCCKKK.........",
    "KCCKKcKK........",
    "KCKKCccKKK......",
    "KKKKKCccKK......",
    "..KKKKCccKKKKKK.",
    "..KAAKKtccKKAAK.",
    "..KAaaKKtctKahK.",
    "..KAaaaKKttKahK.",
    "..KAaaaaKKKKahK.",
    "..KAaaaaaaaaahK.",
    "...aaahhhhhhhh..",
    "..KKKKKKKKKKKKK.",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::StarOutline`].
const GRID_STAR_OUTLINE: [&str; ICON_SIZE] = [
    "......KKK.......",
    "......KYK.......",
    ".....KKYKK......",
    ".....KY.YK......",
    "..KKKKY.YKKKK...",
    ".KKYYYY.YAAAKK..",
    ".KY.........hK..",
    ".KKY.......hKK..",
    "..KKA.....hKK...",
    "...Ky.....hK....",
    "...Ky..y..hK....",
    "...KyyyKhhhK....",
    "..KKyKKKKKhKK...",
    "..KyKK...KKhK...",
    "..KKK.....KKK...",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::StarFilled`].
const GRID_STAR_FILLED: [&str; ICON_SIZE] = [
    "......KKK.......",
    "......KYK.......",
    ".....KKYKK......",
    ".....KYYYK......",
    "..KKKKYYYKKKK...",
    ".KKYYYYYYAAAKK..",
    ".KYYYAAAAAAAhK..",
    ".KKYAAYAAAAhKK..",
    "..KKAwAAAAhKK...",
    "...KyyyyyhhK....",
    "...KyyyyhhhK....",
    "...KyyyKhhhK....",
    "..KKyKKKKKhKK...",
    "..KyKK...KKhK...",
    "..KKK.....KKK...",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Upload`].
const GRID_UPLOAD: [&str; ICON_SIZE] = [
    "................",
    "................",
    ".......KK.......",
    "......KEeK......",
    ".....KEEeeK.....",
    "....KEEEeeeK....",
    "....KKEEeeKK....",
    ".....KEEeeK.....",
    ".....KEEeeK.....",
    ".....KEeeeK.....",
    ".....KEeeeK.....",
    "..Ks........gK..",
    "..Ks........gK..",
    "..KsddddddddgK..",
    "..KKKKKKKKKKKK..",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Download`].
const GRID_DOWNLOAD: [&str; ICON_SIZE] = [
    "................",
    ".....KCCccK.....",
    ".....KCCccK.....",
    ".....KCCccK.....",
    ".....KCcccK.....",
    "....KKCCccKK....",
    "....KCCCcccK....",
    ".....KCCccK.....",
    "......KCcK......",
    ".......KK.......",
    "................",
    "..Ks........gK..",
    "..Ks........gK..",
    "..KsddddddddgK..",
    "..KKKKKKKKKKKK..",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::NewFolder`].
const GRID_NEW_FOLDER: [&str; ICON_SIZE] = [
    "................",
    "................",
    "................",
    "...KKKKK........",
    "..KAAAaaK.......",
    ".KKKKKKKKKKKK...",
    ".KAAAAAAAAAAK...",
    ".KAaaaaaaaahK...",
    ".KAaaaaa..KKK...",
    ".KAaaaaa.KEEeK..",
    ".KAaaaaaKEEweEK.",
    ".KaaaaaaKwwwwwK.",
    ".KaaahhhKEewffK.",
    ".KKKKKKK.KeffK..",
    "..........KKK...",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Trash`].
const GRID_TRASH: [&str; ICON_SIZE] = [
    "................",
    "......KKKK......",
    "......K..K......",
    "...KKKKKKKKKK...",
    "..KsssssssssgK..",
    "...KKKKKKKKKK...",
    "...KsSgSSgSdK...",
    "...KsSgSSgSdK...",
    "...KsSgSSgSdK...",
    "...KsSgSSgSdK...",
    "...KsSgSSgSdK...",
    "...KsSgSSgSdK...",
    "...KdggddggdK...",
    "....KsSggSdK....",
    "....KKKKKKKK....",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Refresh`].
const GRID_REFRESH: [&str; ICON_SIZE] = [
    ".....KKKKK......",
    "...KKKCCCKKK....",
    "..KKCCCCCCcKK...",
    ".KKCCCCCCcccKKKK",
    ".KCCCKKKKKcccKtK",
    ".KCCKK...KKctttK",
    "KKKKK....KctttKK",
    "KCCCKK...KKtttK.",
    "KCCCCK....KKKKK.",
    "CCCcKK...KKttK..",
    "CKcccKKKKKtttK..",
    "KKKcccttttttKK..",
    "..KKcttttttKK...",
    "...KKKtttKKK....",
    ".....KKKKK......",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Edit`].
const GRID_EDIT: [&str; ICON_SIZE] = [
    "..........KKKK..",
    ".........KKQQKK.",
    "........KKQQqqK.",
    ".......KKssqqmK.",
    "......KKYsSSmKK.",
    ".....KKYAaSgKK..",
    "....KKYAaahKK...",
    "...KKYAaahKK....",
    "..KKYAaahKK.....",
    "..KYAaahKK......",
    "..KYoahKK.......",
    ".KKoohKK........",
    ".KKKKKK.........",
    ".KKK............",
    "................",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Play`].
const GRID_PLAY: [&str; ICON_SIZE] = [
    "................",
    "..KKKK..........",
    "..KEEKK.........",
    "..KEEEKKK.......",
    "..KEEweeKKK.....",
    "..KEEwEeeeKKK...",
    "..KEEEeeeeeeKKK.",
    "..KEEEeeeeeeffK.",
    "..KEEEeeeeeeffK.",
    "..KEEEeeeeeeKKK.",
    "..KEEEeeeeKKK...",
    "..KEEEeeKKK.....",
    "..KfffKKK.......",
    "..KffKK.........",
    "..KKKK..........",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Copy`].
const GRID_COPY: [&str; ICON_SIZE] = [
    "................",
    "...KKKKKK.......",
    "..KsSSSSgK......",
    "..KsgggggK......",
    "..KsSSSSgK......",
    "..KsgggKKKKKK...",
    "..KsSSKwwwwwsK..",
    "..KsSSKwwwwwsK..",
    "..KsSSKwggggsK..",
    "..KsSSKwwwwwsK..",
    "...KKKKwggggsK..",
    "......KwwwwwsK..",
    "......KwggggsK..",
    "......KwwwwwsK..",
    ".......KKKKKK...",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Key`].
const GRID_KEY: [&str; ICON_SIZE] = [
    "..KKKKKK........",
    ".KKYYYYKK.......",
    "KKYYYYAAK.......",
    "KYYY.KAAKK......",
    "KYY...KhhK......",
    "KYYK..hhhK......",
    "KYyyKhhAKK......",
    "KKyyhhhyAKK.....",
    ".KKKhhKKyAKK....",
    "...KKKKKKyAKK...",
    ".......KKAyAKK..",
    ".......KAAAyAK..",
    ".......KKKKAyK..",
    "..........KaKK..",
    "..........KKK...",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Duplicate`].
const GRID_DUPLICATE: [&str; ICON_SIZE] = [
    "................",
    "..KKKKKKK.......",
    ".KGrGaGeGK......",
    ".KDDDDDDDK......",
    ".KDDcDDDDK......",
    ".KDDDcDDDK......",
    ".KDDcDsKKKKKKK..",
    ".KddddKGcGaGeGK.",
    "..KKKKKDDDDDDDK.",
    "......KDcDDDDDK.",
    "......KDDcDDDDK.",
    "......KDDcDssDK.",
    "......KDDDDDDDK.",
    "......KdddddddK.",
    ".......KKKKKKK..",
    "................",
];

/// 16x16 pixel-art grid for [`PixelIcon::Close`].
const GRID_CLOSE: [&str; ICON_SIZE] = [
    "................",
    ".KKKK......KKKK.",
    ".KRRKK....KKRRK.",
    ".KRRRKK..KKRRRK.",
    ".KKRRRKKKKRRRKK.",
    "..KKrrrKKrrrKK..",
    "...KKrrrrrrKK...",
    "....KKrrrrKK....",
    "....KKrrrrKK....",
    "...KKrrrrrxKK...",
    "..KKrrrKKrxxKK..",
    ".KKxxxKKKKxxxKK.",
    ".KxxxKK..KKxxxK.",
    ".KxxKK....KKxxK.",
    ".KKKK......KKKK.",
    "................",
];

/// Maps a single pixel-art palette character to its RGBA color.
///
/// `.` (and an unmapped character) decodes to transparent.
pub fn palette_color(ch: char) -> Color32 {
    match ch {
        '.' | ' ' => Color32::TRANSPARENT,
        'K' => Color32::from_rgb(10, 14, 26),
        'k' => Color32::from_rgb(30, 41, 59),
        'D' => Color32::from_rgb(17, 24, 39),
        'd' => Color32::from_rgb(51, 65, 85),
        'G' => Color32::from_rgb(71, 85, 105),
        'g' => Color32::from_rgb(100, 116, 139),
        'S' => Color32::from_rgb(148, 163, 184),
        's' => Color32::from_rgb(203, 213, 225),
        'W' => Color32::from_rgb(226, 232, 240),
        'w' => Color32::from_rgb(255, 255, 255),
        'm' => Color32::from_rgb(192, 38, 211),
        'M' => Color32::from_rgb(232, 121, 249),
        'p' => Color32::from_rgb(134, 25, 143),
        'P' => Color32::from_rgb(240, 171, 252),
        'q' => Color32::from_rgb(190, 24, 93),
        'Q' => Color32::from_rgb(244, 114, 182),
        'c' => Color32::from_rgb(34, 211, 238),
        'C' => Color32::from_rgb(165, 243, 252),
        't' => Color32::from_rgb(8, 145, 178),
        'T' => Color32::from_rgb(21, 94, 117),
        'b' => Color32::from_rgb(59, 130, 246),
        'B' => Color32::from_rgb(147, 197, 253),
        'u' => Color32::from_rgb(29, 78, 216),
        'U' => Color32::from_rgb(30, 58, 138),
        'e' => Color32::from_rgb(34, 197, 94),
        'E' => Color32::from_rgb(134, 239, 172),
        'f' => Color32::from_rgb(21, 128, 61),
        'F' => Color32::from_rgb(22, 101, 52),
        'l' => Color32::from_rgb(163, 230, 53),
        'a' => Color32::from_rgb(245, 158, 11),
        'A' => Color32::from_rgb(251, 191, 36),
        'y' => Color32::from_rgb(250, 204, 21),
        'Y' => Color32::from_rgb(254, 240, 138),
        'o' => Color32::from_rgb(251, 146, 60),
        'O' => Color32::from_rgb(194, 65, 12),
        'h' => Color32::from_rgb(146, 64, 14),
        'H' => Color32::from_rgb(120, 53, 15),
        'r' => Color32::from_rgb(239, 68, 68),
        'R' => Color32::from_rgb(248, 113, 113),
        'x' => Color32::from_rgb(185, 28, 28),
        'X' => Color32::from_rgb(127, 29, 29),
        'v' => Color32::from_rgb(139, 92, 246),
        'V' => Color32::from_rgb(196, 181, 253),
        'i' => Color32::from_rgb(67, 56, 202),
        'I' => Color32::from_rgb(49, 46, 129),
        'j' => Color32::from_rgb(30, 27, 75),
        'J' => Color32::from_rgb(129, 140, 248),
        _ => Color32::TRANSPARENT,
    }
}

/// Decodes an icon's 16x16 ASCII grid into 1024 unmultiplied RGBA bytes
/// (row-major, top-to-bottom, left-to-right).
pub fn icon_rgba(icon: PixelIcon) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(RGBA_LEN);
    for row in icon.grid() {
        debug_assert_eq!(
            row.len(),
            ICON_SIZE,
            "icon {:?} has a row with {} columns instead of 16",
            icon,
            row.len()
        );
        let mut chars = row.chars().chain(std::iter::repeat('.'));
        for _ in 0..ICON_SIZE {
            let ch = chars.next().unwrap_or('.');
            let color = palette_color(ch);
            rgba.extend_from_slice(&[color.r(), color.g(), color.b(), color.a()]);
        }
    }
    debug_assert_eq!(rgba.len(), RGBA_LEN);
    rgba
}

/// Builds the nearest-neighbor-friendly [`ColorImage`] for an icon.
pub fn icon_image(icon: PixelIcon) -> ColorImage {
    let rgba = icon_rgba(icon);
    ColorImage::from_rgba_unmultiplied([ICON_SIZE, ICON_SIZE], &rgba)
}

// ============================================================================
// Atlas
// ============================================================================

/// Lazily-populated cache of nearest-filtered 16x16 icon textures.
///
/// Call [`PixelIconAtlas::ensure_loaded`] once per frame (it is idempotent and
/// cheap after the first call), then blit icons with [`PixelIconAtlas::paint`],
/// [`PixelIconAtlas::image`] or [`PixelIconAtlas::image_tinted`].
#[derive(Clone, Default)]
pub struct PixelIconAtlas {
    textures: HashMap<PixelIcon, TextureHandle>,
}

impl PixelIconAtlas {
    /// Uploads every icon texture once on first use using
    /// [`TextureOptions::NEAREST`] for crisp, unblurred pixel art.
    pub fn ensure_loaded(&mut self, ctx: &egui::Context) {
        if self.textures.len() == PixelIcon::ALL.len() {
            return;
        }
        for &icon in PixelIcon::ALL {
            if self.textures.contains_key(&icon) {
                continue;
            }
            let handle = ctx.load_texture(
                format!("ams_pixel_icon_{}", icon.name()),
                icon_image(icon),
                TextureOptions::NEAREST,
            );
            self.textures.insert(icon, handle);
        }
    }

    /// Returns the loaded texture handle for `icon`, if [`Self::ensure_loaded`]
    /// has already run.
    #[allow(dead_code)]
    pub fn get(&self, icon: PixelIcon) -> Option<&TextureHandle> {
        self.textures.get(&icon)
    }

    /// Blits an icon into `rect` with a multiplicative `tint`
    /// (`Color32::WHITE` keeps the original pixel-art colors).
    pub fn paint(&self, painter: &egui::Painter, icon: PixelIcon, rect: Rect, tint: Color32) {
        if let Some(tex) = self.textures.get(&icon) {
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
    /// and files are categorized by extension (source/config, archive, binary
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
            // Plain text, logs, documentation and anything unknown
            _ => match base {
                "makefile" | "dockerfile" | "cmakelists.txt" | "cargo.lock"
                | "cargo.toml" | "justfile" | "rakefile" | "gemfile" | "vagrantfile"
                | "procfile" => PixelIcon::FileCode,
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

/// Renders a MobaXterm-style ribbon button with a pixel icon and crisp 10px label.
///
/// * When `compact == false` the button is a vertical ribbon tile: a 20x20
///   pixel icon centered above the label.
/// * When `compact == true` the button is a compact inline chip: a 16x16 pixel
///   icon followed by the label.
///
/// Hover and active states get crisp background fills, a 1px framed border
/// (`border` on hover, `accent` when active) and a short accent underline when
/// active. The pixel icon always stays full-color (un-tinted) so the retro art
/// pops against any theme.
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
        let icon_size = 20.0_f32;
        let pad_x = 6.0_f32;
        let pad_y = 4.0_f32;
        let gap = 2.0_f32;
        let content_w = label_size.x.max(icon_size);
        let width = (content_w + pad_x * 2.0).max(44.0);
        let height = pad_y + icon_size + gap + label_size.y + pad_y;
        (icon_size, pad_x, pad_y, gap, width, height)
    };

    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(2);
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
        painter.rect_filled(bar, CornerRadius::same(1), accent);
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

/// Renders a 36x36 activity-rail button with a centered 20x20 pixel icon.
///
/// When `active`, the button gets `bg_active`, a crisp 3px left accent bar in
/// `accent` and a subtle accent framing; hovering otherwise paints `bg_hover`.
/// The tooltip is attached automatically.
#[allow(clippy::too_many_arguments)]
pub fn rail_button(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    tooltip: &str,
    active: bool,
    accent: Color32,
    bg_hover: Color32,
    bg_active: Color32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let radius = CornerRadius::same(3);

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
            Stroke::new(1.0, accent.gamma_multiply(0.45)),
            StrokeKind::Inside,
        );
        let bar = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + 7.0),
            Pos2::new(rect.left() + 3.0, rect.bottom() - 7.0),
        );
        painter.rect_filled(bar, CornerRadius::same(1), accent);
    }

    let icon_rect = Rect::from_min_size(
        Pos2::new(
            (rect.center().x - 10.0).round(),
            (rect.center().y - 10.0).round(),
        ),
        Vec2::splat(20.0),
    );
    atlas.paint(painter, icon, icon_rect, Color32::WHITE);

    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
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
        let radius = CornerRadius::same(4);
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
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_renders_valid_16x16_rgba() {
        assert_eq!(PixelIcon::ALL.len(), 44, "expected all 44 icons in ALL");
        assert_eq!(ALL.len(), PixelIcon::ALL.len());

        let mut seen = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for &icon in PixelIcon::ALL {
            assert!(seen.insert(icon), "duplicate icon in PixelIcon::ALL: {icon:?}");
            assert!(
                names.insert(icon.name()),
                "duplicate icon name for {icon:?}: {}",
                icon.name()
            );

            let grid = icon.grid();
            assert_eq!(grid.len(), 16, "{icon:?} must have exactly 16 rows");
            for (row_idx, row) in grid.iter().enumerate() {
                assert_eq!(
                    row.len(),
                    16,
                    "{icon:?} row {row_idx} must have exactly 16 ASCII columns, got {:?}",
                    row
                );
                assert!(
                    row.is_ascii(),
                    "{icon:?} row {row_idx} must contain only ASCII characters"
                );
                for ch in row.chars() {
                    assert!(
                        ch == '.' || palette_color(ch) != Color32::TRANSPARENT,
                        "{icon:?} row {row_idx} uses an unmapped palette character {ch:?}"
                    );
                }
            }

            let rgba = icon_rgba(icon);
            assert_eq!(
                rgba.len(),
                16 * 16 * 4,
                "{icon:?} must decode to 1024 RGBA bytes"
            );
            assert_eq!(rgba.len(), RGBA_LEN);

            let visible = rgba.chunks_exact(4).filter(|px| px[3] > 0).count();
            assert!(
                visible >= 12,
                "{icon:?} must have at least 12 visible pixels, got {visible}"
            );

            // ColorImage decode sanity check
            let image = icon_image(icon);
            assert_eq!(image.resolution(), [16, 16]);
            assert_eq!(image.pixels().len(), 256);
            let image_visible = image
                .pixels()
                .iter()
                .filter(|px| px.a() > 0)
                .count();
            assert_eq!(image_visible, visible, "{icon:?} image pixel count mismatch");
            for px in image.pixels() {
                assert!(
                    px.a() == 0 || px.a() == 255,
                    "{icon:?} must use crisp opaque or transparent pixels only, got {px:?}"
                );
            }
        }
        assert_eq!(seen.len(), 44);
    }

    #[test]
    fn file_icon_mapping_works() {
        // Directories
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

        // Code / config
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

        // Archives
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

        // Text / logs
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

        // Binary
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
    fn atlas_loads_all_icons_once_with_nearest_filtering() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        assert!(atlas.get(PixelIcon::Logo).is_none());

        atlas.ensure_loaded(&ctx);
        assert_eq!(atlas.textures.len(), PixelIcon::ALL.len());
        for &icon in PixelIcon::ALL {
            let tex = atlas.get(icon).expect("icon should be loaded");
            assert_eq!(tex.resolution(), [16, 16]);
            assert_eq!(tex.name(), format!("ams_pixel_icon_{}", icon.name()));
        }

        // Idempotent: second call must keep the exact same texture ids.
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
        let accent = Color32::from_rgb(56, 189, 248);
        let fg = Color32::from_rgb(230, 237, 243);
        let muted = Color32::from_rgb(139, 148, 158);
        let bg_active = Color32::from_rgb(26, 50, 72);
        let bg_hover = Color32::from_rgb(35, 45, 62);
        let border = Color32::from_rgb(38, 48, 64);

        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 480.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            atlas.ensure_loaded(ui.ctx());
            egui::CentralPanel::default().show(ui, |ui| {
                // Vertical ribbon tiles (20x20 icon over 10px label)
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
                        assert!(response.rect.width() >= 44.0);
                        assert!(response.rect.height() >= 36.0);
                    }
                });
                // Compact chips (16x16 icon + inline label) and icon-only buttons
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
                            atlas.image_tinted(ui, icon, 20.0, Color32::from_rgb(255, 200, 0));
                        assert_eq!(tinted.rect.size(), Vec2::splat(20.0));
                    }
                });
                ui.horizontal(|ui| {
                    let rail_active = rail_button(
                        ui,
                        &atlas,
                        PixelIcon::AiRobot,
                        "AI Hub",
                        true,
                        accent,
                        bg_hover,
                        bg_active,
                    );
                    assert_eq!(rail_active.rect.size(), Vec2::splat(36.0));
                    let rail_idle = rail_button(
                        ui,
                        &atlas,
                        PixelIcon::SshServer,
                        "Hosts",
                        false,
                        accent,
                        bg_hover,
                        bg_active,
                    );
                    assert_eq!(rail_idle.rect.size(), Vec2::splat(36.0));
                    let close = icon_button(ui, &atlas, PixelIcon::Close, 16.0, "Close");
                    assert_eq!(close.rect.size(), Vec2::splat(24.0));
                    let settings = icon_button(ui, &atlas, PixelIcon::Settings, 20.0, "Settings");
                    assert_eq!(settings.rect.size(), Vec2::splat(28.0));
                });
            });
        });
        assert!(
            !output.shapes.is_empty(),
            "headless widget frame should emit painted shapes"
        );
        // In a headless test nobody uploads the texture deltas to a GPU, so
        // acknowledge them before the output is dropped.
        output.textures_delta.clear();
    }
}
