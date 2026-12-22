use ams_core::{
    AgentPermissionMode, AuthMethod, ExplorerDensity, IconPack, SavedProtocol, SavedSession,
    SavedSnippet, SessionId, SftpEntry, SnippetParam, ThemeName,
};

use crate::split_pane::{LayoutPreset, PaneId, SplitDir};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarTab {
    #[default]
    Sessions,
    Sftp,
    Snippets,
    Tunnels,
    AiHub,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WizardProtocol {
    #[default]
    Ssh,
    LocalShell,
    Wsl,
}

/// Work on remote files and folders; the whole tree is handled for folders.
#[derive(Debug, Clone)]
pub enum SftpOp {
    NewFile { path: String },
    /// Move entries into a folder (rename on the server).
    Move { items: Vec<String>, to_dir: String },
    /// Copy entries into a folder (a copy of a name already there gets " copy" added).
    Copy { items: Vec<(String, bool)>, to_dir: String },
    Delete { items: Vec<(String, bool)> },
    Chmod { path: String, mode: u32, recursive: bool, is_dir: bool },
    /// Download into a folder the user picks: (remote path, file name, is_dir).
    Download { items: Vec<(String, String, bool)> },
    /// Pick local files (or a folder) and upload them to `remote_dir`.
    Upload { remote_dir: String, folder: bool },
    /// Download to a temp folder, open with the default app and upload again on save.
    OpenLocal { path: String, name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RemoteSearchMode {
    #[default]
    Content,
    Files,
}

#[derive(Debug, Clone)]
pub struct RemoteSearchHit {
    pub path: String,
    pub rel_path: String,
    pub line: Option<usize>,
    pub preview: String,
}

#[derive(Debug, Default)]
pub struct RemoteSearchState {
    pub open: bool,
    pub query: String,
    pub mode: RemoteSearchMode,
    pub searching: bool,
    pub error: Option<String>,
    pub results: Vec<RemoteSearchHit>,
    pub request_id: u64,
    pub focus_input: bool,
}

#[derive(Debug, Default)]
pub struct SftpBrowserState {
    pub bound_session_id: Option<SessionId>,
    pub current_path: String,
    pub path_input: String,
    pub home_dir: Option<String>,
    pub last_followed_cwd: Option<String>,
    pub pending_follow_path: Option<String>,
    pub last_follow_at: Option<std::time::Instant>,
    pub filter: String,
    pub entries: Vec<SftpEntry>,
    pub loading: bool,
    pub error: Option<String>,
    pub pending_delete: Option<(String, bool)>,
    /// Explicit multi-select mode (checkboxes visible); off by default until toggled or selected.
    pub select_mode: bool,
    /// Ctrl/Shift-click selection of several entries (full remote paths).
    pub selected: std::collections::HashSet<String>,
    /// Where Shift-click ranges start from.
    pub sel_anchor: Option<String>,
    /// Row currently focused for keyboard navigation (entry name).
    pub focused_entry: Option<String>,
    /// True when the Files browser owns keyboard focus (arrow keys, Enter, F2, Delete, Ctrl+C/V).
    pub has_focus: bool,
    /// Scroll the file list to keep `focused_entry` visible on the next frame.
    pub scroll_to_focused: bool,
    /// Remote `grep` / `find` search panel state.
    pub remote_search: RemoteSearchState,
    /// Several entries waiting for delete confirmation: (path, is_dir).
    pub pending_delete_many: Option<Vec<(String, bool)>>,
    /// Items dropped onto a folder, waiting for the move to be confirmed: (items, folder).
    pub pending_move: Option<(Vec<String>, String)>,
    /// Entry being renamed: (full path, new name being typed).
    pub renaming: Option<(String, String)>,
    pub sort: crate::sftp_view::SortKey,
    pub sort_desc: bool,
    pub hide_hidden: bool,
    pub history: crate::sftp_view::PathHistory,
    /// Cut / copied entries waiting to be pasted: ((path, is_dir), is_cut).
    pub clipboard: Option<(Vec<(String, bool)>, bool)>,
    /// New file / folder being named: (is_folder, name).
    pub new_entry: Option<(bool, String)>,
    /// Permissions dialog: (entry, mode bits being edited, recursive).
    pub chmod: Option<(SftpEntry, u32, bool)>,
    /// Properties dialog.
    pub props: Option<SftpEntry>,
    /// Drag-selecting rows: the selection that existed when the drag began, and the row it began on.
    pub sweep: Option<(std::collections::HashSet<String>, String)>,
}

#[derive(Clone)]
pub struct SessionEditorState {
    pub is_new: bool,
    pub retry_session: Option<SessionId>,
    pub id: String,
    pub wizard_proto: WizardProtocol,
    pub name: String,
    pub folder: String,
    pub favorite: bool,
    pub color: u8,
    pub host: String,
    pub port_str: String,
    pub username: String,
    pub auth_method: AuthMethod,
    pub password: String,
    pub key_path: String,
    pub jump_host: String,
    pub agent_forwarding: bool,
    pub x11_forwarding: bool,
    pub shell: String,
    pub wsl_distro: String,
    pub cwd: String,
    pub startup_command: String,
    pub error: Option<String>,
    /// Result of the last "Test connection": `(ok, message)`.
    pub test_result: Option<(bool, String)>,
    pub testing: bool,
    /// Private keys found in `~/.ssh`, scanned lazily once per editor open so the
    /// filesystem isn't read on every frame. `None` = not scanned yet.
    pub discovered_ssh_keys: Option<Vec<(String, String)>>,
    /// The key field is shown whatever the sign-in method, because there is a key.
    pub key_in_use: bool,
    /// The folder is being typed instead of chosen.
    pub new_folder: bool,
    pub show_more: bool,
    /// Put the cursor in this field on the next frame.
    pub focus_host: bool,
    pub focus_folder: bool,
}

impl std::fmt::Debug for SessionEditorState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let password: &str = if self.password.is_empty() {
            ""
        } else {
            "[REDACTED]"
        };
        f.debug_struct("SessionEditorState")
            .field("is_new", &self.is_new)
            .field("id", &self.id)
            .field("wizard_proto", &self.wizard_proto)
            .field("name", &self.name)
            .field("folder", &self.folder)
            .field("favorite", &self.favorite)
            .field("color", &self.color)
            .field("host", &self.host)
            .field("port_str", &self.port_str)
            .field("username", &self.username)
            .field("auth_method", &self.auth_method)
            .field("password", &password)
            .field("key_path", &self.key_path)
            .field("jump_host", &self.jump_host)
            .field("agent_forwarding", &self.agent_forwarding)
            .field("x11_forwarding", &self.x11_forwarding)
            .field("shell", &self.shell)
            .field("wsl_distro", &self.wsl_distro)
            .field("cwd", &self.cwd)
            .field("startup_command", &self.startup_command)
            .field("error", &self.error)
            .field("test_result", &self.test_result)
            .field("testing", &self.testing)
            .field("discovered_ssh_keys", &self.discovered_ssh_keys)
            .finish()
    }
}

impl SessionEditorState {
    pub fn new_ssh() -> Self {
        Self {
            is_new: true,
            retry_session: None,
            id: ams_core::storage::short_id(),
            wizard_proto: WizardProtocol::Ssh,
            name: String::new(),
            folder: String::new(),
            favorite: false,
            color: 0,
            host: String::new(),
            port_str: "22".to_string(),
            username: "root".to_string(),
            auth_method: AuthMethod::Auto,
            password: String::new(),
            key_path: String::new(),
            jump_host: String::new(),
            agent_forwarding: false,
            x11_forwarding: false,
            shell: "powershell".to_string(),
            wsl_distro: "default".to_string(),
            cwd: String::new(),
            startup_command: String::new(),
            error: None,
            test_result: None,
            testing: false,
            discovered_ssh_keys: None,
            key_in_use: false,
            new_folder: false,
            show_more: false,
            focus_host: true,
            focus_folder: false,
        }
    }

    pub fn from_saved(s: &SavedSession) -> Self {
        let sh = s.shell.clone().unwrap_or_else(|| "powershell".to_string());
        let (wizard_proto, wsl_distro) = if s.protocol == SavedProtocol::Ssh {
            (WizardProtocol::Ssh, "default".to_string())
        } else if let Some(d) = sh.strip_prefix("wsl:") {
            (WizardProtocol::Wsl, d.to_string())
        } else if sh == "wsl" {
            (WizardProtocol::Wsl, "default".to_string())
        } else {
            (WizardProtocol::LocalShell, "default".to_string())
        };

        Self {
            is_new: false,
            retry_session: None,
            id: s.id.clone(),
            wizard_proto,
            name: s.name.clone(),
            folder: s.folder.clone(),
            favorite: s.favorite,
            color: s.color,
            host: s.host.clone(),
            port_str: if s.port == 0 {
                "22".to_string()
            } else {
                s.port.to_string()
            },
            username: s.username.clone(),
            auth_method: s.auth_method,
            password: ams_core::CredentialVault::get_secret(&s.id).unwrap_or_default(),
            key_path: s.key_path.clone().unwrap_or_default(),
            jump_host: s.jump_host.clone().unwrap_or_default(),
            agent_forwarding: s.agent_forwarding,
            x11_forwarding: s.x11_forwarding,
            shell: sh,
            wsl_distro,
            cwd: s.cwd.clone().unwrap_or_default(),
            startup_command: s.startup_command.clone().unwrap_or_default(),
            error: None,
            test_result: None,
            testing: false,
            discovered_ssh_keys: None,
            key_in_use: !s.key_path.as_deref().unwrap_or_default().trim().is_empty(),
            new_folder: false,
            show_more: false,
            focus_host: false,
            focus_folder: false,
        }
    }

    /// Spreads what was pasted in the host field (`ssh user@host -p 2222`, `user@host:22`) over
    /// the host, username and port.
    pub fn split_host(&mut self) {
        if self.wizard_proto != WizardProtocol::Ssh {
            return;
        }
        if let Some((user, host, port)) = split_host_spec(&self.host) {
            self.host = host;
            if let Some(u) = user {
                self.username = u;
            }
            if let Some(p) = port {
                self.port_str = p.to_string();
            }
        }
    }

    /// What is set under "More options", for its closed row.
    pub fn more_summary(&self) -> String {
        let ssh = self.wizard_proto == WizardProtocol::Ssh;
        let mut set = Vec::new();
        if !self.startup_command.trim().is_empty() {
            set.push(format!("runs {}", self.startup_command.trim()));
        }
        if ssh && !self.jump_host.trim().is_empty() {
            set.push(format!("through {}", self.jump_host.trim()));
        }
        if ssh && self.agent_forwarding {
            set.push("agent".to_string());
        }
        if ssh && self.x11_forwarding {
            set.push("X11".to_string());
        }
        set.join("  ·  ")
    }
}

/// `None` when it is a plain host, or something it can't take apart without losing part of it.
fn split_host_spec(text: &str) -> Option<(Option<String>, String, Option<u16>)> {
    let text = text.trim();
    let text = text.strip_prefix("ssh://").map(|t| t.trim_end_matches('/')).unwrap_or(text);
    let mut words = text.split_whitespace().peekable();
    let command = words.next_if_eq(&"ssh").is_some();
    let (mut user, mut port, mut target) = (None, None, None);
    while let Some(w) = words.next() {
        match w {
            "-p" if command => port = Some(words.next()?.parse().ok()?),
            "-l" if command => user = Some(words.next()?.to_string()),
            _ if w.starts_with('-') || target.is_some() => return None,
            _ => target = Some(w),
        }
    }
    let mut host = target?;
    if let Some((u, h)) = host.rsplit_once('@') {
        user = Some(u.to_string()).filter(|u| !u.is_empty()).or(user);
        host = h;
    }
    // An IPv6 address has colons of its own: with a port it comes in brackets.
    if let Some((h, p)) = host.strip_prefix('[').and_then(|h| h.split_once(']')) {
        host = h;
        if let Some(p) = p.strip_prefix(':') {
            port = Some(p.parse().ok()?);
        } else if !p.is_empty() {
            return None;
        }
    } else if let Some((h, p)) = host.split_once(':')
        && !p.contains(':')
    {
        host = h;
        port = Some(p.parse().ok()?);
    }
    if host.is_empty() || (user.is_none() && port.is_none() && host == text) {
        return None;
    }
    Some((user, host.to_string(), port))
}

#[derive(Debug, Clone)]
pub struct SnippetPromptState {
    pub title: String,
    pub template: String,
    pub send_enter: bool,
    pub broadcast: bool,
    pub params: Vec<SnippetParam>,
    pub values: std::collections::BTreeMap<String, String>,
    pub focus_first: bool,
}

pub struct PendingHostKey {
    pub prompt: ams_ssh::HostKeyPrompt,
    pub reply: tokio::sync::oneshot::Sender<bool>,
}

#[derive(Debug, Clone)]
pub struct SnippetEditorState {
    pub is_new: bool,
    pub id: String,
    pub name: String,
    pub category: String,
    pub command: String,
    pub send_enter: bool,
    pub description: String,
    pub error: Option<String>,
}

impl SnippetEditorState {
    pub fn new_empty() -> Self {
        Self {
            is_new: true,
            id: ams_core::storage::short_id(),
            name: String::new(),
            category: "Custom".to_string(),
            command: String::new(),
            send_enter: true,
            description: String::new(),
            error: None,
        }
    }

    pub fn from_saved(s: &SavedSnippet) -> Self {
        Self {
            is_new: false,
            id: s.id.clone(),
            name: s.name.clone(),
            category: s.category.clone(),
            command: s.command.clone(),
            send_enter: s.send_enter,
            description: s.description.clone(),
            error: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMove {
    Start,
    Earlier,
    Later,
    End,
    /// Jump to a byte offset (the scrub bar).
    Seek(u64),
}

#[derive(Debug, Clone)]
pub enum AppAction {
    /// The same, as administrator: Windows asks first.
    OpenLocalShellAsAdmin {
        shell: String,
        title: String,
    },
    OpenLocalShell {
        shell: String,
        title: Option<String>,
    },
    QuickConnectSsh(String),
    LaunchSavedSession(String),
    /// Always dial a new connection in a new tab, even if one is already open.
    LaunchSavedNew(String),
    LaunchSavedInSplit {
        saved_id: String,
        dir: SplitDir,
    },
    DuplicateSavedSession(String),
    ToggleFavorite(String),
    /// Lets the user type in a terminal an agent opened.
    TakeControl(SessionId),
    SetSessionColor { id: String, color: u8 },
    MoveSessionToFolder { id: String, folder: String },
    OpenSessionEditor(Option<SavedSession>),
    /// Folds or unfolds a group of saved sessions (`""` is the ungrouped one).
    ToggleSessionFolder(String),
    /// Removes a folder of saved sessions; they stay, ungrouped.
    RemoveSessionFolder(String),
    /// Opens a new SSH session in this group.
    NewSessionInFolder(String),
    EditFailedSsh(SessionId),
    SaveSessionEditor {
        and_connect: bool,
    },
    CloseSessionEditor,
    TestSessionConnection,
    DeleteSavedSession(String),
    /// Asks for confirmation before deleting a saved session.
    RequestDeleteSavedSession(String),
    ImportSshConfig,
    /// Stop trusting a server's saved host key (`host:port`).
    ForgetKnownHost(String),
    /// Pick a sessions `.json` (exported from AMS Term) and add what's new.
    ImportSessionsFile,
    /// Save every saved session to a `.json` file the user picks.
    ExportSessionsFile,

    // SFTP
    SftpNavigate {
        session_id: SessionId,
        path: String,
    },
    /// Types a `cd` to `path` into the session's terminal (Files shows `path` too).
    SftpCdTerminal {
        session_id: SessionId,
        path: String,
    },
    SftpRefresh(SessionId),
    /// Upload already-chosen local files (e.g. dropped on the window) to a remote folder.
    SftpUploadPaths {
        session_id: SessionId,
        remote_dir: String,
        paths: Vec<String>,
    },
    SftpOpenPreview {
        session_id: SessionId,
        remote_path: String,
        file_name: String,
    },
    EditorSave(u64),
    /// Bring an open file to the front of the editor.
    EditorActivate(u64),
    /// Save even though the file changed on disk/server since we read it.
    EditorSaveForce(u64),
    EditorReload(u64),
    /// Reads the file again in `encoding` (`reopen`), or saves it in `encoding`.
    EditorEncoding { doc_id: u64, encoding: crate::text_encoding::TextEncoding, reopen: bool },
    /// Shows the file's bytes in place of its text.
    EditorShowHex(u64),
    /// Move the visible window of a huge file.
    EditorWindow(u64, WindowMove),
    /// Look for text in the whole of a huge file (not just the loaded window) and jump to it.
    EditorFindFile {
        doc_id: u64,
        query: String,
        case_sensitive: bool,
        forward: bool,
        /// Byte offset in the file to search from.
        from: u64,
    },
    EditorToggleFollow(u64),
    /// List the lines of the whole file that contain a text, in a new read-only tab.
    EditorFilterFile {
        doc_id: u64,
        query: String,
        case_sensitive: bool,
    },
    /// Go to a moment (`17/12/2026 06:55`, `06:55`) in a log, wherever it is in the file.
    EditorSeekTime {
        doc_id: u64,
        text: String,
    },
    /// Close every tab except `keep` (and, with `right_only`, only those to its right).
    EditorCloseOthers {
        keep: u64,
        right_only: bool,
    },
    EditorDismissConflict(u64),
    EditorClose(u64),
    EditorCloseAfterSave(u64),
    EditorHide,
    EditorShow,
    EditorOpenLocalDialog,
    EditorOpenLocal(String),
    /// A link clicked in rendered Markdown: a web page, or a file next to the document.
    MarkdownLink { doc_id: u64, target: String },
    MarkdownImage { doc_id: u64, src: String },
    EditorSetRule(ams_core::EditorRule),
    EditorToggleSplit,
    /// Maximize a tile over the workspace (None = the focused one), or restore.
    ToggleZoomTile(Option<crate::tiling::TileKind>),
    /// Leave a pane out of broadcast typing, or bring it back.
    ToggleBroadcastPane(String),
    SetDockMode(ams_core::DockMode),
    CycleDockMode,
    /// Show the same file in the other editor too (a live read-only view).
    EditorMirrorToOtherGroup(u64),
    /// Both editors follow each other's cursor by log timestamp.
    EditorToggleTimeSync,
    /// Move a tab between the main editor and the one opened to the side.
    EditorMoveToOtherGroup(u64),
    /// Jump from an editor file to the terminal of the session it came from.
    EditorGotoSession(String),
    AdjustEditorFontSize(f32),
    ResetEditorFontSize,
    SftpMkdir {
        session_id: SessionId,
        path: String,
    },
    SftpOp {
        session_id: SessionId,
        op: SftpOp,
    },
    /// Add or remove a bookmarked remote folder for a server.
    SftpToggleBookmark {
        host: String,
        path: String,
    },
    SftpRename {
        session_id: SessionId,
        from: String,
        to: String,
    },
    SetSftpFollowTerminal(bool),
    SftpSyncToTerminal(SessionId),
    SftpRemoteSearch {
        session_id: SessionId,
        dir: String,
        query: String,
        mode: RemoteSearchMode,
    },
    SftpOpenAtLine {
        session_id: SessionId,
        remote_path: String,
        file_name: String,
        line: usize,
    },
    SetExplorerDensity(ExplorerDensity),
    AdjustExplorerFontSize(f32),
    SetExplorerMonoNames(bool),
    SetSshTelemetry(bool),

    // Snippets
    RunSnippet {
        command: String,
        send_enter: bool,
        broadcast: bool,
    },
    RunSnippetResolved {
        command: String,
        send_enter: bool,
        broadcast: bool,
    },
    OpenSnippetEditor(Option<SavedSnippet>),
    SaveSnippetEditor,
    CloseSnippetEditor,
    DeleteSnippet(String),

    // SSH Tunnels
    StartTunnel {
        session_id: SessionId,
        local_bind: String,
        local_port: u16,
        remote_host: String,
        remote_port: u16,
    },
    StopTunnel {
        session_id: SessionId,
        tunnel_id: String,
    },

    // Workspace / Tabs / Panes
    ApplyLayoutPreset(LayoutPreset),
    SplitActivePane(SplitDir),
    ClosePane(PaneId),
    /// Take a pane out of its tab into a tab of its own.
    PaneToNewTab(PaneId),
    EqualizeTiles,
    ResetTilingLayout,
    ToggleMultiExec,
    ToggleSidebar,
    SelectSidebarTab(SidebarTab),
    ToggleSftpPanel,
    ToggleHomeView(bool),
    DuplicateTab(usize),
    /// Dock dragged to a new spot (`None` = back to the default place).
    SetDockPos(Option<[f32; 2]>),
    /// Re-open a dead SSH session in the same pane.
    ReconnectSession(SessionId),
    CloseOtherTabs(usize),
    FocusSession(SessionId),
    CloseSession(SessionId),
    ClearTerminal(SessionId),
    ExportTerminalLog(SessionId),
    /// Start (asks for a file) or stop writing everything the session prints to a log file.
    ToggleSessionLog(SessionId),
    GuideDone,
    OpenGuide(crate::welcome::GuideKind),
    /// The guided tour was accepted.
    TourDone,
    /// Forget the commands remembered for suggestions.
    ClearCommandHistory,
    CheckForUpdates,
    OpenUrl(String),
    OpenFolder(String),
    /// The settings window, on the page of the MCP server.
    OpenAgentSettings,
    /// Reads settings, sessions and snippets from disk again.
    ReloadConfig,

    // Appearance / AI / Modals
    CopyText {
        text: String,
        toast: String,
    },
    SetPermissionMode(AgentPermissionMode),
    SetRequireToken(bool),
    SwitchTheme(ThemeName),
    CycleTheme,
    SwitchIconPack(IconPack),
    AdjustFontSize(f32),
    ResetFontSize,
    OpenSearchOverlay,
    OpenSettingsModal,
    OpenCommandPalette,
    CloseModals,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_editor_debug_redacts_password() {
        let mut ed = SessionEditorState::new_ssh();
        ed.password = "hunter2-super-secret".to_string();
        let dbg = format!("{ed:?}");
        assert!(!dbg.contains("hunter2-super-secret"));
        assert!(dbg.contains("[REDACTED]"));

        // An empty password is shown as empty, not as a redaction marker.
        let empty = SessionEditorState::new_ssh();
        let dbg_empty = format!("{empty:?}");
        assert!(!dbg_empty.contains("[REDACTED]"));
    }

    #[test]
    fn a_pasted_target_is_spread_over_the_fields() {
        let split = |t: &str| split_host_spec(t).map(|(u, h, p)| (u.unwrap_or_default(), h, p.unwrap_or(0)));
        let ok = |u: &str, h: &str, p| Some((u.to_string(), h.to_string(), p));
        assert_eq!(split("deploy@web-01:2222"), ok("deploy", "web-01", 2222));
        assert_eq!(split(" ssh deploy@web-01 -p 2222 "), ok("deploy", "web-01", 2222));
        assert_eq!(split("ssh -l deploy web-01"), ok("deploy", "web-01", 0));
        assert_eq!(split("ssh://deploy@web-01/"), ok("deploy", "web-01", 0));
        assert_eq!(split("web-01:22"), ok("", "web-01", 22));
        assert_eq!(split("root@[fe80::1]:22"), ok("root", "fe80::1", 22));
        for left_alone in ["", "web-01", "fe80::1", "web-01:abc", "web 01", "ssh -i key web-01", "deploy@", "web-01:99999"] {
            assert_eq!(split(left_alone), None, "{left_alone}");
        }

        let mut ed = SessionEditorState::new_ssh();
        ed.host = "deploy@web-01".to_string();
        ed.split_host();
        assert_eq!((ed.host.as_str(), ed.username.as_str(), ed.port_str.as_str()), ("web-01", "deploy", "22"));
    }

    #[test]
    fn hidden_options_that_are_set_are_named() {
        let mut ed = SessionEditorState::new_ssh();
        assert_eq!(ed.more_summary(), "");
        ed.startup_command = "htop".to_string();
        ed.jump_host = "bastion".to_string();
        ed.x11_forwarding = true;
        assert_eq!(ed.more_summary(), "runs htop  ·  through bastion  ·  X11");
        ed.wizard_proto = WizardProtocol::LocalShell;
        assert_eq!(ed.more_summary(), "runs htop");
    }
}
