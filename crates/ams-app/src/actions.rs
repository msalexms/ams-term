use ams_core::{
    AgentPermissionMode, AuthMethod, SavedProtocol, SavedSession, SessionId, SftpEntry, ThemeName,
};

use crate::split_pane::SplitDir;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarTab {
    #[default]
    Sessions,
    Sftp,
    AiHub,
}

#[derive(Debug, Clone)]
pub struct SftpPreviewState {
    pub session_id: SessionId,
    pub remote_path: String,
    pub file_name: String,
    pub content: String,
    pub dirty: bool,
    pub saving: bool,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
pub struct SftpBrowserState {
    pub bound_session_id: Option<SessionId>,
    pub current_path: String,
    pub path_input: String,
    pub entries: Vec<SftpEntry>,
    pub loading: bool,
    pub error: Option<String>,
    pub new_folder_name: String,
    pub show_new_folder: bool,
    pub pending_delete: Option<(String, bool)>,
    pub preview: Option<SftpPreviewState>,
}

#[derive(Debug, Clone)]
pub struct SessionEditorState {
    pub is_new: bool,
    pub id: String,
    pub name: String,
    pub folder: String,
    pub protocol: SavedProtocol,
    pub host: String,
    pub port_str: String,
    pub username: String,
    pub auth_method: AuthMethod,
    pub password: String,
    pub key_path: String,
    pub shell: String,
    pub cwd: String,
    pub startup_command: String,
    pub error: Option<String>,
}

impl SessionEditorState {
    pub fn new_ssh() -> Self {
        Self {
            is_new: true,
            id: ams_core::storage::short_id(),
            name: String::new(),
            folder: String::new(),
            protocol: SavedProtocol::Ssh,
            host: String::new(),
            port_str: "22".to_string(),
            username: "root".to_string(),
            auth_method: AuthMethod::Auto,
            password: String::new(),
            key_path: String::new(),
            shell: "powershell".to_string(),
            cwd: String::new(),
            startup_command: String::new(),
            error: None,
        }
    }

    pub fn from_saved(s: &SavedSession) -> Self {
        Self {
            is_new: false,
            id: s.id.clone(),
            name: s.name.clone(),
            folder: s.folder.clone(),
            protocol: s.protocol,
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
            shell: s.shell.clone().unwrap_or_else(|| "powershell".to_string()),
            cwd: s.cwd.clone().unwrap_or_default(),
            startup_command: s.startup_command.clone().unwrap_or_default(),
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum AppAction {
    OpenLocalShell {
        shell: String,
        title: Option<String>,
    },
    QuickConnectSsh(String),
    LaunchSavedSession(String),
    OpenSessionEditor(Option<SavedSession>),
    SaveSessionEditor,
    CloseSessionEditor,
    DeleteSavedSession(String),
    ImportSshConfig,
    SftpNavigate {
        session_id: SessionId,
        path: String,
    },
    SftpRefresh(SessionId),
    SftpUpload {
        session_id: SessionId,
        remote_dir: String,
    },
    SftpDownload {
        session_id: SessionId,
        remote_path: String,
        file_name: String,
    },
    SftpOpenPreview {
        session_id: SessionId,
        remote_path: String,
        file_name: String,
    },
    SftpSavePreview {
        session_id: SessionId,
        remote_path: String,
        content: String,
    },
    SftpMkdir {
        session_id: SessionId,
        path: String,
    },
    SftpDelete {
        session_id: SessionId,
        path: String,
        is_dir: bool,
    },
    CopyText {
        text: String,
        toast: String,
    },
    SetPermissionMode(AgentPermissionMode),
    SetRequireToken(bool),
    SwitchTheme(ThemeName),
    AdjustFontSize(f32),
    ToggleSidebar,
    SplitActivePane(SplitDir),
    ToggleMultiExec,
    FocusSession(SessionId),
    CloseSession(SessionId),
    OpenSearchOverlay,
    OpenSettingsModal,
    CloseModals,
}
