use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SavedProtocol {
    #[default]
    Ssh,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    #[default]
    Auto,
    Password,
    KeyFile,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeName {
    #[default]
    MonoIce,
    #[serde(alias = "signal_graphite")]
    SignalOrange,
    AcidLime,
    VioletNight,
    MintPhosphor,
    AmberInstrument,
    SignalPaper,
    #[serde(alias = "aurora", alias = "midnight")]
    CupertinoDark,
    #[serde(alias = "obsidian", alias = "moba_dark")]
    MobaGraphite,
    #[serde(alias = "tokyo_night")]
    MobaClassic,
    CarbonMono,
    PaperLight,
    GruvboxRetro,
    Win2kSteel,
    ThinkpadCrimson,
    PhosphorMoss,
    NordicSlate,
    WarmParchment,
    ObsidianCopper,
    AnomalyInk,
    CupertinoSilver,
}

impl ThemeName {
    pub fn label(self) -> &'static str {
        match self {
            Self::MonoIce => "Mono Ice",
            Self::SignalOrange => "Signal Orange",
            Self::AcidLime => "Acid Lime",
            Self::VioletNight => "Violet Night",
            Self::MintPhosphor => "Mint Phosphor",
            Self::AmberInstrument => "Amber Instrument",
            Self::SignalPaper => "Signal Paper",
            Self::CupertinoDark => "Cupertino Dark",
            Self::MobaGraphite => "Moba Graphite",
            Self::MobaClassic => "Moba Classic",
            Self::CarbonMono => "Carbon Mono",
            Self::PaperLight => "Paper Light",
            Self::GruvboxRetro => "Gruvbox Retro",
            Self::Win2kSteel => "Win2K Steel",
            Self::ThinkpadCrimson => "ThinkPad Crimson",
            Self::PhosphorMoss => "Phosphor Moss",
            Self::NordicSlate => "Nordic Slate",
            Self::WarmParchment => "Warm Parchment",
            Self::ObsidianCopper => "Obsidian Copper",
            Self::AnomalyInk => "Anomaly Ink",
            Self::CupertinoSilver => "Cupertino Silver",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&t| t == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub const ALL: [ThemeName; 21] = [
        Self::MonoIce,
        Self::SignalOrange,
        Self::AcidLime,
        Self::VioletNight,
        Self::MintPhosphor,
        Self::AmberInstrument,
        Self::SignalPaper,
        Self::CupertinoDark,
        Self::MobaGraphite,
        Self::MobaClassic,
        Self::CarbonMono,
        Self::PaperLight,
        Self::GruvboxRetro,
        Self::Win2kSteel,
        Self::ThinkpadCrimson,
        Self::PhosphorMoss,
        Self::NordicSlate,
        Self::WarmParchment,
        Self::ObsidianCopper,
        Self::AnomalyInk,
        Self::CupertinoSilver,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum IconPack {
    #[default]
    Signal,
    Win2kClassic,
    IsoBeos,
    IndieAseprite,
    Pc98Hardware,
    CrtDither,
    AnomalyEditorial,
    AppleCupertino,
}

impl IconPack {
    pub fn label(self) -> &'static str {
        match self {
            Self::Signal => "Signal",
            Self::Win2kClassic => "Win2K Classic",
            Self::IsoBeos => "Isometric BeOS",
            Self::IndieAseprite => "Indie Aseprite",
            Self::Pc98Hardware => "PC-98 Enamel",
            Self::CrtDither => "CRT Dither",
            Self::AnomalyEditorial => "Anomaly Editorial",
            Self::AppleCupertino => "Cupertino SF",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Signal => "signal",
            Self::Win2kClassic => "win2k",
            Self::IsoBeos => "iso_beos",
            Self::IndieAseprite => "indie_aseprite",
            Self::Pc98Hardware => "pc98_hardware",
            Self::CrtDither => "crt_dither",
            Self::AnomalyEditorial => "anomaly_editorial",
            Self::AppleCupertino => "apple_cupertino",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&p| p == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub const ALL: [IconPack; 8] = [
        Self::Signal,
        Self::AppleCupertino,
        Self::Win2kClassic,
        Self::IsoBeos,
        Self::IndieAseprite,
        Self::Pc98Hardware,
        Self::CrtDither,
        Self::AnomalyEditorial,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExplorerDensity {
    #[default]
    Compact,
    Comfortable,
}

impl ExplorerDensity {
    pub fn row_height(self) -> f32 {
        match self {
            Self::Compact => 26.0,
            Self::Comfortable => 31.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Comfortable => "Comfortable",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSession {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub protocol: SavedProtocol,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub auth_method: AuthMethod,
    #[serde(default)]
    pub key_path: Option<String>,
    #[serde(default)]
    pub jump_host: Option<String>,
    #[serde(default)]
    pub agent_forwarding: bool,
    #[serde(default)]
    pub x11_forwarding: bool,
    #[serde(default)]
    pub shell: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub startup_command: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    /// Label colour (0 = none, 1..=6 = red, orange, yellow, green, blue, purple).
    #[serde(default)]
    pub color: u8,
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
    /// Last time this entry was launched (drives "Recent" on Home).
    #[serde(default)]
    pub last_used: Option<DateTime<Utc>>,
    #[serde(default)]
    pub use_count: u32,
}

fn default_ssh_port() -> u16 {
    22
}

impl SavedSession {
    pub fn new_ssh(
        name: impl Into<String>,
        host: impl Into<String>,
        port: u16,
        username: impl Into<String>,
    ) -> Self {
        Self {
            id: short_id(),
            name: name.into(),
            folder: String::new(),
            protocol: SavedProtocol::Ssh,
            host: host.into(),
            port,
            username: username.into(),
            auth_method: AuthMethod::Auto,
            key_path: None,
            jump_host: None,
            agent_forwarding: false,
            x11_forwarding: false,
            shell: None,
            cwd: None,
            tags: Vec::new(),
            startup_command: None,
            favorite: false,
            color: 0,
            created_at: Utc::now(),
            last_used: None,
            use_count: 0,
        }
    }

    pub fn new_local(name: impl Into<String>, shell: impl Into<String>) -> Self {
        Self {
            id: short_id(),
            name: name.into(),
            folder: "Local".to_string(),
            protocol: SavedProtocol::Local,
            host: "localhost".to_string(),
            port: 0,
            username: String::new(),
            auth_method: AuthMethod::Auto,
            key_path: None,
            jump_host: None,
            agent_forwarding: false,
            x11_forwarding: false,
            shell: Some(shell.into()),
            cwd: None,
            tags: Vec::new(),
            startup_command: None,
            favorite: false,
            color: 0,
            created_at: Utc::now(),
            last_used: None,
            use_count: 0,
        }
    }
}

/// Reads a config file written by another version of the app without throwing the user's
/// choices away. A strict parse is tried first; if a field doesn't fit (a value this version
/// doesn't know, a changed type), every readable key is kept on top of `base`, list entries one by
/// one and tables key by key, and only what can't be read falls back. Returns the value and
/// whether anything was dropped. `None` when the text isn't TOML at all.
pub fn parse_lenient<T: Serialize + serde::de::DeserializeOwned>(text: &str, base: T) -> Option<(T, bool)> {
    if let Ok(v) = toml::from_str::<T>(text) {
        return Some((v, false));
    }
    let user: toml::Table = toml::from_str(text).ok()?;
    let mut merged: toml::Table = toml::from_str(&toml::to_string(&base).ok()?).ok()?;
    let fits = |t: &toml::Table| toml::Value::Table(t.clone()).try_into::<T>().is_ok();
    for (key, value) in user {
        let mut cand = merged.clone();
        cand.insert(key.clone(), value.clone());
        if fits(&cand) {
            merged = cand;
            continue;
        }
        match value {
            toml::Value::Array(items) => {
                let mut kept: Vec<toml::Value> = Vec::new();
                for item in items {
                    let mut cand = merged.clone();
                    let mut trial = kept.clone();
                    trial.push(item);
                    cand.insert(key.clone(), toml::Value::Array(trial.clone()));
                    if fits(&cand) {
                        kept = trial;
                    }
                }
                let mut cand = merged.clone();
                cand.insert(key, toml::Value::Array(kept));
                if fits(&cand) {
                    merged = cand;
                }
            }
            toml::Value::Table(sub) => {
                for (k, v) in sub {
                    let mut cand = merged.clone();
                    let mut inner = match cand.get(&key) {
                        Some(toml::Value::Table(t)) => t.clone(),
                        _ => toml::Table::new(),
                    };
                    inner.insert(k, v);
                    cand.insert(key.clone(), toml::Value::Table(inner));
                    if fits(&cand) {
                        merged = cand;
                    }
                }
            }
            _ => {}
        }
    }
    toml::Value::Table(merged).try_into::<T>().ok().map(|v| (v, true))
}

/// Keeps a copy of a config file this version couldn't fully read (`settings.toml` →
/// `settings.unreadable-<time>.toml`) before anything is saved over it.
pub fn preserve_unreadable(path: &Path) {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("config");
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let copy = path.with_file_name(format!("{stem}.unreadable-{stamp}.toml"));
    let _ = std::fs::copy(path, copy);
}

/// Loads a config file, keeping what it can (see [`parse_lenient`]).
pub fn load_lenient<T: Serialize + serde::de::DeserializeOwned>(path: &Path, base: impl Fn() -> T) -> T {
    let Ok(text) = std::fs::read_to_string(path) else {
        return base();
    };
    match parse_lenient(&text, base()) {
        Some((v, false)) => v,
        Some((v, true)) => {
            eprintln!("{}: kept the readable parts; a copy of the original was saved", path.display());
            preserve_unreadable(path);
            v
        }
        None => {
            eprintln!("{} is not valid TOML; starting from defaults (original kept)", path.display());
            preserve_unreadable(path);
            base()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionStore {
    /// Folders created on their own: one with sessions exists because they name it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    #[serde(default)]
    pub sessions: Vec<SavedSession>,
}

impl SessionStore {
    pub fn load_default() -> Self {
        let Some(path) = sessions_file_path() else {
            return Self::default();
        };
        if !path.exists() {
            return Self::default();
        }
        load_lenient(&path, Self::default)
    }

    pub fn save_default(&self) -> anyhow::Result<()> {
        let Some(path) = sessions_file_path() else {
            anyhow::bail!("Could not resolve configuration directory");
        };
        self.save_to_path(&path)
    }

    pub fn load_from_path(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        let store = toml::from_str(&text)?;
        Ok(store)
    }

    pub fn save_to_path(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = unique_temp_path(path);
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn upsert(&mut self, session: SavedSession) {
        if let Some(existing) = self.sessions.iter_mut().find(|s| s.id == session.id) {
            *existing = session;
        } else {
            self.sessions.push(session);
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.sessions.len();
        self.sessions.retain(|s| s.id != id);
        self.sessions.len() != before
    }

    /// Records a launch of `id` (recency + frequency). Missing ids are ignored.
    pub fn mark_used(&mut self, id: &str) {
        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) {
            s.last_used = Some(Utc::now());
            s.use_count = s.use_count.saturating_add(1);
        }
    }

    /// Flips the `favorite` flag of a saved session and returns the new value.
    pub fn toggle_favorite(&mut self, id: &str) -> anyhow::Result<bool> {
        let session = self
            .sessions
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| anyhow::anyhow!("Saved session '{id}' not found"))?;
        session.favorite = !session.favorite;
        Ok(session.favorite)
    }

    /// Merges parsed SSH hosts into the store, skipping duplicates by (host, port, username) or name.
    pub fn merge_imported(&mut self, imported: Vec<SavedSession>) -> usize {
        let mut seen_keys: HashSet<(String, u16, String)> = self
            .sessions
            .iter()
            .filter(|s| s.protocol == SavedProtocol::Ssh)
            .map(|s| (s.host.to_lowercase(), s.port, s.username.clone()))
            .collect();
        let mut seen_names: HashSet<String> = self
            .sessions
            .iter()
            .map(|s| s.name.to_lowercase())
            .collect();

        let mut added = 0;
        for entry in imported {
            let key = (
                entry.host.to_lowercase(),
                entry.port,
                entry.username.clone(),
            );
            if seen_keys.contains(&key) || seen_names.contains(&entry.name.to_lowercase()) {
                continue;
            }
            seen_keys.insert(key);
            seen_names.insert(entry.name.to_lowercase());
            self.sessions.push(entry);
            added += 1;
        }
        added
    }
}

fn default_true() -> bool {
    true
}

/// Per-extension editor behaviour (`ext` is lower-case without dot, `*` = fallback).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorRule {
    pub ext: String,
    pub tab_width: u8,
    pub use_spaces: bool,
    pub word_wrap: bool,
    /// `auto` or a language id (`rust`, `python`, `json`, `plain`, …).
    pub syntax: String,
    pub trim_trailing_ws: bool,
    pub final_newline: bool,
    pub auto_indent: bool,
}

impl Default for EditorRule {
    fn default() -> Self {
        Self {
            ext: "*".to_string(),
            tab_width: 4,
            use_spaces: true,
            word_wrap: false,
            syntax: "auto".to_string(),
            trim_trailing_ws: false,
            final_newline: false,
            auto_indent: true,
        }
    }
}

impl EditorRule {
    pub fn new(ext: &str, tab_width: u8, use_spaces: bool, word_wrap: bool) -> Self {
        Self {
            ext: ext.to_string(),
            tab_width,
            use_spaces,
            word_wrap,
            ..Self::default()
        }
    }
}

pub fn default_editor_rules() -> Vec<EditorRule> {
    let mut v = vec![
        EditorRule::new("*", 4, true, false),
        EditorRule::new("rs", 4, true, false),
        EditorRule::new("py", 4, true, false),
        EditorRule::new("go", 4, false, false),
        EditorRule::new("c", 4, true, false),
        EditorRule::new("h", 4, true, false),
        EditorRule::new("cpp", 4, true, false),
        EditorRule::new("java", 4, true, false),
        EditorRule::new("php", 4, true, false),
        EditorRule::new("sql", 2, true, false),
        EditorRule::new("makefile", 8, false, false),
        EditorRule::new("mk", 8, false, false),
    ];
    for ext in [
        "js", "mjs", "ts", "tsx", "jsx", "json", "yml", "yaml", "html", "css", "scss", "xml",
        "sh", "bash", "zsh", "toml", "lua",
    ] {
        v.push(EditorRule::new(ext, 2, true, false));
    }
    for ext in ["md", "txt", "log"] {
        v.push(EditorRule::new(ext, 2, true, true));
    }
    for ext in ["conf", "ini", "cfg", "service", "env", "properties"] {
        let mut r = EditorRule::new(ext, 4, true, false);
        r.final_newline = true;
        v.push(r);
    }
    v
}

/// Built-in ambient backdrop rendered behind floating islands and translucent rails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackdropStyle {
    Midnight,
    Nebula,
    Aurora,
    Ember,
    Solid,
    /// Made by the user in Settings: their own colours, placed where they like,
    /// optionally drifting slowly like a lava lamp.
    #[default]
    Custom,
}

/// One coloured glow of a custom backdrop. Position and size are fractions of the window.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BackdropBlob {
    pub color: [u8; 3],
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

/// A backdrop of the user's own: a base colour with up to five soft glows on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomBackdrop {
    pub base: [u8; 3],
    pub blobs: Vec<BackdropBlob>,
    /// 0 = still; up to 1 = the glows drift and breathe like a lava lamp.
    pub motion: f32,
}

impl CustomBackdrop {
    pub const MAX_BLOBS: usize = 5;

    /// Ready-made starting points: name and backdrop.
    pub fn presets() -> Vec<(&'static str, CustomBackdrop)> {
        let b = |color: [u8; 3], x: f32, y: f32, size: f32| BackdropBlob { color, x, y, size };
        vec![
            ("Aurora", CustomBackdrop {
                base: [8, 14, 24],
                blobs: vec![b([40, 210, 160], 0.22, 0.30, 0.55), b([90, 110, 255], 0.75, 0.25, 0.50), b([150, 70, 220], 0.55, 0.85, 0.50)],
                motion: 0.35,
            }),
            ("Sunset", CustomBackdrop {
                base: [24, 10, 22],
                blobs: vec![b([255, 120, 60], 0.20, 0.80, 0.55), b([235, 60, 120], 0.70, 0.65, 0.50), b([120, 60, 200], 0.60, 0.15, 0.50)],
                motion: 0.3,
            }),
            ("Ocean", CustomBackdrop {
                base: [4, 14, 28],
                blobs: vec![b([20, 120, 220], 0.25, 0.25, 0.60), b([20, 200, 210], 0.80, 0.75, 0.50), b([60, 80, 200], 0.65, 0.20, 0.40)],
                motion: 0.25,
            }),
            ("Lava", CustomBackdrop {
                base: [20, 6, 6],
                blobs: vec![
                    b([255, 80, 20], 0.25, 0.70, 0.45),
                    b([255, 170, 40], 0.65, 0.35, 0.40),
                    b([220, 30, 60], 0.80, 0.80, 0.45),
                    b([255, 110, 30], 0.40, 0.15, 0.35),
                ],
                motion: 0.75,
            }),
            ("Forest", CustomBackdrop {
                base: [8, 18, 12],
                blobs: vec![b([60, 180, 90], 0.25, 0.30, 0.55), b([180, 200, 70], 0.75, 0.70, 0.45), b([30, 120, 110], 0.60, 0.15, 0.45)],
                motion: 0.2,
            }),
        ]
    }
}

impl Default for CustomBackdrop {
    fn default() -> Self {
        Self::presets().swap_remove(0).1
    }
}

/// Where the dock (panel toggles: Sessions, Files, Editor, Snippets…) lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockMode {
    /// Floating pill above a bottom status bar (the showy look).
    Floating,
    /// Compact toggles inside the tab bar; no bottom bar.
    Top,
    /// Vertical rail on the left edge; no bottom bar. The default: what a new
    /// user expects, and it leaves the terminal its full height.
    #[default]
    Rail,
    /// No dock; panels via shortcuts and the command palette.
    Hidden,
}

/// Which side of the workspace a dockable island (sessions panel, files browser) sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum IslandSide {
    #[default]
    Left,
    Right,
}

/// A column of the workspace. The user can arrange them in any order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutPane {
    Sessions,
    Terminal,
    Editor,
    Files,
}

/// Look of the terminal's text cursor (programs that ask for a specific shape still win).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyle {
    #[default]
    Bar,
    Block,
    Underline,
}

/// Blank space the terminal shows around commands. It is only drawn: nothing is sent to the
/// shell, and copied text doesn't have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CommandSpacing {
    Off,
    /// A line before each prompt.
    BetweenCommands,
    /// Also a line between a command and its output.
    #[default]
    AroundCommands,
}

/// One terminal tab remembered between runs. `cwd` is the folder it was in, as the terminal
/// reported it; versions up to 0.6.4 ignore it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WorkspaceEntry {
    Local {
        shell: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    Ssh {
        saved_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
}

/// A file open in the editor when the app closed: a local path when `saved_id` is empty,
/// otherwise a remote path on that saved SSH session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SavedFile {
    #[serde(default)]
    pub saved_id: String,
    pub path: String,
}

/// A tab's tiling layout remembered between runs; `Pane` indexes `SavedTab::panes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum SavedTile {
    Pane { idx: usize },
    Sessions,
    Files,
    /// The editors appear only in `SavedTab::panels`: versions up to 0.6.4 can't read them in
    /// `layout`, and they ignore fields they don't know.
    Editor,
    EditorSide,
    Split {
        vertical: bool,
        ratio: f32,
        first: Box<SavedTile>,
        second: Box<SavedTile>,
    },
}

/// One terminal tab and how its tiles were arranged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub panes: Vec<WorkspaceEntry>,
    /// The tiles on screen, readable by every version.
    pub layout: SavedTile,
    /// Every panel of the tab, hidden ones in their place, so after a restart a panel shown
    /// again returns where it was. Older files lack it and use `layout`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panels: Option<SavedTile>,
    /// The panels of `panels` that were hidden, in the order they were hidden.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<SavedTile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: ThemeName,
    #[serde(default)]
    pub icon_pack: IconPack,
    pub font_size: f32,
    pub font_family: String,
    pub scrollback_lines: usize,
    pub agent_port: u16,
    pub agent_enabled: bool,
    pub agent_require_token: bool,
    pub agent_token: String,
    /// MCP tools the user turned off, by name.
    pub agent_disabled_tools: Vec<String>,
    pub right_click_paste: bool,
    pub copy_on_select: bool,
    pub highlight_output: bool,
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    #[serde(default)]
    pub compact_toolbar: bool,
    #[serde(default = "default_true")]
    pub sftp_follow_terminal: bool,
    /// Saved-session groups shown folded in the sidebar (`""` is the ungrouped one).
    pub collapsed_session_folders: Vec<String>,
    /// Internal schema version for one-time appearance upgrades.
    #[serde(default)]
    pub appearance_version: u8,
    #[serde(default = "default_editor_font_size")]
    pub editor_font_size: f32,
    #[serde(default = "default_true")]
    pub editor_line_numbers: bool,
    #[serde(default = "default_true")]
    pub editor_highlight_current_line: bool,
    #[serde(default = "default_true")]
    pub editor_show_minimap: bool,
    /// Markdown opens rendered instead of as text.
    #[serde(default = "default_true")]
    pub editor_markdown_preview: bool,
    #[serde(default = "default_editor_rules")]
    pub editor_rules: Vec<EditorRule>,
    /// Reopen the tabs and local files from the last session at startup.
    pub restore_tabs: bool,
    pub cursor_style: CursorStyle,
    /// Gliding cursor with a smooth blink (VS Code style).
    pub cursor_smooth: bool,
    pub command_spacing: CommandSpacing,
    /// Suggest commands typed before, and whether Tab takes the suggestion (→ always does).
    pub suggest_commands: bool,
    pub suggest_with_tab: bool,
    pub sidebar_side: IslandSide,
    /// Legacy uniform opacity (kept for backward compatibility with older configs).
    pub ui_opacity: f32,
    /// Built-in ambient canvas behind the floating islands (`midnight` / `nebula` / `aurora` / `ember` / `solid`).
    #[serde(default)]
    pub backdrop_style: BackdropStyle,
    /// The user's own backdrop, used when `backdrop_style` is `Custom`.
    pub custom_backdrop: CustomBackdrop,
    /// Opacity of the window backdrop against desktop windows behind it (0.2–1.0; 1.0 blocks desktop).
    #[serde(default = "default_backdrop_opacity")]
    pub backdrop_opacity: f32,
    /// Legacy floating side island opacity (kept for backward-compatible TOML deserialization; islands stay solid).
    #[serde(default = "default_panel_opacity")]
    pub panel_opacity: f32,
    /// Legacy terminal/editor opacity (kept for backward-compatible TOML deserialization; cards stay solid).
    #[serde(default = "default_terminal_opacity")]
    pub terminal_opacity: f32,
    /// Blur what's behind the window when the surfaces are see-through (Windows 11).
    pub frosted_glass: bool,
    /// Opacity of the floating dock's background, 0.3–1.0.
    pub dock_opacity: f32,
    /// Where the user dragged the dock: bottom-centre as a fraction of the window. `None` = default.
    pub dock_pos: Option<[f32; 2]>,
    /// Dock placement: floating, in the tab bar, a left rail or hidden.
    pub dock_mode: DockMode,
    /// Size of the dock (its buttons, wherever they are) and of the top bar, 1.0 = normal.
    pub dock_scale: f32,
    pub top_bar_scale: f32,
    pub sftp_side: IslandSide,
    /// When both islands share a side, the files browser sits on the outer edge.
    pub files_outer: bool,
    /// Left-to-right order of the workspace columns. Empty = derive from the older side settings.
    pub layout: Vec<LayoutPane>,
    /// Tabs open when the app last closed (written on exit).
    pub workspace: Vec<WorkspaceEntry>,
    pub workspace_active: usize,
    pub workspace_files: Vec<String>,
    /// Remote files open when the app closed; they reopen once their SSH terminal connects.
    pub workspace_remote_files: Vec<SavedFile>,
    /// The editor tab that was in front.
    pub workspace_active_file: Option<SavedFile>,
    /// Tabs with their split layout (newer than `workspace`, which stays as a fallback).
    pub workspace_tabs: Vec<SavedTab>,
    /// Space between the floating islands and around the workspace, in pixels.
    pub island_gap: f32,
    /// Dim the terminals / editors that do not have the keyboard focus.
    pub dim_unfocused: bool,
    /// How dark the unfocused panels get (0.05–0.6 of black over them).
    pub dim_strength: f32,
    pub workspace_tab_active: usize,
    /// Keyboard shortcut overrides: command id → `Ctrl+Shift+X` (empty = unassigned).
    #[serde(default)]
    pub keybindings: std::collections::BTreeMap<String, String>,
    /// Bookmarked remote folders per server (`user@host:port` → paths).
    #[serde(default)]
    pub sftp_bookmarks: std::collections::BTreeMap<String, Vec<String>>,
    /// Where each file was left (`origin|path` → window start, scroll in pixels), to reopen it there.
    #[serde(default)]
    pub editor_positions: std::collections::BTreeMap<String, (u64, f32)>,
    /// Flash the window / show a note when a command that ran for a while finishes in the background.
    #[serde(default = "default_true")]
    pub notify_long_commands: bool,
    /// Reconnect an SSH session that dropped (a few tries), instead of leaving a dead tab.
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    /// The first-run welcome has been shown.
    #[serde(default)]
    pub onboarded: bool,
    /// Version of the guided tour the user has accepted (0: none).
    #[serde(default)]
    pub tour_seen: u32,
    /// Version whose "What's new" has been shown.
    #[serde(default)]
    pub last_seen_version: String,
    /// Look for a newer release on start (only asks GitHub's public releases page).
    #[serde(default = "default_true")]
    pub check_updates: bool,
    /// Row density in the Files explorer (`compact` 26 px / `comfortable` 31 px).
    #[serde(default)]
    pub explorer_density: ExplorerDensity,
    /// Font size in the Files explorer (default 12.5 px).
    #[serde(default = "default_explorer_font_size")]
    pub explorer_font_size: f32,
    /// Render filenames in the Files explorer with the monospace font.
    #[serde(default)]
    pub explorer_mono_names: bool,
    /// Poll lightweight Linux server telemetry (CPU/RAM/Disk/Uptime) in the status bar for SSH sessions.
    #[serde(default = "default_true")]
    pub ssh_telemetry: bool,
}

fn default_editor_font_size() -> f32 {
    13.5
}

fn default_explorer_font_size() -> f32 {
    12.5
}

fn default_backdrop_opacity() -> f32 {
    0.90
}

fn default_panel_opacity() -> f32 {
    1.0
}

fn default_terminal_opacity() -> f32 {
    1.0
}

impl AppSettings {
    /// Left-to-right column order, always listing each column exactly once.
    pub fn pane_order(&self) -> Vec<LayoutPane> {
        let mut out: Vec<LayoutPane> = Vec::new();
        for p in &self.layout {
            if !out.contains(p) {
                out.push(*p);
            }
        }
        if self.layout.is_empty() {
            // Older settings: islands hugged the left/right edges.
            let (mut left, mut right) = (Vec::new(), Vec::new());
            let mut islands = vec![(LayoutPane::Sessions, self.sidebar_side), (LayoutPane::Files, self.sftp_side)];
            if self.files_outer {
                islands.reverse();
            }
            for (pane, side) in islands {
                match side {
                    IslandSide::Left => left.push(pane),
                    IslandSide::Right => right.insert(0, pane),
                }
            }
            out.extend(left);
            out.extend([LayoutPane::Terminal, LayoutPane::Editor]);
            out.extend(right);
        }
        for p in [LayoutPane::Sessions, LayoutPane::Terminal, LayoutPane::Editor, LayoutPane::Files] {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    /// Rule for `file_name`: exact lower-cased file name (e.g. `makefile`), then extension, then `*`.
    pub fn editor_rule_for(&self, file_name: &str) -> EditorRule {
        let lower = file_name.to_lowercase();
        let ext = lower.rsplit_once('.').map(|(_, e)| e.to_string());
        let find = |key: &str| self.editor_rules.iter().find(|r| r.ext == key).cloned();
        find(&lower)
            .or_else(|| ext.as_deref().and_then(find))
            .or_else(|| find("*"))
            .unwrap_or_default()
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeName::MonoIce,
            icon_pack: IconPack::Signal,
            font_size: 14.0,
            font_family: "OpenMono".to_string(),
            scrollback_lines: 10_000,
            agent_port: 7878,
            agent_enabled: true,
            agent_require_token: false,
            agent_token: Uuid::new_v4().simple().to_string(),
            agent_disabled_tools: Vec::new(),
            right_click_paste: true,
            copy_on_select: false,
            highlight_output: true,
            sidebar_visible: true,
            sidebar_width: 288.0,
            compact_toolbar: false,
            sftp_follow_terminal: true,
            collapsed_session_folders: Vec::new(),
            appearance_version: 7,
            editor_font_size: default_editor_font_size(),
            editor_line_numbers: true,
            editor_highlight_current_line: true,
            editor_show_minimap: true,
            editor_markdown_preview: true,
            editor_rules: default_editor_rules(),
            restore_tabs: true,
            cursor_style: CursorStyle::Bar,
            cursor_smooth: true,
            command_spacing: CommandSpacing::default(),
            suggest_commands: true,
            suggest_with_tab: true,
            sidebar_side: IslandSide::Left,
            ui_opacity: 1.0,
            backdrop_style: BackdropStyle::default(),
            custom_backdrop: CustomBackdrop::default(),
            backdrop_opacity: default_backdrop_opacity(),
            panel_opacity: default_panel_opacity(),
            terminal_opacity: default_terminal_opacity(),
            frosted_glass: true,
            dock_opacity: 1.0,
            dock_pos: None,
            dock_mode: DockMode::Rail,
            dock_scale: 1.0,
            top_bar_scale: 1.0,
            sftp_side: IslandSide::Right,
            files_outer: false,
            layout: Vec::new(),
            workspace: Vec::new(),
            workspace_active: 0,
            workspace_files: Vec::new(),
            workspace_remote_files: Vec::new(),
            workspace_active_file: None,
            workspace_tabs: Vec::new(),
            island_gap: 12.0,
            dim_unfocused: true,
            dim_strength: 0.25,
            workspace_tab_active: 0,
            keybindings: Default::default(),
            sftp_bookmarks: Default::default(),
            editor_positions: Default::default(),
            notify_long_commands: true,
            auto_reconnect: true,
            onboarded: false,
            tour_seen: 0,
            last_seen_version: String::new(),
            check_updates: true,
            explorer_density: ExplorerDensity::default(),
            explorer_font_size: default_explorer_font_size(),
            explorer_mono_names: false,
            ssh_telemetry: true,
        }
    }
}

impl AppSettings {
    pub fn load_default() -> Self {
        let Some(path) = settings_file_path() else {
            return Self::default();
        };
        if !path.exists() {
            return Self::default();
        }
        let mut settings: Self = load_lenient(&path, Self::default);
        if settings.appearance_version == 0 {
            if settings.theme == ThemeName::MobaGraphite {
                settings.theme = ThemeName::CupertinoDark;
            }
            if settings.icon_pack == IconPack::Win2kClassic {
                settings.icon_pack = IconPack::AppleCupertino;
            }
            settings.appearance_version = 2;
            let _ = settings.save_default();
        }
        if settings.appearance_version < 3 {
            // Signal identity: move users still on the previous house look.
            if matches!(
                settings.theme,
                ThemeName::CupertinoDark | ThemeName::MobaGraphite
            ) {
                settings.theme = ThemeName::MonoIce;
            }
            if matches!(
                settings.icon_pack,
                IconPack::AppleCupertino | IconPack::Win2kClassic
            ) {
                settings.icon_pack = IconPack::Signal;
            }
            settings.appearance_version = 3;
            let _ = settings.save_default();
        }
        if settings.appearance_version < 4 {
            // OpenMono is now the bundled default terminal face.
            if settings.font_family == "Cascadia Mono" || settings.font_family.is_empty() {
                settings.font_family = "OpenMono".to_string();
            }
            settings.appearance_version = 4;
            let _ = settings.save_default();
        }
        if settings.appearance_version < 6 {
            // Missing backdrop and tint fields already use the current defaults.
            // Keep explicit choices when upgrading older layouts.
            settings.panel_opacity = 1.0;
            settings.terminal_opacity = 1.0;
            settings.dock_opacity = 1.0;
            settings.appearance_version = 6;
            let _ = settings.save_default();
        }
        if settings.appearance_version < 7 {
            settings.frosted_glass = true;
            settings.appearance_version = 7;
            let _ = settings.save_default();
        }
        settings
    }

    pub fn save_default(&self) -> anyhow::Result<()> {
        let Some(path) = settings_file_path() else {
            anyhow::bail!("Could not resolve configuration directory");
        };
        self.save_to_path(&path)
    }

    /// Atomic write (temp file + rename) so a crash never leaves a half-written file.
    pub fn save_to_path(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = unique_temp_path(path);
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}

/// Saves settings on a background thread so the UI never waits for the disk. Bursts of
/// changes (mouse-wheel zoom, sliders) collapse into a single write of the latest state.
pub struct SettingsWriter {
    path: Option<PathBuf>,
    delay: std::time::Duration,
    tx: parking_lot::Mutex<Option<std::sync::mpsc::Sender<WriterMsg>>>,
    handle: parking_lot::Mutex<Option<std::thread::JoinHandle<()>>>,
}

enum WriterMsg {
    Save(Arc<AppSettings>),
    Flush(std::sync::mpsc::SyncSender<()>),
}

impl SettingsWriter {
    /// `path = None` uses the default settings file.
    pub fn new(path: Option<PathBuf>, delay: std::time::Duration) -> Self {
        Self {
            path,
            delay,
            tx: parking_lot::Mutex::new(None),
            handle: parking_lot::Mutex::new(None),
        }
    }

    /// Returns the writer thread's sender, spawning the thread lazily on first use.
    fn ensure_thread(&self) -> Option<std::sync::mpsc::Sender<WriterMsg>> {
        let mut guard = self.tx.lock();
        if let Some(tx) = guard.as_ref() {
            return Some(tx.clone());
        }
        let (tx, rx) = std::sync::mpsc::channel::<WriterMsg>();
        let path = self.path.clone();
        let delay = self.delay;
        match std::thread::Builder::new()
            .name("ams-settings-writer".into())
            .spawn(move || writer_loop(rx, path, delay))
        {
            Ok(handle) => {
                *self.handle.lock() = Some(handle);
                *guard = Some(tx.clone());
                Some(tx)
            }
            Err(_) => None,
        }
    }

    pub fn submit(&self, snapshot: Arc<AppSettings>) {
        if let Some(tx) = self.ensure_thread() {
            if tx.send(WriterMsg::Save(snapshot)).is_err() {
                // Writer thread is gone; the next submit starts a new one.
                *self.tx.lock() = None;
            }
        }
    }

    /// Blocks until any pending debounced write has hit the disk (bounded by a timeout).
    pub fn flush(&self) {
        if let Some(tx) = self.ensure_thread() {
            let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel::<()>(1);
            if tx.send(WriterMsg::Flush(ack_tx)).is_ok() {
                let _ = ack_rx.recv_timeout(std::time::Duration::from_secs(5));
            }
        }
    }
}

fn writer_loop(
    rx: std::sync::mpsc::Receiver<WriterMsg>,
    path: Option<PathBuf>,
    delay: std::time::Duration,
) {
    loop {
        let first = match rx.recv() {
            Ok(msg) => msg,
            Err(_) => break, // channel disconnected
        };
        let mut latest = match first {
            WriterMsg::Save(s) => Some(s),
            WriterMsg::Flush(ack) => {
                let _ = ack.send(());
                continue;
            }
        };
        // Debounce: keep replacing `latest` until `delay` of silence, or a flush forces a write.
        loop {
            match rx.recv_timeout(delay) {
                Ok(WriterMsg::Save(s)) => latest = Some(s),
                Ok(WriterMsg::Flush(ack)) => {
                    if let Some(s) = latest.take() {
                        let _ = write_snapshot(&s, &path);
                    }
                    let _ = ack.send(());
                    break;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(s) = latest.take() {
                        let _ = write_snapshot(&s, &path);
                    }
                    break;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some(s) = latest.take() {
                        let _ = write_snapshot(&s, &path);
                    }
                    return;
                }
            }
        }
    }
}

fn write_snapshot(s: &AppSettings, path: &Option<PathBuf>) -> anyhow::Result<()> {
    match path {
        Some(p) => s.save_to_path(p),
        None => s.save_default(),
    }
}

impl Drop for SettingsWriter {
    fn drop(&mut self) {
        // Disconnect the channel so the writer thread flushes any pending write and exits,
        // then join it so the settings are guaranteed durable before the writer goes away.
        *self.tx.lock() = None;
        if let Some(handle) = self.handle.lock().take() {
            let _ = handle.join();
        }
    }
}

/// Where settings and sessions live. `AMS_CONFIG_DIR` points a second instance (benchmarks,
/// live tests) at its own folder, so it never touches the user's.
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = config_dir_override() {
        return Some(dir);
    }
    ProjectDirs::from("com", "amstech", "ams-term").map(|d| d.config_dir().to_path_buf())
}

pub(crate) fn config_dir_override() -> Option<PathBuf> {
    std::env::var_os("AMS_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from)
}

/// Returns a unique sibling path in the same directory as `path`, so a later `rename` stays
/// atomic on the same volume. Includes the process id and a UUID so concurrent writers never
/// collide (the old fixed `.tmp` names could race each other).
pub fn unique_temp_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp_name = format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        Uuid::new_v4().simple()
    );
    path.with_file_name(tmp_name)
}

pub fn sessions_file_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("sessions.toml"))
}

pub fn settings_file_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("settings.toml"))
}

pub fn known_hosts_file_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("known_hosts.toml"))
}

pub fn snippets_file_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("snippets.toml"))
}

pub fn short_id() -> String {
    Uuid::new_v4().simple().to_string()[..10].to_string()
}

pub fn expand_tilde(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = home_dir()
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    trimmed.to_string()
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// Imports non-wildcard Host blocks from `~/.ssh/config`.
pub fn import_ssh_config() -> anyhow::Result<Vec<SavedSession>> {
    let Some(home) = home_dir() else {
        return Ok(Vec::new());
    };
    let path = home.join(".ssh").join("config");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = std::fs::read_to_string(&path)?;
    Ok(import_ssh_config_from_str(&content))
}

pub fn import_ssh_config_from_str(content: &str) -> Vec<SavedSession> {
    #[derive(Default)]
    struct Block {
        aliases: Vec<String>,
        hostname: Option<String>,
        user: Option<String>,
        port: Option<u16>,
        identity_file: Option<String>,
    }

    let mut blocks: Vec<Block> = Vec::new();
    let mut current: Option<Block> = None;

    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (key, val) = if let Some((k, v)) = line.split_once('=') {
            (k.trim(), v.trim())
        } else {
            let mut parts = line.splitn(2, char::is_whitespace);
            let k = parts.next().unwrap_or("").trim();
            let v = parts.next().unwrap_or("").trim();
            (k, v)
        };
        if key.is_empty() || val.is_empty() {
            continue;
        }

        match key.to_ascii_lowercase().as_str() {
            "host" => {
                if let Some(prev) = current.take() {
                    blocks.push(prev);
                }
                let aliases = val
                    .split_whitespace()
                    .map(|s| s.trim_matches('"').to_string())
                    .collect();
                current = Some(Block {
                    aliases,
                    ..Default::default()
                });
            }
            "hostname" => {
                if let Some(b) = current.as_mut() {
                    b.hostname = Some(val.trim_matches('"').to_string());
                }
            }
            "user" => {
                if let Some(b) = current.as_mut() {
                    b.user = Some(val.trim_matches('"').to_string());
                }
            }
            "port" => {
                if let Some(b) = current.as_mut()
                    && let Ok(p) = val.parse::<u16>()
                {
                    b.port = Some(p);
                }
            }
            "identityfile" => {
                if let Some(b) = current.as_mut() && b.identity_file.is_none() {
                    b.identity_file = Some(expand_tilde(val));
                }
            }
            _ => {}
        }
    }
    if let Some(prev) = current {
        blocks.push(prev);
    }

    let default_user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "root".to_string());

    let mut out = Vec::new();
    for b in blocks {
        for alias in &b.aliases {
            if alias.contains('*') || alias.contains('?') || alias.starts_with('!') {
                continue;
            }
            let host = b.hostname.clone().unwrap_or_else(|| alias.clone());
            let port = b.port.unwrap_or(22);
            let username = b.user.clone().unwrap_or_else(|| default_user.clone());
            let mut s = SavedSession::new_ssh(alias.clone(), host, port, username);
            s.folder = "SSH Config".to_string();
            if let Some(ref key) = b.identity_file {
                s.auth_method = AuthMethod::KeyFile;
                s.key_path = Some(key.clone());
            }
            out.push(s);
        }
    }
    out
}

/// Thin wrapper over Windows Credential Manager via `keyring`.
pub struct CredentialVault;

impl CredentialVault {
    const SERVICE: &'static str = "ams-term";

    pub fn store_secret(key: &str, secret: &str) -> anyhow::Result<()> {
        let entry = keyring::Entry::new(Self::SERVICE, key)?;
        entry.set_password(secret)?;
        Ok(())
    }

    pub fn get_secret(key: &str) -> Option<String> {
        let entry = keyring::Entry::new(Self::SERVICE, key).ok()?;
        entry.get_password().ok()
    }

    pub fn delete_secret(key: &str) -> anyhow::Result<()> {
        let entry = keyring::Entry::new(Self::SERVICE, key)?;
        match entry.delete_credential() {
            // Deleting a secret that doesn't exist is a success, not an error.
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_from_another_version_keep_what_fits() {
        // A theme this version doesn't know must not cost the font, backdrop or opacity.
        let text = r#"
theme = "SomeFutureTheme"
font_size = 17.0
backdrop_opacity = 0.4
frosted_glass = false
"#;
        let (s, lossy) = parse_lenient(text, AppSettings::default()).unwrap();
        assert!(lossy);
        assert_eq!(s.font_size, 17.0);
        assert_eq!(s.backdrop_opacity, 0.4);
        assert!(!s.frosted_glass);
        assert_eq!(s.theme, AppSettings::default().theme);
    }

    #[test]
    fn a_sessions_file_without_folders_still_loads() {
        let old = "[[sessions]]\nid = \"a\"\nname = \"db\"\nfolder = \"Prod\"\n";
        let (store, lossy) = parse_lenient(old, SessionStore::default()).unwrap();
        assert!(!lossy && store.folders.is_empty() && store.sessions.len() == 1);
    }

    #[test]
    fn one_bad_saved_session_does_not_lose_the_others() {
        let text = r#"
[[sessions]]
id = "a"
name = "good"
protocol = "ssh"
host = "10.0.0.5"
port = 22
username = "dev"
created_at = "2026-12-16T21:34:00Z"

[[sessions]]
id = "b"
name = "bad"
protocol = "carrier-pigeon"
host = "x"
port = 22
username = "dev"
created_at = "2026-12-16T21:34:00Z"
"#;
        let (store, lossy) = parse_lenient(text, SessionStore::default()).unwrap();
        assert!(lossy);
        assert_eq!(store.sessions.len(), 1);
        assert_eq!(store.sessions[0].name, "good");
    }

    #[test]
    fn readable_files_parse_strictly() {
        let text = toml::to_string_pretty(&AppSettings::default()).unwrap();
        let (_, lossy) = parse_lenient(&text, AppSettings::default()).unwrap();
        assert!(!lossy);
        assert!(parse_lenient::<AppSettings>("not = [toml", AppSettings::default()).is_none());
    }

    /// `AMS_CHECK_CONFIG=<config dir> cargo test -p ams-core current_config_reads_without_loss`
    #[test]
    fn current_config_reads_without_loss() {
        let Ok(dir) = std::env::var("AMS_CHECK_CONFIG") else { return };
        let dir = std::path::Path::new(&dir);
        let st = std::fs::read_to_string(dir.join("settings.toml")).unwrap();
        assert!(!parse_lenient(&st, AppSettings::default()).unwrap().1, "settings.toml");
        let se = std::fs::read_to_string(dir.join("sessions.toml")).unwrap();
        assert!(!parse_lenient(&se, SessionStore::default()).unwrap().1, "sessions.toml");
    }

    #[test]
    fn workspace_round_trips_through_toml() {
        let mut s = AppSettings::default();
        s.workspace = vec![
            WorkspaceEntry::Local { shell: "pwsh".into(), cwd: None },
            WorkspaceEntry::Ssh { saved_id: "abc".into(), cwd: None },
        ];
        s.workspace_active = 1;
        s.workspace_files = vec!["C:/a.txt".into()];
        let text = toml::to_string_pretty(&s).expect("serialize");
        let back: AppSettings = toml::from_str(&text).expect("parse");
        assert_eq!(back.workspace, s.workspace);
        assert_eq!(back.workspace_active, 1);
        assert!(back.restore_tabs);
    }

    #[test]
    fn settings_writer_coalesces_bursts_into_latest_state() {
        let dir = std::env::temp_dir().join(format!("ams-writer-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.toml");
        let w = SettingsWriter::new(Some(path.clone()), std::time::Duration::from_millis(40));
        for size in 10..30u32 {
            let mut s = AppSettings::default();
            s.font_size = size as f32;
            w.submit(Arc::new(s));
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !path.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        let text = std::fs::read_to_string(&path).expect("settings written");
        assert!(text.contains("font_size = 29"), "latest state wins: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_writer_flush_writes_pending_state_immediately() {
        let dir = std::env::temp_dir().join(format!("ams-flush-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.toml");
        // A very long debounce: without flush the file would not exist yet.
        let w = SettingsWriter::new(Some(path.clone()), std::time::Duration::from_secs(10));
        let mut s = AppSettings::default();
        s.font_size = 42.0;
        w.submit(Arc::new(s));
        w.flush();
        let text = std::fs::read_to_string(&path).expect("settings written after flush");
        assert!(text.contains("font_size = 42.0"), "flush persisted state: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_ssh_config_and_skips_wildcards() {
        let sample = r#"
Host *
    ServerAliveInterval 60

Host prod-api
    HostName 10.0.1.25
    User ubuntu
    Port 2222
    IdentityFile ~/.ssh/id_ed25519

Host staging
    HostName staging.example.com
    User deploy
"#;
        let parsed = import_ssh_config_from_str(sample);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "prod-api");
        assert_eq!(parsed[0].host, "10.0.1.25");
        assert_eq!(parsed[0].port, 2222);
        assert_eq!(parsed[0].username, "ubuntu");
        assert_eq!(parsed[0].auth_method, AuthMethod::KeyFile);
        assert_eq!(parsed[1].name, "staging");
        assert_eq!(parsed[1].port, 22);
    }

    #[test]
    fn session_store_toml_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ams_core_test_{}", Uuid::new_v4().simple()));
        let path = dir.join("sessions.toml");
        let mut store = SessionStore::default();
        store.upsert(SavedSession::new_ssh("Box", "192.168.1.10", 22, "admin"));
        store.save_to_path(&path).unwrap();

        let loaded = SessionStore::load_from_path(&path).unwrap();
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].host, "192.168.1.10");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn app_settings_defaults_sftp_follow_terminal_to_true() {
        let legacy_toml = r#"
font_size = 13.0
"#;
        let parsed: AppSettings = toml::from_str(legacy_toml).unwrap();
        assert!(parsed.sftp_follow_terminal);
        assert!(AppSettings::default().sftp_follow_terminal);
    }

    #[test]
    fn default_appearance_is_mono_ice_with_signal_icons() {
        let defaults = AppSettings::default();
        assert_eq!(defaults.theme, ThemeName::MonoIce);
        assert_eq!(defaults.icon_pack, IconPack::Signal);
        assert_eq!(defaults.appearance_version, 7);
    }

    #[test]
    fn whoever_comes_from_an_older_version_still_gets_the_tour() {
        let legacy_toml = "onboarded = true\nlast_seen_version = \"0.7.0\"\n";
        let parsed: AppSettings = toml::from_str(legacy_toml).unwrap();
        assert!(parsed.onboarded);
        assert_eq!(parsed.tour_seen, 0);
    }

    #[test]
    fn bars_keep_their_size_when_the_file_does_not_say() {
        let legacy_toml = "dock_mode = \"rail\"\nisland_gap = 8.0\n";
        let parsed: AppSettings = toml::from_str(legacy_toml).unwrap();
        assert_eq!((parsed.dock_scale, parsed.top_bar_scale), (1.0, 1.0));
        assert!(parsed.suggest_commands && parsed.suggest_with_tab);
        assert_eq!(parsed.island_gap, 8.0);
    }

    #[test]
    fn explorer_and_telemetry_defaults_survive_legacy_toml() {
        let legacy_toml = r#"
font_size = 13.0
"#;
        let parsed: AppSettings = toml::from_str(legacy_toml).unwrap();
        assert_eq!(parsed.explorer_density, ExplorerDensity::Compact);
        assert_eq!(ExplorerDensity::Compact.row_height(), 26.0);
        assert_eq!(ExplorerDensity::Comfortable.row_height(), 31.0);
        assert!((parsed.explorer_font_size - 12.5).abs() < f32::EPSILON);
        assert!(!parsed.explorer_mono_names);
        assert!(parsed.ssh_telemetry);
        assert!(parsed.highlight_output);
        assert!(parsed.collapsed_session_folders.is_empty());
        assert!(parsed.agent_disabled_tools.is_empty());
        assert_eq!(parsed.command_spacing, CommandSpacing::AroundCommands);

        let mut custom = AppSettings::default();
        custom.explorer_density = ExplorerDensity::Comfortable;
        custom.explorer_font_size = 14.0;
        custom.explorer_mono_names = true;
        custom.ssh_telemetry = false;
        custom.highlight_output = false;
        custom.collapsed_session_folders = vec![String::new(), "Prod/West".into()];
        let encoded = toml::to_string_pretty(&custom).unwrap();
        let decoded: AppSettings = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.explorer_density, ExplorerDensity::Comfortable);
        assert!((decoded.explorer_font_size - 14.0).abs() < f32::EPSILON);
        assert!(decoded.explorer_mono_names);
        assert!(!decoded.ssh_telemetry);
        assert!(!decoded.highlight_output);
        assert_eq!(decoded.collapsed_session_folders, ["", "Prod/West"]);

        let saved_toml = r#"
id = "s1"
name = "legacy"
host = "10.0.0.1"
"#;
        let saved: SavedSession = toml::from_str(saved_toml).unwrap();
        assert!(saved.jump_host.is_none());
        assert!(!saved.agent_forwarding);
        assert!(!saved.x11_forwarding);
        let enabled = SavedSession { x11_forwarding: true, ..saved };
        assert!(toml::from_str::<SavedSession>(&toml::to_string(&enabled).unwrap()).unwrap().x11_forwarding);
    }

    #[test]
    fn layered_opacity_and_editor_defaults_survive_legacy_toml() {
        let legacy = "font_size = 13.0\n";
        let parsed: AppSettings = toml::from_str(legacy).unwrap();
        for settings in [&AppSettings::default(), &parsed] {
            assert_eq!(settings.backdrop_style, BackdropStyle::Custom);
            assert!((settings.backdrop_opacity - 0.90).abs() < f32::EPSILON);
            assert!(settings.frosted_glass);
        }
        assert!((parsed.panel_opacity - 1.0).abs() < f32::EPSILON);
        assert!((parsed.terminal_opacity - 1.0).abs() < f32::EPSILON);
        assert!(parsed.editor_highlight_current_line);
        assert!(parsed.editor_show_minimap);
        assert!(parsed.editor_markdown_preview);

        let mut custom = AppSettings::default();
        custom.backdrop_style = BackdropStyle::Nebula;
        custom.backdrop_opacity = 0.65;
        custom.panel_opacity = 0.88;
        custom.terminal_opacity = 0.95;
        custom.editor_highlight_current_line = false;
        custom.editor_show_minimap = false;
        let encoded = toml::to_string_pretty(&custom).unwrap();
        let decoded: AppSettings = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.backdrop_style, BackdropStyle::Nebula);
        assert!((decoded.backdrop_opacity - 0.65).abs() < f32::EPSILON);
        assert!((decoded.panel_opacity - 0.88).abs() < f32::EPSILON);
        assert!((decoded.terminal_opacity - 0.95).abs() < f32::EPSILON);
        assert!(!decoded.editor_highlight_current_line);
        assert!(!decoded.editor_show_minimap);
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn default_order_matches_the_old_edge_islands() {
        let s = AppSettings::default();
        assert_eq!(
            s.pane_order(),
            vec![LayoutPane::Sessions, LayoutPane::Terminal, LayoutPane::Editor, LayoutPane::Files]
        );
        let s = AppSettings { sidebar_side: IslandSide::Right, sftp_side: IslandSide::Right, ..Default::default() };
        // Sessions inner, files outermost on the right (files_outer is false → sessions outer).
        assert_eq!(s.pane_order()[0], LayoutPane::Terminal);
    }

    #[test]
    fn saved_order_is_repaired() {
        let s = AppSettings { layout: vec![LayoutPane::Files, LayoutPane::Files, LayoutPane::Terminal], ..Default::default() };
        let o = s.pane_order();
        assert_eq!(o.len(), 4);
        assert_eq!(o[0], LayoutPane::Files);
        assert_eq!(o[1], LayoutPane::Terminal);
    }
}

#[derive(Serialize, Deserialize)]
struct SessionsFile {
    format: String,
    version: u32,
    sessions: Vec<SavedSession>,
}

const SESSIONS_FORMAT: &str = "ams-term-sessions";

/// Serialises saved sessions for backup / moving to another machine. Passwords live in the
/// credential vault and are never part of the file; key *paths* are.
pub fn export_sessions_json(sessions: &[SavedSession]) -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(&SessionsFile {
        format: SESSIONS_FORMAT.to_string(),
        version: 1,
        sessions: sessions.to_vec(),
    })?)
}

/// Reads a file produced by [`export_sessions_json`] (or a bare JSON array of sessions). Every
/// entry gets a fresh id so it can never overwrite an existing session.
pub fn import_sessions_json(text: &str) -> anyhow::Result<Vec<SavedSession>> {
    let text = text.trim_start_matches('\u{feff}');
    let mut sessions: Vec<SavedSession> = match serde_json::from_str::<SessionsFile>(text) {
        Ok(f) if f.format == SESSIONS_FORMAT => f.sessions,
        Ok(_) => anyhow::bail!("This file is not an AMS Term sessions export"),
        Err(_) => serde_json::from_str(text)
            .map_err(|e| anyhow::anyhow!("This file is not an AMS Term sessions export ({e})"))?,
    };
    for s in &mut sessions {
        s.id = uuid::Uuid::new_v4().to_string();
        // Trust in a remote host's access to the local display is machine-specific.
        s.x11_forwarding = false;
    }
    Ok(sessions)
}

#[cfg(test)]
mod sessions_file_tests {
    use super::*;

    fn sample(name: &str, host: &str) -> SavedSession {
        let mut s = import_ssh_config_from_str(&format!("Host {name}\n  HostName {host}\n  User root\n"))
            .pop()
            .unwrap();
        s.favorite = true;
        s
    }

    #[test]
    fn export_then_import_round_trips_with_fresh_ids() {
        let mut a = sample("alpha", "10.0.0.1");
        a.x11_forwarding = true;
        let b = sample("beta", "10.0.0.2");
        let json = export_sessions_json(&[a.clone(), b.clone()]).unwrap();
        assert!(json.contains("ams-term-sessions"));
        let back = import_sessions_json(&json).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].host, "10.0.0.1");
        assert!(back[0].favorite);
        assert!(!back[0].x11_forwarding);
        assert_ne!(back[0].id, a.id, "imported entries must not reuse ids");
    }

    #[test]
    fn foreign_files_are_rejected_with_a_clear_message() {
        let e = import_sessions_json("{\"format\":\"something-else\",\"version\":1,\"sessions\":[]}").unwrap_err();
        assert!(e.to_string().contains("not an AMS Term sessions export"));
        assert!(import_sessions_json("hello").is_err());
        // A bare array is accepted too.
        let arr = serde_json::to_string(&[sample("g", "1.1.1.1")]).unwrap();
        assert_eq!(import_sessions_json(&arr).unwrap().len(), 1);
    }

    #[test]
    fn custom_backdrop_round_trips_and_defaults_for_old_settings() {
        let mut s = AppSettings::default();
        s.backdrop_style = BackdropStyle::Custom;
        s.custom_backdrop = CustomBackdrop::presets().pop().unwrap().1;
        let json = serde_json::to_string(&s).unwrap();
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.backdrop_style, BackdropStyle::Custom);
        assert_eq!(back.custom_backdrop, s.custom_backdrop);
        let old: AppSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.custom_backdrop, CustomBackdrop::default());
        assert!(CustomBackdrop::presets().iter().all(|(_, p)| p.blobs.len() <= CustomBackdrop::MAX_BLOBS));
    }

    #[test]
    fn saved_tab_layout_round_trips_and_old_settings_still_load() {
        let tab = SavedTab {
            panes: vec![
                WorkspaceEntry::Local { shell: "pwsh".into(), cwd: Some(r"C:\src".into()) },
                WorkspaceEntry::Ssh { saved_id: "abc".into(), cwd: None },
            ],
            layout: SavedTile::Split {
                vertical: false,
                ratio: 0.2,
                first: Box::new(SavedTile::Sessions),
                second: Box::new(SavedTile::Split {
                    vertical: true,
                    ratio: 0.6,
                    first: Box::new(SavedTile::Pane { idx: 0 }),
                    second: Box::new(SavedTile::Pane { idx: 1 }),
                }),
            },
            panels: None,
            hidden: Vec::new(),
        };
        let json = serde_json::to_string(&tab).unwrap();
        assert_eq!(serde_json::from_str::<SavedTab>(&json).unwrap(), tab);
        assert!(!json.contains("panels") && !json.contains("hidden"), "a tab without hidden panels saves as before");
        let with_hidden = SavedTab {
            panels: Some(SavedTile::Split { vertical: false, ratio: 0.7, first: Box::new(tab.layout.clone()), second: Box::new(SavedTile::Editor) }),
            hidden: vec![SavedTile::Editor, SavedTile::Files],
            ..tab.clone()
        };
        let mut settings = AppSettings::default();
        settings.workspace_tabs = vec![with_hidden.clone()];
        let toml_text = toml::to_string_pretty(&settings).unwrap();
        assert_eq!(toml::from_str::<AppSettings>(&toml_text).unwrap().workspace_tabs, vec![with_hidden]);
        // What version 0.6.4 wrote still loads, without the new fields.
        let old_tab = r#"
            [[workspace_tabs]]
            panes = [{ kind = "local", shell = "pwsh" }]
            [workspace_tabs.layout]
            t = "pane"
            idx = 0
        "#;
        let parsed: AppSettings = toml::from_str(old_tab).unwrap();
        assert!(parsed.workspace_tabs[0].panels.is_none() && parsed.workspace_tabs[0].hidden.is_empty());
        let old: AppSettings = serde_json::from_str(r#"{"workspace_active": 1}"#).unwrap();
        assert!(old.workspace_tabs.is_empty());
    }

    #[test]
    fn terminal_folders_and_open_files_load_in_every_version() {
        let mut settings = AppSettings::default();
        settings.workspace_tabs = vec![SavedTab {
            panes: vec![
                WorkspaceEntry::Local { shell: "wsl:Ubuntu".into(), cwd: Some("~/src".into()) },
                WorkspaceEntry::Ssh { saved_id: "abc".into(), cwd: Some("/var/log".into()) },
            ],
            layout: SavedTile::Pane { idx: 0 },
            panels: None,
            hidden: Vec::new(),
        }];
        settings.workspace_remote_files = vec![SavedFile { saved_id: "abc".into(), path: "/etc/hosts".into() }];
        settings.workspace_active_file = Some(SavedFile { saved_id: String::new(), path: r"C:\a.txt".into() });
        let text = toml::to_string_pretty(&settings).unwrap();
        let back: AppSettings = toml::from_str(&text).unwrap();
        assert_eq!(back.workspace_tabs, settings.workspace_tabs);
        assert_eq!(back.workspace_remote_files, settings.workspace_remote_files);
        assert_eq!(back.workspace_active_file, settings.workspace_active_file);

        // Version 0.6.4's shape of a tab entry still reads what this version writes.
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "lowercase")]
        #[allow(dead_code)]
        enum OldEntry {
            Local { shell: String },
            Ssh { saved_id: String },
        }
        #[derive(Deserialize)]
        struct OldTab {
            panes: Vec<OldEntry>,
        }
        #[derive(Deserialize)]
        struct Old {
            workspace_tabs: Vec<OldTab>,
        }
        let old: Old = toml::from_str(&text).unwrap();
        assert_eq!(old.workspace_tabs[0].panes.len(), 2);
        // And what it wrote loads here, without folders.
        let parsed: AppSettings = toml::from_str("workspace = [{ kind = \"local\", shell = \"pwsh\" }]").unwrap();
        assert_eq!(parsed.workspace, vec![WorkspaceEntry::Local { shell: "pwsh".into(), cwd: None }]);
        assert!(parsed.workspace_remote_files.is_empty() && parsed.workspace_active_file.is_none());
    }
}
