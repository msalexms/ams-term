use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ams_core::{
    AgentPermissionMode, CredentialVault, DetectedShell, IconPack, OpenLocalRequest,
    OpenSshRequest, SavedProtocol, SavedSession, SavedSnippet, SessionHandle, SessionId,
    SessionManager, SftpEntry, ShellType, ThemeName, TunnelInfo,
};
use egui::{Color32, CornerRadius, FontId, Pos2, Rect, RichText, Stroke, Vec2};
use tokio::sync::mpsc;

use crate::actions::{
    AppAction, SessionEditorState, SftpPreviewState, SidebarTab, SnippetEditorState,
    WizardProtocol,
};
use crate::fonts::install_fonts;
use crate::home::{icon_for_shell_type, render_home_dashboard};
use crate::modals::{
    CommandPaletteState, SearchOverlayState, SettingsModalState, render_command_palette,
    render_search_overlay, render_session_editor_modal, render_settings_modal,
    render_sftp_preview_modal, render_snippet_editor_modal,
};
use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::sidebar::{SidebarState, render_sftp_island, render_sidebar_drawer};
use crate::split_pane::{LayoutPreset, PaneId, PaneNode, SplitDir};
use crate::terminal_widget::{TerminalPaneOpts, TerminalViewState, render_terminal_pane};
use crate::theme::AppTheme;

pub enum BgMessage {
    SessionOpened {
        session: Arc<SessionHandle>,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
    },
    ErrorToast(String),
    InfoToast(String),
    SftpListed {
        session_id: SessionId,
        path: String,
        entries: Vec<SftpEntry>,
        resolved_home: Option<String>,
    },
    SftpError {
        session_id: SessionId,
        error: String,
        from_follow: bool,
    },
    SftpPreviewLoaded {
        session_id: SessionId,
        remote_path: String,
        file_name: String,
        content: String,
    },
    SftpPreviewSaved {
        remote_path: String,
    },
    TunnelStarted(TunnelInfo),
}

struct TabWorkspace {
    id: u64,
    root: PaneNode,
    active_pane: PaneId,
}

impl TabWorkspace {
    fn active_session_id(&self) -> Option<SessionId> {
        self.root.find_session(self.active_pane)
    }

    fn tab_title(&self, manager: &SessionManager) -> String {
        if let Some(sid) = self.active_session_id()
            && let Some(sess) = manager.get_session(&sid)
        {
            let raw = sess.display_title();
            return shorten_windows_title(&raw, &sess.base_title());
        }
        format!("Tab {}", self.id)
    }
}

pub struct AmsTermApp {
    manager: Arc<SessionManager>,
    runtime: Arc<tokio::runtime::Runtime>,
    agent_port: u16,
    shells: Vec<DetectedShell>,
    atlas: PixelIconAtlas,
    tabs: Vec<TabWorkspace>,
    active_tab_idx: usize,
    tab_custom_titles: HashMap<u64, String>,
    renaming_tab: Option<(u64, String)>,
    show_home: bool,
    next_tab_id: u64,
    next_pane_id: u64,
    pane_views: HashMap<SessionId, TerminalViewState>,
    known_sessions: HashSet<SessionId>,
    sidebar: SidebarState,
    sidebar_visible: bool,
    sftp_visible: bool,
    multi_exec: bool,
    session_editor: Option<SessionEditorState>,
    snippet_editor: Option<SnippetEditorState>,
    command_palette: CommandPaletteState,
    settings_modal: SettingsModalState,
    search_overlay: SearchOverlayState,
    toast: Option<(String, Instant)>,
    clipboard: Option<arboard::Clipboard>,
    bg_tx: mpsc::UnboundedSender<BgMessage>,
    bg_rx: mpsc::UnboundedReceiver<BgMessage>,
    egui_ctx: Option<egui::Context>,
    on_exit_cb: Option<Box<dyn FnOnce() + Send>>,
    theme_override: Option<ThemeName>,
    icon_override: Option<IconPack>,
    last_theme: Option<ThemeName>,
    last_font_family: String,
}

impl AmsTermApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        manager: Arc<SessionManager>,
        runtime: Arc<tokio::runtime::Runtime>,
        agent_port: u16,
        theme_override: Option<ThemeName>,
        icon_override: Option<IconPack>,
        on_exit_cb: Option<Box<dyn FnOnce() + Send>>,
    ) -> Self {
        let settings = manager.settings();
        let initial_theme = theme_override.unwrap_or(settings.theme);
        install_fonts(&cc.egui_ctx, &settings.font_family);
        let theme = AppTheme::from_name(initial_theme);
        theme.apply_egui_visuals(&cc.egui_ctx);

        let ctx_wakeup = cc.egui_ctx.clone();
        manager.set_ui_wakeup(Arc::new(move || {
            ctx_wakeup.request_repaint();
        }));

        let shells = manager.detect_shells();
        let (bg_tx, bg_rx) = mpsc::unbounded_channel();

        let app = Self {
            manager,
            runtime,
            agent_port,
            shells,
            atlas: PixelIconAtlas::default(),
            tabs: Vec::new(),
            active_tab_idx: 0,
            tab_custom_titles: HashMap::new(),
            renaming_tab: None,
            show_home: false,
            next_tab_id: 1,
            next_pane_id: 1,
            pane_views: HashMap::new(),
            known_sessions: HashSet::new(),
            sidebar: SidebarState::default(),
            sidebar_visible: settings.sidebar_visible,
            sftp_visible: false,
            multi_exec: false,
            session_editor: None,
            snippet_editor: None,
            command_palette: CommandPaletteState::default(),
            settings_modal: SettingsModalState::default(),
            search_overlay: SearchOverlayState::default(),
            toast: None,
            clipboard: arboard::Clipboard::new().ok(),
            bg_tx,
            bg_rx,
            egui_ctx: Some(cc.egui_ctx.clone()),
            on_exit_cb,
            theme_override,
            icon_override,
            last_theme: Some(initial_theme),
            last_font_family: settings.font_family,
        };

        app.spawn_local_into("powershell", None, None, true);
        app
    }

    fn alloc_tab_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    fn alloc_pane_id(&mut self) -> PaneId {
        let id = self.next_pane_id;
        self.next_pane_id += 1;
        id
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
        if let Some(ctx) = &self.egui_ctx {
            ctx.request_repaint();
        }
    }

    fn clear_text_edit_focus(&self, ctx: &egui::Context) {
        if ctx.text_edit_focused()
            && let Some(focused_id) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(focused_id));
        }
    }

    fn copy_to_clipboard(&mut self, text: &str, toast_msg: Option<&str>) {
        if let Some(cb) = self.clipboard.as_mut() {
            let _ = cb.set_text(text.to_string());
        } else if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(text.to_string());
            self.clipboard = Some(cb);
        }
        if let Some(msg) = toast_msg {
            self.set_toast(msg);
        }
    }

    fn read_clipboard(&mut self) -> Option<String> {
        if let Some(cb) = self.clipboard.as_mut() {
            return cb.get_text().ok();
        }
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let t = cb.get_text().ok();
            self.clipboard = Some(cb);
            return t;
        }
        None
    }

    fn active_session_id(&self) -> Option<SessionId> {
        if self.show_home {
            return None;
        }
        self.tabs
            .get(self.active_tab_idx)
            .and_then(|t| t.active_session_id())
    }

    fn spawn_local_into(
        &self,
        shell: &str,
        title: Option<String>,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
    ) {
        let manager = self.manager.clone();
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        let req = OpenLocalRequest {
            shell: Some(shell.to_string()),
            title,
            ..Default::default()
        };
        self.runtime.spawn(async move {
            match manager.open_local(req).await {
                Ok(session) => {
                    let _ = tx.send(BgMessage::SessionOpened {
                        session,
                        target_pane,
                        focus,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::ErrorToast(format!("Local spawn failed: {e}")));
                }
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn spawn_ssh_request(
        &self,
        req: OpenSshRequest,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
    ) {
        let manager = self.manager.clone();
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            match manager.open_ssh(req).await {
                Ok(session) => {
                    let _ = tx.send(BgMessage::SessionOpened {
                        session,
                        target_pane,
                        focus,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::ErrorToast(format!("SSH failed: {e}")));
                }
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn attach_session_to_ui(
        &mut self,
        session: Arc<SessionHandle>,
        target_pane: Option<(u64, PaneId)>,
        focus: bool,
    ) {
        let sid = session.id.clone();

        // Check if this session is already attached to any tab/pane (avoids duplicate tabs when
        // both sync_external_sessions and BgMessage::SessionOpened observe the same session).
        if let Some(existing_idx) = self.tabs.iter().position(|t| {
            let mut sids = Vec::new();
            t.root.collect_session_ids(&mut sids);
            sids.contains(&sid)
        }) {
            self.known_sessions.insert(sid.clone());
            if focus {
                self.active_tab_idx = existing_idx;
                self.show_home = false;
                self.manager.set_active_session_id(Some(sid));
                if let Some(ctx) = self.egui_ctx.clone() {
                    self.clear_text_edit_focus(&ctx);
                }
            }
            return;
        }

        if let Some((tab_id, pane_id)) = target_pane
            && let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            && set_pane_session(&mut tab.root, pane_id, sid.clone())
        {
            self.known_sessions.insert(sid.clone());
            self.pane_views.entry(sid.clone()).or_default();
            if focus {
                tab.active_pane = pane_id;
                self.show_home = false;
                self.manager.set_active_session_id(Some(sid));
                if let Some(ctx) = self.egui_ctx.clone() {
                    self.clear_text_edit_focus(&ctx);
                }
            }
            return;
        }

        if self.known_sessions.contains(&sid) {
            return;
        }

        self.known_sessions.insert(sid.clone());
        self.pane_views.entry(sid.clone()).or_default();

        let tab_id = self.alloc_tab_id();
        let pane_id = self.alloc_pane_id();
        self.tabs.push(TabWorkspace {
            id: tab_id,
            root: PaneNode::single(pane_id, Some(sid.clone())),
            active_pane: pane_id,
        });
        if focus || self.tabs.len() == 1 {
            self.active_tab_idx = self.tabs.len() - 1;
            self.show_home = false;
            self.manager.set_active_session_id(Some(sid));
            if focus && let Some(ctx) = self.egui_ctx.clone() {
                self.clear_text_edit_focus(&ctx);
            }
        }
    }

    fn drain_background(&mut self) {
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgMessage::SessionOpened {
                    session,
                    target_pane,
                    focus,
                } => {
                    self.attach_session_to_ui(session, target_pane, focus);
                }
                BgMessage::ErrorToast(e) => {
                    self.sidebar.sftp.loading = false;
                    self.set_toast(e);
                }
                BgMessage::InfoToast(m) => {
                    self.set_toast(m);
                }
                BgMessage::SftpListed {
                    session_id,
                    path,
                    entries,
                    resolved_home,
                } => {
                    if self.sidebar.sftp.bound_session_id.as_deref() == Some(&session_id) {
                        if let Some(home) = resolved_home {
                            self.sidebar.sftp.home_dir = Some(home);
                        }
                        self.sidebar.sftp.loading = false;
                        self.sidebar.sftp.error = None;
                        self.sidebar.sftp.current_path = path.clone();
                        self.sidebar.sftp.path_input = path.clone();
                        self.sidebar.sftp.entries = entries;
                        if let Some(next) = self.sidebar.sftp.pending_follow_path.take()
                            && next != path
                        {
                            self.trigger_sftp_list_inner(session_id, next, true);
                        }
                    }
                }
                BgMessage::SftpError {
                    session_id,
                    error,
                    from_follow,
                } => {
                    if self.sidebar.sftp.bound_session_id.as_deref() == Some(&session_id) {
                        self.sidebar.sftp.loading = false;
                        if !from_follow {
                            self.sidebar.sftp.error = Some(error);
                        }
                        if let Some(next) = self.sidebar.sftp.pending_follow_path.take()
                            && next != self.sidebar.sftp.current_path
                        {
                            self.trigger_sftp_list_inner(session_id, next, true);
                        }
                    }
                }
                BgMessage::SftpPreviewLoaded {
                    session_id,
                    remote_path,
                    file_name,
                    content,
                } => {
                    self.sidebar.sftp.loading = false;
                    self.sidebar.sftp.preview = Some(SftpPreviewState {
                        session_id,
                        remote_path,
                        file_name,
                        content,
                        dirty: false,
                        saving: false,
                        error: None,
                    });
                }
                BgMessage::SftpPreviewSaved { remote_path } => {
                    if let Some(prev) = self.sidebar.sftp.preview.as_mut()
                        && prev.remote_path == remote_path
                    {
                        prev.saving = false;
                        prev.dirty = false;
                    }
                    self.set_toast(format!("Saved {remote_path}"));
                }
                BgMessage::TunnelStarted(info) => {
                    self.set_toast(format!(
                        "Tunnel active: {}:{} -> {}:{}",
                        info.local_bind, info.local_port, info.remote_host, info.remote_port
                    ));
                }
            }
        }
    }

    /// Ensures sessions created externally (e.g., via AI MCP tools) automatically appear as GUI tabs,
    /// while skipping sessions currently being opened for a specific split pane.
    fn sync_external_sessions(&mut self) {
        let mut split_bound: Vec<SessionId> = Vec::new();
        for t in &self.tabs {
            t.root.collect_session_ids(&mut split_bound);
        }

        let live_ids: Vec<SessionId> = self
            .manager
            .list_sessions()
            .into_iter()
            .map(|s| s.id)
            .collect();

        for sid in live_ids {
            if !self.known_sessions.contains(&sid)
                && !split_bound.contains(&sid)
                && let Some(sess) = self.manager.get_session(&sid)
            {
                // Note: if open_local/open_ssh just ran from UI, BgMessage::SessionOpened
                // may arrive momentarily; only auto-attach if age > 150ms so split-pane targets win cleanly.
                if (chrono::Utc::now() - sess.created_at).num_milliseconds() > 150 {
                    self.attach_session_to_ui(sess, None, false);
                }
            }
        }
    }

    fn close_tab(&mut self, tab_idx: usize) {
        if tab_idx >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(tab_idx);
        self.tab_custom_titles.remove(&tab.id);
        if self
            .renaming_tab
            .as_ref()
            .is_some_and(|(id, _)| *id == tab.id)
        {
            self.renaming_tab = None;
        }
        let mut sids = Vec::new();
        tab.root.collect_session_ids(&mut sids);
        let manager = self.manager.clone();
        self.runtime.spawn(async move {
            for sid in sids {
                let _ = manager.close_session(&sid).await;
            }
        });
        if self.tabs.is_empty() {
            self.active_tab_idx = 0;
            self.show_home = true;
        } else if self.active_tab_idx >= self.tabs.len() {
            self.active_tab_idx = self.tabs.len() - 1;
        }
        let active_sid = self.active_session_id();
        self.manager.set_active_session_id(active_sid);
    }

    fn launch_saved(&mut self, saved_id: &str, target_pane: Option<(u64, PaneId)>) {
        let Some(saved) = self.manager.get_saved_session(saved_id) else {
            return;
        };
        self.manager.mark_saved_used(saved_id);
        if saved.protocol == SavedProtocol::Local {
            let sh = saved.shell.unwrap_or_else(|| "powershell".to_string());
            let req = OpenLocalRequest {
                shell: Some(sh),
                cwd: saved.cwd,
                title: Some(saved.name),
                ..Default::default()
            };
            let manager = self.manager.clone();
            let tx = self.bg_tx.clone();
            let ctx2 = self.egui_ctx.clone();
            self.runtime.spawn(async move {
                match manager.open_local(req).await {
                    Ok(session) => {
                        let _ = tx.send(BgMessage::SessionOpened {
                            session,
                            target_pane,
                            focus: true,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgMessage::ErrorToast(e.to_string()));
                    }
                }
                if let Some(c) = ctx2 {
                    c.request_repaint();
                }
            });
        } else {
            let req = OpenSshRequest {
                saved_id: Some(saved.id),
                host: None,
                port: None,
                username: None,
                password: None,
                key_path: None,
                passphrase: None,
                auth_method: None,
                cols: None,
                rows: None,
                title: None,
                strict_host_key: None,
            };
            self.set_toast(format!("Connecting to {}…", saved.name));
            self.spawn_ssh_request(req, target_pane, true);
        }
    }

    fn process_actions(&mut self, actions: Vec<AppAction>, ctx: &egui::Context) {
        for act in actions {
            match act {
                AppAction::OpenLocalShell { shell, title } => {
                    self.spawn_local_into(&shell, title, None, true);
                }
                AppAction::QuickConnectSsh(spec) => {
                    if let Some(req) = parse_quick_connect(&spec) {
                        self.set_toast(format!(
                            "Connecting to {}@{}:{}…",
                            req.username.as_deref().unwrap_or("root"),
                            req.host.as_deref().unwrap_or(""),
                            req.port.unwrap_or(22)
                        ));
                        self.spawn_ssh_request(req, None, true);
                    } else {
                        self.set_toast("Invalid format — use user@host[:port]");
                    }
                }
                AppAction::LaunchSavedSession(saved_id) => {
                    self.launch_saved(&saved_id, None);
                }
                AppAction::LaunchSavedInSplit { saved_id, dir } => {
                    if self.tabs.is_empty() || self.show_home {
                        self.launch_saved(&saved_id, None);
                    } else {
                        let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                        let new_pane = self.alloc_pane_id();
                        let tab_id = self.tabs[tab_idx].id;
                        let target = self.tabs[tab_idx].active_pane;
                        if self.tabs[tab_idx]
                            .root
                            .split_pane(target, dir, new_pane, None)
                        {
                            self.tabs[tab_idx].active_pane = new_pane;
                            self.launch_saved(&saved_id, Some((tab_id, new_pane)));
                        }
                    }
                }
                AppAction::DuplicateSavedSession(id) => {
                    if let Some(mut s) = self.manager.get_saved_session(&id) {
                        s.id = ams_core::storage::short_id();
                        s.name = format!("{} (Copy)", s.name);
                        let _ = self.manager.upsert_saved_session(s);
                        self.set_toast("Session duplicated");
                    }
                }
                AppAction::ToggleFavorite(id) => {
                    if let Ok(fav) = self.manager.toggle_saved_favorite(&id) {
                        self.set_toast(if fav {
                            "Pinned to Favorites"
                        } else {
                            "Removed from Favorites"
                        });
                    }
                }
                AppAction::OpenSessionEditor(existing) => {
                    self.session_editor = Some(match existing {
                        Some(s) => SessionEditorState::from_saved(&s),
                        None => SessionEditorState::new_ssh(),
                    });
                }
                AppAction::CloseSessionEditor => {
                    self.session_editor = None;
                }
                AppAction::SaveSessionEditor { and_connect } => {
                    if let Some(mut ed) = self.session_editor.take() {
                        let (protocol, shell_opt) = match ed.wizard_proto {
                            WizardProtocol::Ssh => (SavedProtocol::Ssh, None),
                            WizardProtocol::LocalShell => (
                                SavedProtocol::Local,
                                Some(if ed.shell.trim().is_empty() {
                                    "powershell".to_string()
                                } else {
                                    ed.shell.trim().to_string()
                                }),
                            ),
                            WizardProtocol::Wsl => {
                                let d = ed.wsl_distro.trim();
                                let s = if d.is_empty() || d == "default" {
                                    "wsl".to_string()
                                } else {
                                    format!("wsl:{d}")
                                };
                                (SavedProtocol::Local, Some(s))
                            }
                        };

                        if ed.name.trim().is_empty() {
                            ed.name = match ed.wizard_proto {
                                WizardProtocol::Ssh => {
                                    format!("{}@{}", ed.username.trim(), ed.host.trim())
                                }
                                WizardProtocol::LocalShell => {
                                    shell_opt.clone().unwrap_or_else(|| "PowerShell".to_string())
                                }
                                WizardProtocol::Wsl => format!("WSL ({})", ed.wsl_distro.trim()),
                            };
                        }
                        if protocol == SavedProtocol::Ssh && ed.host.trim().is_empty() {
                            ed.error = Some("Remote Host is required for SSH sessions".to_string());
                            self.session_editor = Some(ed);
                            continue;
                        }
                        let port = ed.port_str.trim().parse::<u16>().unwrap_or(22);
                        let prev = self.manager.get_saved_session(&ed.id);
                        let saved = SavedSession {
                            id: ed.id.clone(),
                            name: ed.name.trim().to_string(),
                            folder: ed.folder.trim().to_string(),
                            protocol,
                            host: ed.host.trim().to_string(),
                            port,
                            username: ed.username.trim().to_string(),
                            auth_method: ed.auth_method,
                            key_path: if ed.key_path.trim().is_empty() {
                                None
                            } else {
                                Some(ed.key_path.trim().to_string())
                            },
                            shell: shell_opt,
                            cwd: if ed.cwd.trim().is_empty() {
                                None
                            } else {
                                Some(ed.cwd.trim().to_string())
                            },
                            tags: Vec::new(),
                            startup_command: if ed.startup_command.trim().is_empty() {
                                None
                            } else {
                                Some(ed.startup_command.trim().to_string())
                            },
                            favorite: ed.favorite,
                            created_at: prev
                                .as_ref()
                                .map(|p| p.created_at)
                                .unwrap_or_else(chrono::Utc::now),
                            last_used: prev.as_ref().and_then(|p| p.last_used),
                            use_count: prev.as_ref().map(|p| p.use_count).unwrap_or(0),
                        };

                        if !ed.password.is_empty() {
                            let _ = CredentialVault::store_secret(&saved.id, &ed.password);
                        }
                        let saved_id = saved.id.clone();
                        if let Err(e) = self.manager.upsert_saved_session(saved) {
                            self.set_toast(format!("Failed to save: {e}"));
                        } else if and_connect {
                            self.launch_saved(&saved_id, None);
                        } else {
                            self.set_toast("Session saved");
                        }
                    }
                }
                AppAction::DeleteSavedSession(id) => {
                    let _ = CredentialVault::delete_secret(&id);
                    let _ = self.manager.delete_saved_session(&id);
                    self.set_toast("Session deleted");
                }
                AppAction::ImportSshConfig => match ams_core::import_ssh_config() {
                    Ok(entries) => {
                        let total = entries.len();
                        match self.manager.merge_imported_saved(entries) {
                            Ok(added) => {
                                self.set_toast(format!(
                                    "Imported {added} new host(s) ({total} in ~/.ssh/config)"
                                ));
                            }
                            Err(e) => self.set_toast(format!("Import save failed: {e}")),
                        }
                    }
                    Err(e) => self.set_toast(format!("Failed reading ~/.ssh/config: {e}")),
                },
                AppAction::SftpNavigate { session_id, path } => {
                    self.sidebar.sftp.pending_follow_path = None;
                    self.trigger_sftp_list(session_id, path);
                }
                AppAction::SftpRefresh(session_id) => {
                    let p = self.sidebar.sftp.current_path.clone();
                    self.trigger_sftp_list(session_id, p);
                }
                AppAction::SetSftpFollowTerminal(val) => {
                    self.manager
                        .update_settings(|s| s.sftp_follow_terminal = val);
                    if val {
                        self.sidebar.sftp.last_followed_cwd = None;
                        self.sidebar.sftp.last_follow_at = None;
                        self.set_toast("SFTP following terminal folder");
                    } else {
                        self.sidebar.sftp.pending_follow_path = None;
                        self.set_toast("SFTP follow paused");
                    }
                }
                AppAction::SftpSyncToTerminal(sid) => {
                    if let Some(sess) = self.manager.get_session(&sid)
                        && let Some(raw_cwd) = sess.detected_cwd()
                    {
                        let target =
                            resolve_remote_cwd(&raw_cwd, self.sidebar.sftp.home_dir.as_deref())
                                .or_else(|| (raw_cwd == "~").then(|| ".".to_string()));
                        if let Some(target) = target {
                            if target != "." {
                                self.sidebar.sftp.last_followed_cwd = Some(target.clone());
                            }
                            self.sidebar.sftp.pending_follow_path = None;
                            self.trigger_sftp_list_inner(sid, target, false);
                        } else {
                            self.set_toast("Remote home directory unknown yet — wait for SFTP init");
                        }
                    }
                }
                AppAction::SftpUpload {
                    session_id,
                    remote_dir,
                } => {
                    if let Some(local_path) = rfd::FileDialog::new().pick_file() {
                        let Some(sess) = self.manager.get_session(&session_id) else {
                            continue;
                        };
                        let Some(sftp) = sess.sftp() else { continue };
                        let file_name = local_path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "upload.bin".to_string());
                        let remote_path = if remote_dir == "/" {
                            format!("/{file_name}")
                        } else {
                            format!("{}/{file_name}", remote_dir.trim_end_matches('/'))
                        };
                        self.sidebar.sftp.loading = true;
                        let tx = self.bg_tx.clone();
                        let ctx2 = ctx.clone();
                        self.runtime.spawn(async move {
                            match sftp.upload_file(&local_path, &remote_path).await {
                                Ok(n) => {
                                    let _ = tx.send(BgMessage::InfoToast(format!(
                                        "Uploaded {file_name} ({n} B)"
                                    )));
                                    if let Ok(entries) = sftp.list_dir(&remote_dir).await {
                                        let _ = tx.send(BgMessage::SftpListed {
                                            session_id,
                                            path: remote_dir,
                                            entries,
                                            resolved_home: None,
                                        });
                                    }
                                }
                                Err(e) => {
                                    let _ = tx.send(BgMessage::SftpError {
                                        session_id,
                                        error: e.to_string(),
                                        from_follow: false,
                                    });
                                }
                            }
                            ctx2.request_repaint();
                        });
                    }
                }
                AppAction::SftpDownload {
                    session_id,
                    remote_path,
                    file_name,
                } => {
                    if let Some(local_path) =
                        rfd::FileDialog::new().set_file_name(&file_name).save_file()
                    {
                        let Some(sess) = self.manager.get_session(&session_id) else {
                            continue;
                        };
                        let Some(sftp) = sess.sftp() else { continue };
                        self.sidebar.sftp.loading = true;
                        let tx = self.bg_tx.clone();
                        let ctx2 = ctx.clone();
                        self.runtime.spawn(async move {
                            match sftp.download_file(&remote_path, &local_path).await {
                                Ok(n) => {
                                    let _ = tx.send(BgMessage::InfoToast(format!(
                                        "Downloaded {file_name} ({n} B)"
                                    )));
                                    let _ = tx.send(BgMessage::SftpError {
                                        session_id,
                                        error: String::new(),
                                        from_follow: false,
                                    });
                                }
                                Err(e) => {
                                    let _ = tx.send(BgMessage::SftpError {
                                        session_id,
                                        error: e.to_string(),
                                        from_follow: false,
                                    });
                                }
                            }
                            ctx2.request_repaint();
                        });
                    }
                }
                AppAction::SftpOpenPreview {
                    session_id,
                    remote_path,
                    file_name,
                } => {
                    let Some(sess) = self.manager.get_session(&session_id) else {
                        continue;
                    };
                    let Some(sftp) = sess.sftp() else { continue };
                    self.sidebar.sftp.loading = true;
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        match sftp.read_file(&remote_path, 512 * 1024).await {
                            Ok(bytes) => {
                                let content = String::from_utf8_lossy(&bytes).into_owned();
                                let _ = tx.send(BgMessage::SftpPreviewLoaded {
                                    session_id,
                                    remote_path,
                                    file_name,
                                    content,
                                });
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::SftpError {
                                    session_id,
                                    error: e.to_string(),
                                    from_follow: false,
                                });
                            }
                        }
                        ctx2.request_repaint();
                    });
                }
                AppAction::SftpSavePreview {
                    session_id,
                    remote_path,
                    content,
                } => {
                    let Some(sess) = self.manager.get_session(&session_id) else {
                        continue;
                    };
                    let Some(sftp) = sess.sftp() else { continue };
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        match sftp.write_file(&remote_path, content.as_bytes()).await {
                            Ok(()) => {
                                let _ = tx.send(BgMessage::SftpPreviewSaved { remote_path });
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::ErrorToast(format!("Save failed: {e}")));
                            }
                        }
                        ctx2.request_repaint();
                    });
                }
                AppAction::SftpMkdir { session_id, path } => {
                    let Some(sess) = self.manager.get_session(&session_id) else {
                        continue;
                    };
                    let Some(sftp) = sess.sftp() else { continue };
                    let cur = self.sidebar.sftp.current_path.clone();
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        match sftp.mkdir(&path).await {
                            Ok(()) => {
                                if let Ok(entries) = sftp.list_dir(&cur).await {
                                    let _ = tx.send(BgMessage::SftpListed {
                                        session_id,
                                        path: cur,
                                        entries,
                                        resolved_home: None,
                                    });
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::SftpError {
                                    session_id,
                                    error: e.to_string(),
                                    from_follow: false,
                                });
                            }
                        }
                        ctx2.request_repaint();
                    });
                }
                AppAction::SftpDelete {
                    session_id,
                    path,
                    is_dir,
                } => {
                    let Some(sess) = self.manager.get_session(&session_id) else {
                        continue;
                    };
                    let Some(sftp) = sess.sftp() else { continue };
                    let cur = self.sidebar.sftp.current_path.clone();
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        let res = if is_dir {
                            sftp.remove_dir(&path).await
                        } else {
                            sftp.remove_file(&path).await
                        };
                        match res {
                            Ok(()) => {
                                if let Ok(entries) = sftp.list_dir(&cur).await {
                                    let _ = tx.send(BgMessage::SftpListed {
                                        session_id,
                                        path: cur,
                                        entries,
                                        resolved_home: None,
                                    });
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::SftpError {
                                    session_id,
                                    error: e.to_string(),
                                    from_follow: false,
                                });
                            }
                        }
                        ctx2.request_repaint();
                    });
                }
                AppAction::RunSnippet {
                    command,
                    send_enter,
                    broadcast,
                } => {
                    if self.tabs.is_empty() || self.show_home {
                        self.set_toast("Open a terminal tab first");
                        continue;
                    }
                    let mut targets = Vec::new();
                    let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                    if broadcast || self.multi_exec {
                        self.tabs[tab_idx].root.collect_session_ids(&mut targets);
                    } else if let Some(sid) = self.tabs[tab_idx].active_session_id() {
                        targets.push(sid);
                    }
                    let payload = if send_enter {
                        format!("{command}\r")
                    } else {
                        command
                    };
                    for sid in targets {
                        if let Some(sess) = self.manager.get_session(&sid) {
                            let bytes = payload.as_bytes().to_vec();
                            self.runtime.spawn(async move {
                                let _ = sess.send_bytes(&bytes).await;
                            });
                        }
                    }
                }
                AppAction::OpenSnippetEditor(existing) => {
                    self.snippet_editor = Some(match existing {
                        Some(s) => SnippetEditorState::from_saved(&s),
                        None => SnippetEditorState::new_empty(),
                    });
                }
                AppAction::CloseSnippetEditor => {
                    self.snippet_editor = None;
                }
                AppAction::SaveSnippetEditor => {
                    if let Some(mut ed) = self.snippet_editor.take() {
                        if ed.name.trim().is_empty() || ed.command.trim().is_empty() {
                            ed.error = Some("Name and Command are required".to_string());
                            self.snippet_editor = Some(ed);
                            continue;
                        }
                        let sn = SavedSnippet {
                            id: ed.id,
                            name: ed.name.trim().to_string(),
                            category: if ed.category.trim().is_empty() {
                                "Custom".to_string()
                            } else {
                                ed.category.trim().to_string()
                            },
                            command: ed.command,
                            send_enter: ed.send_enter,
                            description: ed.description.trim().to_string(),
                        };
                        if let Err(e) = self.manager.upsert_snippet(sn) {
                            self.set_toast(format!("Save snippet failed: {e}"));
                        } else {
                            self.set_toast("Snippet saved");
                        }
                    }
                }
                AppAction::DeleteSnippet(id) => {
                    let _ = self.manager.delete_snippet(&id);
                    self.set_toast("Snippet deleted");
                }
                AppAction::StartTunnel {
                    session_id,
                    local_bind,
                    local_port,
                    remote_host,
                    remote_port,
                } => {
                    let Some(sess) = self.manager.get_session(&session_id) else {
                        continue;
                    };
                    let Some(ctrl) = sess.tunnels() else { continue };
                    let tx = self.bg_tx.clone();
                    let ctx2 = ctx.clone();
                    self.runtime.spawn(async move {
                        match ctrl
                            .start_local_forward(&local_bind, local_port, &remote_host, remote_port)
                            .await
                        {
                            Ok(info) => {
                                let _ = tx.send(BgMessage::TunnelStarted(info));
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::ErrorToast(format!(
                                    "Tunnel failed: {e}"
                                )));
                            }
                        }
                        ctx2.request_repaint();
                    });
                }
                AppAction::StopTunnel {
                    session_id,
                    tunnel_id,
                } => {
                    if let Some(sess) = self.manager.get_session(&session_id)
                        && let Some(ctrl) = sess.tunnels()
                    {
                        let tx = self.bg_tx.clone();
                        let ctx2 = ctx.clone();
                        self.runtime.spawn(async move {
                            let _ = ctrl.stop_tunnel(&tunnel_id).await;
                            let _ = tx.send(BgMessage::InfoToast("Tunnel stopped".to_string()));
                            ctx2.request_repaint();
                        });
                    }
                }
                AppAction::ApplyLayoutPreset(preset) => {
                    if self.tabs.is_empty() || self.show_home {
                        self.spawn_local_into("powershell", None, None, true);
                        continue;
                    }
                    let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                    let mut next_id = self.next_pane_id;
                    let tab_id = self.tabs[tab_idx].id;
                    let active_pane = self.tabs[tab_idx].active_pane;
                    let (need_spawn, removed, focus_pane) = self.tabs[tab_idx].root.apply_preset(
                        preset,
                        active_pane,
                        &mut || {
                            let id = next_id;
                            next_id += 1;
                            id
                        },
                    );
                    self.next_pane_id = next_id;
                    self.tabs[tab_idx].active_pane = focus_pane;
                    let mgr = self.manager.clone();
                    if !removed.is_empty() {
                        self.runtime.spawn(async move {
                            for sid in removed {
                                let _ = mgr.close_session(&sid).await;
                            }
                        });
                    }
                    for pid in need_spawn {
                        self.spawn_local_into("powershell", None, Some((tab_id, pid)), false);
                    }
                }
                AppAction::SplitActivePane(dir) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab_idx) {
                        self.show_home = false;
                        let tab_id = tab.id;
                        let target_pane = tab.active_pane;
                        let new_pane = self.next_pane_id;
                        self.next_pane_id += 1;
                        if tab.root.split_pane(target_pane, dir, new_pane, None) {
                            tab.active_pane = new_pane;
                            self.spawn_local_into(
                                "powershell",
                                None,
                                Some((tab_id, new_pane)),
                                true,
                            );
                        }
                    }
                }
                AppAction::ClosePane(pid) => {
                    if !self.tabs.is_empty() {
                        let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                        if self.tabs[tab_idx].root.leaf_count() <= 1 {
                            self.close_tab(tab_idx);
                        } else {
                            let sid_opt = self.tabs[tab_idx].root.find_session(pid);
                            self.tabs[tab_idx].root.close_pane(pid);
                            self.tabs[tab_idx].active_pane =
                                self.tabs[tab_idx].root.first_pane_id();
                            if let Some(sid) = sid_opt {
                                let mgr = self.manager.clone();
                                self.runtime.spawn(async move {
                                    let _ = mgr.close_session(&sid).await;
                                });
                            }
                        }
                    }
                }
                AppAction::ToggleMultiExec => {
                    self.multi_exec = !self.multi_exec;
                }
                AppAction::ToggleSidebar => {
                    self.sidebar_visible = !self.sidebar_visible;
                    let v = self.sidebar_visible;
                    self.manager.update_settings(|s| s.sidebar_visible = v);
                }
                AppAction::SelectSidebarTab(tab) => {
                    if tab == SidebarTab::Sftp {
                        self.sftp_visible = true;
                    } else {
                        self.sidebar.active_tab = tab;
                        if !self.sidebar_visible {
                            self.sidebar_visible = true;
                            self.manager.update_settings(|s| s.sidebar_visible = true);
                        }
                    }
                }
                AppAction::ToggleSftpPanel => {
                    self.sftp_visible = !self.sftp_visible;
                }
                AppAction::ToggleHomeView(val) => {
                    self.show_home = val;
                    if !val {
                        self.clear_text_edit_focus(ctx);
                    }
                }
                AppAction::DuplicateTab(idx) => {
                    if let Some(tab) = self.tabs.get(idx)
                        && let Some(sid) = tab.active_session_id()
                        && let Some(sess) = self.manager.get_session(&sid)
                    {
                        match &sess.kind {
                            ams_core::SessionKind::Local { shell, .. } => {
                                let hint = match shell {
                                    ShellType::Cmd => "cmd",
                                    ShellType::Pwsh => "pwsh",
                                    ShellType::Bash => "bash",
                                    ShellType::Wsl(d) => d.as_str(),
                                    _ => "powershell",
                                };
                                self.spawn_local_into(hint, None, None, true);
                            }
                            ams_core::SessionKind::Ssh {
                                host,
                                port,
                                username,
                                saved_id,
                            } => {
                                let req = OpenSshRequest {
                                    saved_id: saved_id.clone(),
                                    host: Some(host.clone()),
                                    port: Some(*port),
                                    username: Some(username.clone()),
                                    password: None,
                                    key_path: None,
                                    passphrase: None,
                                    auth_method: None,
                                    cols: None,
                                    rows: None,
                                    title: None,
                                    strict_host_key: None,
                                };
                                self.spawn_ssh_request(req, None, true);
                            }
                        }
                    }
                }
                AppAction::CloseOtherTabs(keep_idx) => {
                    if keep_idx < self.tabs.len() {
                        let keep = self.tabs.remove(keep_idx);
                        let mut to_close = Vec::new();
                        let mut closed_tab_ids = Vec::new();
                        for t in self.tabs.drain(..) {
                            closed_tab_ids.push(t.id);
                            t.root.collect_session_ids(&mut to_close);
                        }
                        for id in closed_tab_ids {
                            self.tab_custom_titles.remove(&id);
                            if self
                                .renaming_tab
                                .as_ref()
                                .is_some_and(|(rid, _)| *rid == id)
                            {
                                self.renaming_tab = None;
                            }
                        }
                        self.tabs.push(keep);
                        self.active_tab_idx = 0;
                        let mgr = self.manager.clone();
                        self.runtime.spawn(async move {
                            for sid in to_close {
                                let _ = mgr.close_session(&sid).await;
                            }
                        });
                    }
                }
                AppAction::FocusSession(sid) => {
                    for (idx, tab) in self.tabs.iter_mut().enumerate() {
                        let mut leaves = Vec::new();
                        tab.root.collect_leaves(&mut leaves);
                        if let Some((pid, _)) = leaves
                            .into_iter()
                            .find(|(_, s)| s.as_deref() == Some(&sid))
                        {
                            self.active_tab_idx = idx;
                            self.show_home = false;
                            tab.active_pane = pid;
                            self.manager.set_active_session_id(Some(sid));
                            self.clear_text_edit_focus(ctx);
                            break;
                        }
                    }
                }
                AppAction::CloseSession(sid) => {
                    if let Some(tab_idx) = self.tabs.iter().position(|t| {
                        let mut sids = Vec::new();
                        t.root.collect_session_ids(&mut sids);
                        sids.contains(&sid)
                    }) {
                        let tab = &mut self.tabs[tab_idx];
                        if tab.root.leaf_count() <= 1 {
                            self.close_tab(tab_idx);
                        } else {
                            let mut leaves = Vec::new();
                            tab.root.collect_leaves(&mut leaves);
                            if let Some((pid, _)) = leaves
                                .into_iter()
                                .find(|(_, s)| s.as_deref() == Some(&sid))
                            {
                                tab.root.close_pane(pid);
                                tab.active_pane = tab.root.first_pane_id();
                                let mgr = self.manager.clone();
                                self.runtime.spawn(async move {
                                    let _ = mgr.close_session(&sid).await;
                                });
                            }
                        }
                    }
                }
                AppAction::ClearTerminal(sid) => {
                    if let Some(sess) = self.manager.get_session(&sid) {
                        let clear_cmd = match sess.shell_type {
                            ShellType::Cmd => b"cls\r".as_slice(),
                            ShellType::PowerShell | ShellType::Pwsh => b"Clear-Host\r".as_slice(),
                            _ => b"\x0c".as_slice(),
                        };
                        let bytes = clear_cmd.to_vec();
                        self.runtime.spawn(async move {
                            let _ = sess.send_bytes(&bytes).await;
                        });
                    }
                }
                AppAction::ExportTerminalLog(sid) => {
                    if let Some(sess) = self.manager.get_session(&sid) {
                        let snap = sess.read_screen(10_000);
                        let mut text = String::new();
                        if let Some(ref tail) = snap.scrollback_tail {
                            for line in tail {
                                text.push_str(line);
                                text.push('\n');
                            }
                        }
                        for line in &snap.lines {
                            text.push_str(line);
                            text.push('\n');
                        }
                        let default_name = format!(
                            "ams-term-{}.log",
                            sess.display_title()
                                .chars()
                                .map(|c| if c.is_alphanumeric() { c } else { '_' })
                                .collect::<String>()
                        );
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name(&default_name)
                            .save_file()
                        {
                            match std::fs::write(&path, text) {
                                Ok(()) => self.set_toast(format!(
                                    "Exported log to {}",
                                    path.display()
                                )),
                                Err(e) => self.set_toast(format!("Export failed: {e}")),
                            }
                        }
                    }
                }
                AppAction::CopyText { text, toast } => {
                    self.copy_to_clipboard(&text, Some(&toast));
                }
                AppAction::SetPermissionMode(mode) => {
                    self.manager.set_permission_mode(mode);
                    self.set_toast(format!("AI mode: {}", mode.label()));
                }
                AppAction::SetRequireToken(req) => {
                    self.manager
                        .update_settings(|s| s.agent_require_token = req);
                }
                AppAction::SwitchTheme(th) => {
                    self.theme_override = None;
                    self.manager.update_settings(|s| s.theme = th);
                    let app_theme = AppTheme::from_name(th);
                    app_theme.apply_egui_visuals(ctx);
                    self.last_theme = Some(th);
                }
                AppAction::CycleTheme => {
                    let cur = self.theme_override.unwrap_or(self.manager.settings().theme);
                    let next = cur.next();
                    self.theme_override = None;
                    self.manager.update_settings(|s| s.theme = next);
                    AppTheme::from_name(next).apply_egui_visuals(ctx);
                    self.last_theme = Some(next);
                    self.set_toast(format!("Theme: {}", next.label()));
                }
                AppAction::SwitchIconPack(pack) => {
                    self.icon_override = None;
                    self.manager.update_settings(|s| s.icon_pack = pack);
                    self.atlas.ensure_loaded_pack(ctx, pack);
                    self.set_toast(format!("Icons: {}", pack.label()));
                }
                AppAction::AdjustFontSize(delta) => {
                    self.manager.update_settings(|s| {
                        s.font_size = (s.font_size + delta).clamp(9.0, 28.0);
                    });
                }
                AppAction::OpenSearchOverlay => {
                    self.search_overlay.open = true;
                    self.search_overlay.just_opened = true;
                }
                AppAction::OpenSettingsModal => {
                    self.settings_modal.open = true;
                }
                AppAction::OpenCommandPalette => {
                    self.command_palette.open = !self.command_palette.open;
                    self.command_palette.just_opened = self.command_palette.open;
                    self.command_palette.query.clear();
                }
                AppAction::CloseModals => {
                    self.session_editor = None;
                    self.snippet_editor = None;
                    self.command_palette.open = false;
                    self.settings_modal.open = false;
                    self.search_overlay.open = false;
                }
            }
        }
    }

    fn trigger_sftp_list(&mut self, session_id: SessionId, path: String) {
        self.trigger_sftp_list_inner(session_id, path, false);
    }

    fn trigger_sftp_list_inner(&mut self, session_id: SessionId, path: String, from_follow: bool) {
        let Some(sess) = self.manager.get_session(&session_id) else {
            return;
        };
        let Some(sftp) = sess.sftp() else {
            return;
        };
        self.sidebar.sftp.loading = true;
        if !from_follow {
            self.sidebar.sftp.error = None;
        }
        let is_dot = path == ".";
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let (resolved, resolved_home) = match sftp.canonicalize(&path).await {
                Ok(p) => (p.clone(), if is_dot { Some(p) } else { None }),
                Err(_) => (path.clone(), None),
            };
            match sftp.list_dir(&resolved).await {
                Ok(mut entries) => {
                    entries.sort_by(|a, b| {
                        b.is_dir
                            .cmp(&a.is_dir)
                            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    });
                    let _ = tx.send(BgMessage::SftpListed {
                        session_id,
                        path: resolved,
                        entries,
                        resolved_home,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::SftpError {
                        session_id,
                        error: e.to_string(),
                        from_follow,
                    });
                }
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn sync_sftp_follow(&mut self, ctx: &egui::Context) {
        if !self.sftp_visible
            || !self.manager.settings().sftp_follow_terminal
            || self.sidebar.is_sftp_editing_path()
        {
            return;
        }
        let Some(sid) = self.active_session_id() else {
            return;
        };
        if self.sidebar.sftp.bound_session_id.as_deref() != Some(sid.as_str()) {
            return;
        }
        let Some(sess) = self.manager.get_session(&sid) else {
            return;
        };
        if sess.sftp().is_none() {
            return;
        }
        let Some(raw_cwd) = sess.detected_cwd() else {
            return;
        };
        let Some(target) = resolve_remote_cwd(&raw_cwd, self.sidebar.sftp.home_dir.as_deref())
        else {
            return;
        };
        if self.sidebar.sftp.last_followed_cwd.as_deref() == Some(target.as_str()) {
            return;
        }
        if target == self.sidebar.sftp.current_path {
            self.sidebar.sftp.last_followed_cwd = Some(target);
            return;
        }
        if self.sidebar.sftp.loading {
            self.sidebar.sftp.pending_follow_path = Some(target.clone());
            self.sidebar.sftp.last_followed_cwd = Some(target);
            return;
        }
        if self
            .sidebar
            .sftp
            .last_follow_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(120))
        {
            ctx.request_repaint_after(Duration::from_millis(120));
            return;
        }
        self.sidebar.sftp.last_followed_cwd = Some(target.clone());
        self.sidebar.sftp.last_follow_at = Some(Instant::now());
        self.trigger_sftp_list_inner(sid, target, true);
    }

    fn handle_global_shortcuts(&mut self, ctx: &egui::Context, actions: &mut Vec<AppAction>) {
        let mut tab_switched = false;
        ctx.input(|i| {
            if i.key_pressed(egui::Key::Escape)
                && (self.session_editor.is_some()
                    || self.snippet_editor.is_some()
                    || self.settings_modal.open
                    || self.command_palette.open
                    || self.search_overlay.open)
            {
                actions.push(AppAction::CloseModals);
                return;
            }
            let m = i.modifiers;
            if m.ctrl && !m.alt && !m.shift {
                if i.key_pressed(egui::Key::T) {
                    actions.push(AppAction::OpenLocalShell {
                        shell: "powershell".to_string(),
                        title: None,
                    });
                } else if i.key_pressed(egui::Key::W) {
                    if let Some(sid) = self.active_session_id() {
                        actions.push(AppAction::CloseSession(sid));
                    }
                } else if i.key_pressed(egui::Key::B) {
                    actions.push(AppAction::ToggleSidebar);
                } else if i.key_pressed(egui::Key::K) {
                    actions.push(AppAction::OpenCommandPalette);
                } else if i.key_pressed(egui::Key::F) {
                    actions.push(AppAction::OpenSearchOverlay);
                } else if i.key_pressed(egui::Key::Equals) || i.key_pressed(egui::Key::Plus) {
                    actions.push(AppAction::AdjustFontSize(1.0));
                } else if i.key_pressed(egui::Key::Minus) {
                    actions.push(AppAction::AdjustFontSize(-1.0));
                } else if let Some(idx) = ctrl_digit_tab_index(i, self.tabs.len()) {
                    self.active_tab_idx = idx;
                    self.show_home = false;
                    tab_switched = true;
                } else if i.key_pressed(egui::Key::Tab) && self.tabs.len() > 1 {
                    self.active_tab_idx = (self.active_tab_idx + 1) % self.tabs.len();
                    self.show_home = false;
                    tab_switched = true;
                }
            } else if m.ctrl && m.shift && !m.alt {
                if i.key_pressed(egui::Key::D) {
                    actions.push(AppAction::SplitActivePane(SplitDir::Horizontal));
                } else if i.key_pressed(egui::Key::E) {
                    actions.push(AppAction::SplitActivePane(SplitDir::Vertical));
                } else if i.key_pressed(egui::Key::T) {
                    actions.push(AppAction::DuplicateTab(self.active_tab_idx));
                } else if i.key_pressed(egui::Key::Tab) && self.tabs.len() > 1 {
                    self.active_tab_idx = if self.active_tab_idx == 0 {
                        self.tabs.len() - 1
                    } else {
                        self.active_tab_idx - 1
                    };
                    self.show_home = false;
                    tab_switched = true;
                }
            }
        });
        if tab_switched {
            let sid = self.active_session_id();
            self.manager.set_active_session_id(sid);
            self.clear_text_edit_focus(ctx);
        }
    }
}

impl eframe::App for AmsTermApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain_background();
        self.sync_external_sessions();

        for tab in &self.tabs {
            let mut sids = Vec::new();
            tab.root.collect_session_ids(&mut sids);
            for sid in sids {
                if let Some(s) = self.manager.get_session(&sid) {
                    s.terminal.clear_wakeup_pending();
                }
            }
        }

        let settings = self.manager.settings();
        let active_icon_pack = self.icon_override.unwrap_or(settings.icon_pack);
        self.atlas.ensure_loaded_pack(&ctx, active_icon_pack);
        if self.settings_modal.open {
            self.atlas.ensure_previews_loaded(&ctx);
        }
        let active_theme_name = self.theme_override.unwrap_or(settings.theme);
        if self.last_theme != Some(active_theme_name) {
            let t = AppTheme::from_name(active_theme_name);
            t.apply_egui_visuals(&ctx);
            self.last_theme = Some(active_theme_name);
        }
        if self.last_font_family != settings.font_family {
            install_fonts(&ctx, &settings.font_family);
            self.last_font_family = settings.font_family.clone();
        }
        let theme = AppTheme::from_name(active_theme_name);
        self.atlas.set_vector_tint(if theme.is_dark_ui {
            Color32::from_rgb(0xC9, 0xD1, 0xDE)
        } else {
            Color32::from_rgb(0x45, 0x4D, 0x5C)
        });

        if let Some((_, at)) = &self.toast
            && at.elapsed() > Duration::from_millis(3200)
        {
            self.toast = None;
        }

        let mut actions = Vec::new();
        self.handle_global_shortcuts(&ctx, &mut actions);

        // ====================================================================
        // 1. Top bar: brand · tabs · layout · command
        // ====================================================================
        const TAB_STRIP_H: f32 = 46.0;
        let cur_preset = if !self.tabs.is_empty() && !self.show_home {
            let idx = self.active_tab_idx.min(self.tabs.len() - 1);
            Some(self.tabs[idx].root.current_preset())
        } else {
            None
        };

        egui::Panel::top("ams_top_ribbon")
            .exact_size(TAB_STRIP_H)
            .frame(
                egui::Frame::new()
                    .fill(theme.bg_rail)
                    .inner_margin(egui::Margin::symmetric(10, 0)),
            )
            .show(ui, |ui| {
                let bar_rect = ui.max_rect();
                // Brand mark.
                self.atlas.paint_colored(
                    ui.painter(),
                    PixelIcon::Logo,
                    Rect::from_center_size(
                        Pos2::new(bar_rect.left() + 15.0, bar_rect.center().y),
                        Vec2::splat(22.0),
                    ),
                    theme.accent,
                );

                // Right cluster: layout menu + command trigger.
                let wide = bar_rect.width() > 760.0;
                let cmd_w = if wide { 232.0 } else { 36.0 };
                let right_w = 34.0 + 8.0 + cmd_w;
                let right_rect = Rect::from_min_max(
                    Pos2::new(bar_rect.right() - right_w, bar_rect.top()),
                    bar_rect.right_bottom(),
                );
                {
                    let mut rui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(right_rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    rui.spacing_mut().item_spacing.x = 8.0;
                    let layout_active = self.multi_exec
                        || cur_preset.is_some_and(|p| p != LayoutPreset::Single);
                    let layout_resp = chrome_icon_button(
                        &mut rui,
                        &self.atlas,
                        PixelIcon::SplitQuad,
                        "Layout",
                        layout_active,
                        &theme,
                    );
                    egui::Popup::menu(&layout_resp).show(|ui| {
                        ui.set_min_width(228.0);
                        menu_section_label(ui, "Layout", &theme);
                        for (preset, icon, label) in [
                            (LayoutPreset::Single, PixelIcon::SplitSingle, "Single pane"),
                            (LayoutPreset::TwoCols, PixelIcon::SplitH, "Two columns"),
                            (LayoutPreset::TwoRows, PixelIcon::SplitV, "Two rows"),
                            (LayoutPreset::FourGrid, PixelIcon::SplitQuad, "Four-pane grid"),
                        ] {
                            if menu_check_item(
                                ui,
                                &self.atlas,
                                icon,
                                label,
                                cur_preset == Some(preset),
                                &theme,
                            ) {
                                actions.push(AppAction::ApplyLayoutPreset(preset));
                                ui.close();
                            }
                        }
                        ui.separator();
                        if menu_item(
                            ui,
                            &self.atlas,
                            PixelIcon::SplitH,
                            "Split horizontally",
                            Some("Ctrl+Shift+D"),
                            &theme,
                        ) {
                            actions.push(AppAction::SplitActivePane(SplitDir::Horizontal));
                            ui.close();
                        }
                        if menu_item(
                            ui,
                            &self.atlas,
                            PixelIcon::SplitV,
                            "Split vertically",
                            Some("Ctrl+Shift+E"),
                            &theme,
                        ) {
                            actions.push(AppAction::SplitActivePane(SplitDir::Vertical));
                            ui.close();
                        }
                        ui.separator();
                        if menu_check_item(
                            ui,
                            &self.atlas,
                            PixelIcon::MultiExec,
                            "Broadcast to all panes",
                            self.multi_exec,
                            &theme,
                        ) {
                            actions.push(AppAction::ToggleMultiExec);
                            ui.close();
                        }
                    });
                    if wide {
                        let cmd = command_bar_button(&mut rui, &self.atlas, cmd_w, &theme);
                        if cmd.clicked() {
                            actions.push(AppAction::OpenCommandPalette);
                        }
                    } else if chrome_icon_button(
                        &mut rui,
                        &self.atlas,
                        PixelIcon::Search,
                        "Search or run a command (Ctrl+K)",
                        false,
                        &theme,
                    )
                    .clicked()
                    {
                        actions.push(AppAction::OpenCommandPalette);
                    }
                }

                // Tabs live in the bar itself.
                let tab_strip_rect = Rect::from_min_max(
                    Pos2::new(bar_rect.left() + 38.0, bar_rect.top()),
                    Pos2::new(bar_rect.right() - right_w - 12.0, bar_rect.bottom()),
                );
                {
                    let mut strip_ui = ui
                        .new_child(egui::UiBuilder::new().max_rect(tab_strip_rect));
                    let strip_painter = strip_ui.painter().with_clip_rect(tab_strip_rect);
                    let pill_h = 30.0;
                    let pill_radius = CornerRadius::same(9);

                    // ---- Home pill ----
                    let home_w = 36.0;
                    let home_rect = Rect::from_min_size(
                        Pos2::new(
                            (tab_strip_rect.left() + 10.0).round(),
                            (tab_strip_rect.center().y - pill_h * 0.5).round(),
                        ),
                        Vec2::new(home_w, pill_h),
                    );
                    let home_resp = strip_ui
                        .interact(
                            home_rect,
                            egui::Id::unique("ams_home_tab"),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Home");
                    let home_hovered = home_resp.hovered();
                    let home_fill = if self.show_home {
                        theme.bg_panel
                    } else if home_hovered {
                        theme.bg_hover
                    } else {
                        Color32::TRANSPARENT
                    };
                    if home_fill != Color32::TRANSPARENT {
                        strip_painter.rect_filled(home_rect, pill_radius, home_fill);
                    }
                    if self.show_home {
                        strip_painter.rect_filled(
                            Rect::from_min_max(
                                Pos2::new(home_rect.left() + 10.0, home_rect.bottom() + 4.0),
                                Pos2::new(home_rect.right() - 10.0, home_rect.bottom() + 6.0),
                            ),
                            CornerRadius::same(2),
                            theme.accent,
                        );
                    }
                    let home_icon_rect = Rect::from_min_size(
                        Pos2::new(home_rect.left() + 10.0, home_rect.center().y - 7.5),
                        Vec2::splat(15.0),
                    );
                    self.atlas.paint_colored(
                        &strip_painter,
                        PixelIcon::Home,
                        home_icon_rect,
                        if self.show_home {
                            theme.fg_primary
                        } else if home_hovered {
                            theme.fg_primary
                        } else {
                            theme.fg_muted
                        },
                    );
                    if home_resp.clicked() {
                        actions.push(AppAction::ToggleHomeView(!self.show_home));
                    }

                    let scroll_left = home_rect.right() + 8.0;
                    let scroll_right = (tab_strip_rect.right() - 40.0).max(scroll_left);
                    let mut tabs_end_x = scroll_left;
                    let scroll_rect = Rect::from_min_max(
                        Pos2::new(scroll_left, tab_strip_rect.top()),
                        Pos2::new(scroll_right, tab_strip_rect.bottom()),
                    );

                    let mut renaming = self.renaming_tab.take();
                    let mut pending_rename: Option<(u64, String)> = None;
                    let mut pending_reset_title: Option<u64> = None;
                    let mut pending_commit_rename: Option<(u64, String)> = None;
                    let mut tab_to_focus: Option<usize> = None;
                    let mut tab_to_close: Option<usize> = None;

                    if scroll_rect.width() > 8.0 {
                        let mut scroll_ui =
                            strip_ui.new_child(egui::UiBuilder::new().max_rect(scroll_rect));
                        let scroll_out = egui::ScrollArea::horizontal()
                            .id_salt("ams_doc_tabs_scroll")
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                            )
                            .auto_shrink([false, false])
                            .max_width(scroll_rect.width())
                            .max_height(scroll_rect.height())
                            .show(&mut scroll_ui, |ui| {
                                ui.horizontal_centered(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for (idx, tab) in self.tabs.iter().enumerate() {
                                        let is_active =
                                            !self.show_home && idx == self.active_tab_idx;
                                        let sid_opt = tab.active_session_id();
                                        let sess_opt = sid_opt
                                            .as_deref()
                                            .and_then(|s| self.manager.get_session(s));
                                        let leaf_count = tab.root.leaf_count();
                                        let base_title = tab.tab_title(&self.manager);
                                        let custom_title =
                                            self.tab_custom_titles.get(&tab.id).cloned();
                                        let is_custom = custom_title.is_some();
                                        let initial_edit_title = custom_title
                                            .clone()
                                            .unwrap_or_else(|| base_title.clone());
                                        let title =
                                            custom_title.unwrap_or_else(|| base_title.clone());
                                        let display_title = if title.chars().count() > 26 {
                                            let t: String = title.chars().take(25).collect();
                                            format!("{t}…")
                                        } else {
                                            title
                                        };
                                        let proto_icon = match &sess_opt {
                                            Some(s) => icon_for_shell_type(&s.shell_type),
                                            None => PixelIcon::ShellCmd,
                                        };
                                        let ai_live = sess_opt
                                            .as_ref()
                                            .is_some_and(|s| s.is_ai_active_recently());
                                        let is_renaming = renaming
                                            .as_ref()
                                            .is_some_and(|(id, _)| *id == tab.id);

                                        let title_font = FontId::proportional(12.0);
                                        let full_title_w = ui
                                            .painter()
                                            .layout_no_wrap(
                                                display_title.clone(),
                                                title_font.clone(),
                                                theme.fg_primary,
                                            )
                                            .size()
                                            .x;
                                        let title_w = if is_renaming {
                                            132.0
                                        } else {
                                            full_title_w.clamp(22.0, 152.0)
                                        };
                                        let badge_text = if leaf_count > 1 {
                                            Some(format!("{leaf_count}×"))
                                        } else {
                                            None
                                        };
                                        let badge_galley = badge_text.as_ref().map(|b| {
                                            ui.painter().layout_no_wrap(
                                                b.clone(),
                                                FontId::proportional(9.5),
                                                theme.fg_muted,
                                            )
                                        });
                                        let badge_w = badge_galley
                                            .as_ref()
                                            .map(|g| g.size().x + 8.0)
                                            .unwrap_or(0.0);
                                        let ai_w = if ai_live { 12.0 } else { 0.0 };
                                        let gap = 7.0;
                                        let pad_l = 10.0;
                                        let pad_r = 4.0;
                                        let mut tab_w =
                                            pad_l + 15.0 + gap + title_w + 4.0 + 18.0 + pad_r;
                                        if badge_galley.is_some() {
                                            tab_w += 5.0 + badge_w;
                                        }
                                        if ai_live {
                                            tab_w += 5.0 + ai_w;
                                        }

                                        let (alloc_rect, _) = ui.allocate_exact_size(
                                            Vec2::new(tab_w, TAB_STRIP_H),
                                            egui::Sense::hover(),
                                        );
                                        let tab_rect = Rect::from_min_size(
                                            Pos2::new(
                                                alloc_rect.left().round(),
                                                (alloc_rect.center().y - pill_h * 0.5).round(),
                                            ),
                                            Vec2::new(tab_w, pill_h),
                                        );
                                        let tab_resp = ui
                                            .interact(
                                                tab_rect,
                                                egui::Id::unique(("ams_tab", tab.id)),
                                                egui::Sense::click(),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                                        let hovered = tab_resp.hovered();
                                        let painter = ui.painter().with_clip_rect(
                                            ui.clip_rect().intersect(scroll_rect),
                                        );

                                        let tab_fill = if is_active {
                                            theme.bg_panel
                                        } else if hovered {
                                            theme.bg_hover
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        if tab_fill != Color32::TRANSPARENT {
                                            painter.rect_filled(
                                                tab_rect,
                                                pill_radius,
                                                tab_fill,
                                            );
                                        }
                                        if is_active {
                                            painter.rect_filled(
                                                Rect::from_min_max(
                                                    Pos2::new(
                                                        tab_rect.left() + 12.0,
                                                        tab_rect.bottom() + 4.0,
                                                    ),
                                                    Pos2::new(
                                                        tab_rect.right() - 12.0,
                                                        tab_rect.bottom() + 6.0,
                                                    ),
                                                ),
                                                CornerRadius::same(2),
                                                theme.accent,
                                            );
                                        }

                                        let content_cy = tab_rect.center().y;
                                        let title_col = if is_active || hovered {
                                            theme.fg_primary
                                        } else {
                                            theme.fg_muted
                                        };

                                        let icon_rect = Rect::from_min_size(
                                            Pos2::new(
                                                (tab_rect.left() + pad_l).round(),
                                                (content_cy - 7.5).round(),
                                            ),
                                            Vec2::splat(15.0),
                                        );
                                        self.atlas.paint_colored(
                                            &painter,
                                            proto_icon,
                                            icon_rect,
                                            if is_active {
                                                theme.fg_primary
                                            } else {
                                                theme.fg_muted
                                            },
                                        );
                                        let mut x = icon_rect.right() + gap;

                                        if is_renaming {
                                            let edit_id = tab_rename_id(tab.id);
                                            let edit_w = (title_w + 8.0).min(
                                                tab_rect.right() - x - 26.0,
                                            );
                                            let edit_rect = Rect::from_min_size(
                                                Pos2::new(
                                                    x.round(),
                                                    (content_cy - 11.0).round(),
                                                ),
                                                Vec2::new(edit_w.max(72.0), 22.0),
                                            );
                                            let mut commit_now: Option<String> = None;
                                            let mut cancel_now = false;
                                            if let Some((_, buf)) = renaming.as_mut() {
                                                let edit_frame = egui::Frame::new()
                                                    .fill(theme.bg_rail)
                                                    .stroke(Stroke::new(1.0, theme.accent))
                                                    .corner_radius(CornerRadius::same(7))
                                                    .inner_margin(egui::Margin::symmetric(6, 1));
                                                let edit_resp = ui.place(
                                                    edit_rect,
                                                    egui::TextEdit::singleline(buf)
                                                        .id(edit_id)
                                                        .font(FontId::proportional(12.0))
                                                        .text_color(theme.fg_primary)
                                                        .frame(edit_frame)
                                                        .margin(egui::Margin::symmetric(4, 1))
                                                        .desired_width(edit_w.max(72.0)),
                                                );
                                                let enter_pressed = ui.input(|i| {
                                                    i.key_pressed(egui::Key::Enter)
                                                });
                                                let escape_pressed = ui.input(|i| {
                                                    i.key_pressed(egui::Key::Escape)
                                                });
                                                if escape_pressed {
                                                    cancel_now = true;
                                                } else if enter_pressed || edit_resp.lost_focus() {
                                                    commit_now = Some(buf.trim().to_string());
                                                }
                                            }
                                            if cancel_now {
                                                ui.ctx()
                                                    .memory_mut(|m| m.surrender_focus(edit_id));
                                                renaming = None;
                                            } else if let Some(trimmed) = commit_now {
                                                pending_commit_rename =
                                                    Some((tab.id, trimmed));
                                                renaming = None;
                                            }
                                        } else {
                                            let title_galley = painter.layout_no_wrap(
                                                display_title,
                                                title_font,
                                                title_col,
                                            );
                                            let title_pos = Pos2::new(
                                                x.round(),
                                                (content_cy - title_galley.size().y * 0.5).round(),
                                            );
                                            let title_clip = Rect::from_min_max(
                                                Pos2::new(x, tab_rect.top() + 3.0),
                                                Pos2::new(x + title_w, tab_rect.bottom()),
                                            );
                                            painter
                                                .with_clip_rect(
                                                    title_clip.intersect(painter.clip_rect()),
                                                )
                                                .galley(title_pos, title_galley, title_col);
                                        }
                                        x += title_w;

                                        if let Some(badge_galley) = badge_galley {
                                            x += 5.0;
                                            let badge_pill = Rect::from_min_max(
                                                Pos2::new(
                                                    x.round(),
                                                    (content_cy - 7.0).round(),
                                                ),
                                                Pos2::new(
                                                    (x + badge_w).round(),
                                                    (content_cy + 7.0).round(),
                                                ),
                                            );
                                            painter.rect_filled(
                                                badge_pill,
                                                CornerRadius::same(6),
                                                with_alpha(theme.fg_muted, 0.16),
                                            );
                                            painter.galley(
                                                Pos2::new(
                                                    (x + 4.0).round(),
                                                    (content_cy
                                                        - badge_galley.size().y * 0.5)
                                                        .round(),
                                                ),
                                                badge_galley,
                                                theme.fg_muted,
                                            );
                                            x += badge_w;
                                        }

                                        if ai_live {
                                            x += 5.0;
                                            self.atlas.paint_colored(
                                                &painter,
                                                PixelIcon::AiSpark,
                                                Rect::from_min_size(
                                                    Pos2::new(
                                                        x.round(),
                                                        (content_cy - 6.0).round(),
                                                    ),
                                                    Vec2::splat(12.0),
                                                ),
                                                theme.accent,
                                            );
                                        }

                                        let close_rect = Rect::from_min_size(
                                            Pos2::new(
                                                (tab_rect.right() - pad_r - 18.0).round(),
                                                (content_cy - 9.0).round(),
                                            ),
                                            Vec2::splat(18.0),
                                        );
                                        let close_resp = ui
                                            .interact(
                                                close_rect,
                                                egui::Id::unique(("ams_tab_close", tab.id)),
                                                egui::Sense::click(),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                                        let over_close = close_resp.hovered();
                                        if over_close {
                                            painter.rect_filled(
                                                close_rect,
                                                CornerRadius::same(6),
                                                theme.bg_hover,
                                            );
                                        }
                                        if close_resp.clicked() {
                                            tab_to_close = Some(idx);
                                        }
                                        self.atlas.paint_colored(
                                            &painter,
                                            PixelIcon::Close,
                                            Rect::from_center_size(
                                                close_rect.center(),
                                                Vec2::splat(11.0),
                                            ),
                                            if over_close {
                                                theme.fg_primary
                                            } else if is_active {
                                                theme.fg_muted
                                            } else {
                                                with_alpha(theme.fg_muted, 0.65)
                                            },
                                        );

                                        if !over_close && !is_renaming {
                                            if tab_resp.clicked() {
                                                tab_to_focus = Some(idx);
                                            }
                                            if tab_resp.double_clicked() {
                                                tab_to_focus = Some(idx);
                                                pending_rename = Some((
                                                    tab.id,
                                                    initial_edit_title.clone(),
                                                ));
                                            }
                                            if tab_resp.middle_clicked() {
                                                tab_to_close = Some(idx);
                                            }
                                        }

                                        tab_resp.context_menu(|ui| {
                                            ui.set_min_width(190.0);
                                            if ui.button("Duplicate Tab").clicked() {
                                                actions.push(AppAction::DuplicateTab(idx));
                                                ui.close();
                                            }
                                            if ui.button("Rename Tab").clicked() {
                                                tab_to_focus = Some(idx);
                                                pending_rename = Some((
                                                    tab.id,
                                                    initial_edit_title.clone(),
                                                ));
                                                ui.close();
                                            }
                                            if is_custom
                                                && ui.button("Reset Tab Name").clicked()
                                            {
                                                pending_reset_title = Some(tab.id);
                                                ui.close();
                                            }
                                            ui.separator();
                                            if ui.button("Split Horizontal").clicked() {
                                                tab_to_focus = Some(idx);
                                                actions.push(AppAction::SplitActivePane(
                                                    SplitDir::Horizontal,
                                                ));
                                                ui.close();
                                            }
                                            if ui.button("Split Vertical").clicked() {
                                                tab_to_focus = Some(idx);
                                                actions.push(AppAction::SplitActivePane(
                                                    SplitDir::Vertical,
                                                ));
                                                ui.close();
                                            }
                                            ui.separator();
                                            if ui.button("Close Other Tabs").clicked() {
                                                actions.push(AppAction::CloseOtherTabs(idx));
                                                ui.close();
                                            }
                                            if ui.button("Close Tab").clicked() {
                                                tab_to_close = Some(idx);
                                                ui.close();
                                            }
                                        });
                                    }
                                });
                            });
                        tabs_end_x = scroll_rect.left()
                            + scroll_out.content_size.x.min(scroll_rect.width());
                    }
                    let plus_rect = Rect::from_min_size(
                        Pos2::new(
                            (tabs_end_x + 6.0).round(),
                            (tab_strip_rect.center().y - 14.0).round(),
                        ),
                        Vec2::splat(28.0),
                    );

                    // Apply rename / reset events.
                    if let Some(id) = pending_reset_title {
                        self.tab_custom_titles.remove(&id);
                    }
                    if let Some((id, title)) = pending_commit_rename {
                        if title.is_empty() {
                            self.tab_custom_titles.remove(&id);
                        } else {
                            self.tab_custom_titles.insert(id, title);
                        }
                    }
                    self.renaming_tab = renaming;
                    if let Some((id, title)) = pending_rename {
                        self.renaming_tab = Some((id, title));
                        strip_ui
                            .ctx()
                            .memory_mut(|m| m.request_focus(tab_rename_id(id)));
                    }

                    if let Some(idx) = tab_to_focus {
                        self.active_tab_idx = idx;
                        self.show_home = false;
                        let sid = self.active_session_id();
                        self.manager.set_active_session_id(sid);
                        if self.renaming_tab.is_none() {
                            self.clear_text_edit_focus(strip_ui.ctx());
                        }
                    }
                    if let Some(idx) = tab_to_close {
                        self.close_tab(idx);
                    }

                    // ---- '+' new tab menu trigger ----
                    let plus_resp = strip_ui
                        .interact(
                            plus_rect,
                            egui::Id::unique("ams_tab_plus_btn"),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("New tab");
                    let plus_hovered = plus_resp.hovered();
                    if plus_hovered {
                        strip_painter.rect_filled(
                            plus_rect,
                            CornerRadius::same(8),
                            theme.bg_hover,
                        );
                    }
                    let plus_col = if plus_hovered {
                        theme.fg_primary
                    } else {
                        theme.fg_muted
                    };
                    let plus_center = plus_rect.center();
                    let arm = 4.5;
                    strip_painter.line_segment(
                        [
                            Pos2::new(plus_center.x - arm, plus_center.y),
                            Pos2::new(plus_center.x + arm, plus_center.y),
                        ],
                        Stroke::new(1.5, plus_col),
                    );
                    strip_painter.line_segment(
                        [
                            Pos2::new(plus_center.x, plus_center.y - arm),
                            Pos2::new(plus_center.x, plus_center.y + arm),
                        ],
                        Stroke::new(1.5, plus_col),
                    );
                    let _ = egui::Popup::menu(&plus_resp).show(|ui| {
                        ui.set_min_width(220.0);
                        menu_section_label(ui, "New tab", &theme);
                        for sh in &self.shells {
                            if menu_item(
                                ui,
                                &self.atlas,
                                icon_for_shell_type(&sh.shell_type),
                                &sh.label,
                                None,
                                &theme,
                            ) {
                                actions.push(AppAction::OpenLocalShell {
                                    shell: sh.id.clone(),
                                    title: Some(sh.label.clone()),
                                });
                                ui.close();
                            }
                        }
                        ui.separator();
                        if menu_item(
                            ui,
                            &self.atlas,
                            PixelIcon::SshServer,
                            "SSH Session…",
                            None,
                            &theme,
                        ) {
                            actions.push(AppAction::OpenSessionEditor(None));
                            ui.close();
                        }
                    });
                }
            });

        // ====================================================================
        // 2. Bottom bar: readouts (left/right) + floating dock (centre)
        // ====================================================================
        egui::Panel::bottom("ams_status_bar")
            .exact_size(58.0)
            .frame(
                egui::Frame::new()
                    .fill(theme.bg_rail)
                    .inner_margin(egui::Margin::symmetric(14, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    if let Some(sid) = self.active_session_id()
                        && let Some(sess) = self.manager.get_session(&sid)
                    {
                        let (cols, rows) = sess.terminal.dimensions();
                        let tunnel_count = sess
                            .tunnels()
                            .map(|t| t.list_tunnels().len())
                            .unwrap_or(0);
                        let (ic_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(15.0), egui::Sense::hover());
                        self.atlas.paint_colored(
                            ui.painter(),
                            icon_for_shell_type(&sess.shell_type),
                            ic_rect,
                            theme.fg_muted,
                        );
                        ui.label(
                            RichText::new(sess.shell_type.display_name())
                                .size(11.5)
                                .color(theme.fg_primary),
                        );
                        status_separator(ui, &theme);
                        ui.label(
                            RichText::new(format!("{cols} × {rows}"))
                                .size(11.0)
                                .monospace()
                                .color(theme.fg_muted),
                        );
                        if tunnel_count > 0 {
                            status_separator(ui, &theme);
                            let (tn_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(14.0), egui::Sense::hover());
                            self.atlas.paint_colored(
                                ui.painter(),
                                PixelIcon::Tunnel,
                                tn_rect,
                                theme.status_ok,
                            );
                            ui.label(
                                RichText::new(format!("{tunnel_count} tunnel(s)"))
                                    .size(11.0)
                                    .color(theme.status_ok),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new("Home")
                                .size(11.5)
                                .color(theme.fg_muted),
                        );
                    }

                    let split_leaf_count = if self.show_home {
                        0
                    } else {
                        self.tabs
                            .get(self.active_tab_idx)
                            .map(|t| t.root.leaf_count())
                            .unwrap_or(0)
                    };
                    if split_leaf_count > 1 {
                        status_separator(ui, &theme);
                        ui.label(
                            RichText::new(format!("{split_leaf_count} panes"))
                                .size(11.0)
                                .color(theme.fg_muted),
                        );
                    }

                    if self.multi_exec {
                        status_separator(ui, &theme);
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
                        ui.painter().circle_filled(rect.center(), 3.0, theme.status_warn);
                        ui.label(
                            RichText::new("Broadcast on")
                                .size(11.0)
                                .color(theme.status_warn),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        // Appearance menu
                        let appearance_resp = status_button(
                            ui,
                            Some(&self.atlas),
                            Some(PixelIcon::Settings),
                            active_theme_name.label(),
                            Some(theme.accent),
                            false,
                            &theme,
                        )
                        .on_hover_text("Appearance — themes and icon packs");
                        egui::Popup::menu(&appearance_resp).show(|ui| {
                            ui.set_min_width(236.0);
                            egui::ScrollArea::vertical()
                                .id_salt("ams_status_appearance_scroll")
                                .max_height(420.0)
                                .show(ui, |ui| {
                                    menu_section_label(
                                        ui,
                                        &format!("Theme · {}", ThemeName::ALL.len()),
                                        &theme,
                                    );
                                    for th in ThemeName::ALL {
                                        let is_cur = th == active_theme_name;
                                        if appearance_theme_item(ui, th, is_cur, &theme) {
                                            actions.push(AppAction::SwitchTheme(th));
                                            ui.close();
                                        }
                                    }
                                    ui.add_space(4.0);
                                    ui.separator();
                                    menu_section_label(
                                        ui,
                                        &format!("Icon style · {}", IconPack::ALL.len()),
                                        &theme,
                                    );
                                    for pack in IconPack::ALL {
                                        let is_pack = active_icon_pack == pack;
                                        if menu_check_item(
                                            ui,
                                            &self.atlas,
                                            PixelIcon::Logo,
                                            pack.label(),
                                            is_pack,
                                            &theme,
                                        ) {
                                            actions.push(AppAction::SwitchIconPack(pack));
                                            ui.close();
                                        }
                                    }
                                });
                        });
                        if appearance_resp.secondary_clicked() {
                            actions.push(AppAction::CycleTheme);
                        }

                        v_divider(ui, 14.0, theme.border);

                        // Zoom controls
                        if status_mini_button(ui, "+", "Zoom in", &theme).clicked() {
                            actions.push(AppAction::AdjustFontSize(1.0));
                        }
                        ui.label(
                            RichText::new(format!("{:.0} pt", settings.font_size))
                                .size(11.0)
                                .monospace()
                                .color(theme.fg_muted),
                        );
                        if status_mini_button(ui, "−", "Zoom out", &theme).clicked() {
                            actions.push(AppAction::AdjustFontSize(-1.0));
                        }

                        v_divider(ui, 14.0, theme.border);

                        // MCP permission menu
                        let perm = self.manager.permission_mode();
                        let dot_col = match perm {
                            AgentPermissionMode::FullAccess => theme.status_ok,
                            AgentPermissionMode::ReadOnly => theme.status_warn,
                            AgentPermissionMode::Paused => theme.status_err,
                        };
                        let mcp_label = if self.agent_port > 0 {
                            format!("MCP :{}", self.agent_port)
                        } else {
                            "MCP off".to_string()
                        };
                        let mcp_resp = status_button(
                            ui,
                            Some(&self.atlas),
                            Some(PixelIcon::AiRobot),
                            &mcp_label,
                            Some(dot_col),
                            false,
                            &theme,
                        )
                        .on_hover_text("Agent permissions and AI Hub");
                        egui::Popup::menu(&mcp_resp).show(|ui| {
                            ui.set_min_width(236.0);
                            menu_section_label(ui, "Agent permissions", &theme);
                            for mode in [
                                AgentPermissionMode::FullAccess,
                                AgentPermissionMode::ReadOnly,
                                AgentPermissionMode::Paused,
                            ] {
                                if menu_check_item(
                                    ui,
                                    &self.atlas,
                                    PixelIcon::AiRobot,
                                    mode.label(),
                                    perm == mode,
                                    &theme,
                                ) {
                                    actions.push(AppAction::SetPermissionMode(mode));
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if menu_item(
                                ui,
                                &self.atlas,
                                PixelIcon::AiRobot,
                                "Open AI Hub",
                                None,
                                &theme,
                            ) {
                                actions.push(AppAction::SelectSidebarTab(SidebarTab::AiHub));
                                ui.close();
                            }
                        });
                    });
                });
            });

        // ====================================================================
        // 3. Sessions island (left)
        // ====================================================================
        if self.sidebar_visible {
            let active_sid = self.active_session_id();
            egui::Panel::left("ams_sidebar_drawer")
                .resizable(true)
                .default_size(settings.sidebar_width)
                .min_size(240.0)
                .max_size(440.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme.bg_rail)
                        .inner_margin(egui::Margin {
                            left: 10,
                            right: 2,
                            top: 0,
                            bottom: 0,
                        }),
                )
                .show(ui, |ui| {
                    island_frame(&theme).show(ui, |ui| {
                        ui.set_min_height(ui.available_height());
                        render_sidebar_drawer(
                            ui,
                            &self.atlas,
                            &mut self.sidebar,
                            &self.manager,
                            &self.shells,
                            active_sid.as_deref(),
                            self.agent_port,
                            &theme,
                            &mut actions,
                        );
                    });
                });
        }

        // ====================================================================
        // 4. Files island (right) — SFTP next to the terminal
        // ====================================================================
        if self.sftp_visible {
            let active_sid = self.active_session_id();
            egui::Panel::right("ams_sftp_island")
                .resizable(true)
                .default_size(360.0)
                .min_size(280.0)
                .max_size(640.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme.bg_rail)
                        .inner_margin(egui::Margin {
                            left: 2,
                            right: 10,
                            top: 0,
                            bottom: 0,
                        }),
                )
                .show(ui, |ui| {
                    island_frame(&theme).show(ui, |ui| {
                        ui.set_min_height(ui.available_height());
                        render_sftp_island(
                            ui,
                            &self.atlas,
                            &mut self.sidebar,
                            &self.manager,
                            active_sid.as_deref(),
                            &theme,
                            &mut actions,
                        );
                    });
                });
        }

        // ====================================================================
        // 5. Central workspace: terminal screens / Home
        // ====================================================================
        let modal_open = self.session_editor.is_some()
            || self.snippet_editor.is_some()
            || self.command_palette.open
            || self.settings_modal.open
            || self.sidebar.sftp.preview.is_some();

        let mut toast_anchor: Option<Pos2> = None;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme.bg_rail)
                    .inner_margin(egui::Margin {
                        left: 8,
                        right: 8,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let content_rect = ui.available_rect_before_wrap();
                toast_anchor = Some(content_rect.max - Vec2::new(14.0, 14.0));
                if self.show_home || self.tabs.is_empty() {
                    ui.painter().rect_filled(content_rect, CornerRadius::same(14), theme.bg_terminal);
                    ui.painter().rect_stroke(
                        content_rect.shrink(0.5),
                        CornerRadius::same(14),
                        Stroke::new(1.0, theme.border),
                        egui::StrokeKind::Inside,
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                        render_home_dashboard(
                            ui,
                            &self.atlas,
                            &self.manager,
                            &self.shells,
                            &mut self.sidebar.quick_connect,
                            self.agent_port,
                            &theme,
                            &mut actions,
                        );
                    });
                    return;
                }

                let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                let mut leaves = Vec::new();
                let mut salt = 0u64;
                let active_pane_id = self.tabs[tab_idx].active_pane;
                self.tabs[tab_idx].root.layout_leaves(
                    ui,
                    content_rect,
                    theme.bg_rail,
                    theme.accent,
                    &mut leaves,
                    &mut salt,
                );

                let is_split = leaves.len() > 1;
                let all_tab_sids: Vec<SessionId> =
                    leaves.iter().filter_map(|(_, s, _)| s.clone()).collect();

                let allow_kbd = !modal_open
                    && !self.search_overlay.open
                    && self.renaming_tab.is_none()
                    && !egui::Popup::is_any_open(ui.ctx());

                let mut newly_focused_pane = None;
                let mut active_pane_rect = content_rect;

                for (pid, sid_opt, rect) in leaves {
                    let is_focused = pid == active_pane_id;
                    if is_focused {
                        active_pane_rect = rect;
                    }
                    let Some(sid) = sid_opt else {
                        ui.painter().rect_filled(rect, 0.0, theme.bg_terminal);
                        continue;
                    };
                    let Some(sess) = self.manager.get_session(&sid) else {
                        continue;
                    };
                    let view = self.pane_views.entry(sid.clone()).or_default();
                    let matches_slice = if is_focused && self.search_overlay.open {
                        self.search_overlay.matches.as_slice()
                    } else {
                        &[]
                    };
                    let active_match = if is_focused && self.search_overlay.open {
                        self.search_overlay.active_idx
                    } else {
                        None
                    };

                    let opts = TerminalPaneOpts {
                        pane_id: pid,
                        is_split,
                        font_size: settings.font_size,
                        is_focused,
                        multi_exec_active: self.multi_exec && is_split,
                        search_matches: matches_slice,
                        active_search_idx: active_match,
                        copy_on_select: settings.copy_on_select,
                        right_click_paste: settings.right_click_paste,
                        allow_keyboard_capture: allow_kbd,
                    };

                    let wres = render_terminal_pane(
                        ui,
                        rect,
                        &self.atlas,
                        &sess,
                        view,
                        &theme,
                        opts,
                        &mut actions,
                    );

                    if wres.clicked {
                        newly_focused_pane = Some((pid, sid.clone()));
                    }
                    if let Some(txt) = wres.copied_text {
                        self.copy_to_clipboard(&txt, Some("Copied to clipboard"));
                    }
                    if let Some(url) = wres.open_url {
                        ctx.open_url(egui::OpenUrl::new_tab(url));
                    }
                    if let Some((cols, rows)) = wres.resized_to {
                        let s_clone = sess.clone();
                        self.runtime.spawn(async move {
                            let _ = s_clone.resize(cols, rows).await;
                        });
                    }
                    if wres.paste_requested
                        && let Some(clip) = self.read_clipboard()
                        && !clip.is_empty()
                    {
                        let targets = if self.multi_exec {
                            all_tab_sids.clone()
                        } else {
                            vec![sid.clone()]
                        };
                        for target_sid in targets {
                            if let Some(ts) = self.manager.get_session(&target_sid) {
                                let bytes = clip.as_bytes().to_vec();
                                self.runtime.spawn(async move {
                                    let _ = ts.send_bytes(&bytes).await;
                                });
                            }
                        }
                    }
                    if !wres.bytes_to_send.is_empty() {
                        let targets = if self.multi_exec {
                            all_tab_sids.clone()
                        } else {
                            vec![sid.clone()]
                        };
                        for target_sid in targets {
                            if let Some(ts) = self.manager.get_session(&target_sid) {
                                let bytes = wres.bytes_to_send.clone();
                                self.runtime.spawn(async move {
                                    let _ = ts.send_bytes(&bytes).await;
                                });
                            }
                        }
                    }
                }

                if let Some((pid, sid)) = newly_focused_pane {
                    self.tabs[tab_idx].active_pane = pid;
                    self.manager.set_active_session_id(Some(sid));
                }

                let active_sess = self
                    .active_session_id()
                    .and_then(|id| self.manager.get_session(&id));
                render_search_overlay(
                    ui,
                    active_pane_rect,
                    &mut self.search_overlay,
                    active_sess.as_ref(),
                    &theme,
                );
            });

        // ====================================================================
        // 6. Floating dock
        // ====================================================================
        render_dock(
            &ctx,
            &self.atlas,
            DockState {
                sidebar_visible: self.sidebar_visible,
                sidebar_tab: self.sidebar.active_tab,
                sftp_visible: self.sftp_visible,
                multi_exec: self.multi_exec,
            },
            &theme,
            &mut actions,
        );

        // Floating toast pill anchored bottom-right of the workspace content.
        if let Some(anchor) = toast_anchor
            && let Some((msg, at)) = &self.toast
        {
            let elapsed = at.elapsed().as_secs_f32();
            let total = 3.2_f32;
            if elapsed < total {
                let fade = 0.4_f32;
                let remaining = total - elapsed;
                let alpha = if remaining < fade {
                    (remaining / fade).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                render_toast_pill(&ctx, anchor, msg, alpha, &theme);
            }
        }

        // ====================================================================
        // 6. Floating Modals
        // ====================================================================
        render_session_editor_modal(
            &ctx,
            &self.atlas,
            &mut self.session_editor,
            &self.shells,
            &theme,
            &mut actions,
        );
        render_snippet_editor_modal(
            &ctx,
            &self.atlas,
            &mut self.snippet_editor,
            &theme,
            &mut actions,
        );
        render_command_palette(
            &ctx,
            &self.atlas,
            &mut self.command_palette,
            &self.manager,
            &self.shells,
            &theme,
            &mut actions,
        );
        render_settings_modal(
            &ctx,
            &mut self.settings_modal,
            &self.manager,
            &self.atlas,
            &mut actions,
        );
        render_sftp_preview_modal(&ctx, &mut self.sidebar.sftp.preview, &theme, &mut actions);

        self.process_actions(actions, &ctx);
        self.sync_sftp_follow(&ctx);

        let mut next_repaint: Option<Duration> = None;
        if self.toast.is_some()
            || self
                .manager
                .list_sessions()
                .iter()
                .any(|s| s.ai_active_recently)
        {
            next_repaint = Some(Duration::from_millis(500));
        }
        if let Some((_, at)) = &self.toast {
            let total = Duration::from_millis(3200);
            let fade = Duration::from_millis(400);
            let elapsed = at.elapsed();
            if elapsed < total {
                let remaining = total - elapsed;
                let wait = if remaining <= fade {
                    Duration::from_millis(16)
                } else {
                    remaining - fade
                };
                next_repaint = Some(match next_repaint {
                    Some(current) => current.min(wait),
                    None => wait,
                });
            }
        }
        if let Some(wait) = next_repaint {
            ctx.request_repaint_after(wait);
        }
    }

    fn on_exit(&mut self) {
        if let Some(cb) = self.on_exit_cb.take() {
            cb();
        }
        let mgr = self.manager.clone();
        self.runtime.block_on(async move {
            mgr.close_all_sessions().await;
        });
        ams_core::runtime_info::remove_runtime_info();
    }
}

pub(crate) fn shorten_windows_title(raw: &str, base: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.ends_with("powershell.exe") {
        return "PowerShell".to_string();
    }
    if lower.ends_with("pwsh.exe") {
        return "PowerShell 7".to_string();
    }
    if lower.ends_with("cmd.exe") {
        return "Command Prompt".to_string();
    }
    if lower.ends_with("bash.exe") {
        return "Git Bash".to_string();
    }
    if (raw.contains(":\\") || raw.contains('/'))
        && let Some(file_name) = raw.rsplit(['\\', '/']).next()
        && !file_name.is_empty()
    {
        return file_name.to_string();
    }
    if raw.trim().is_empty() {
        base.to_string()
    } else {
        raw.to_string()
    }
}

fn set_pane_session(node: &mut PaneNode, target_pane: PaneId, sid: SessionId) -> bool {
    match node {
        PaneNode::Leaf { id, session_id } if *id == target_pane => {
            *session_id = Some(sid);
            true
        }
        PaneNode::Leaf { .. } => false,
        PaneNode::Split { first, second, .. } => {
            set_pane_session(first, target_pane, sid.clone())
                || set_pane_session(second, target_pane, sid)
        }
    }
}

fn parse_quick_connect(spec: &str) -> Option<OpenSshRequest> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (username, host_port) = if let Some((u, rest)) = trimmed.split_once('@') {
        (u.trim().to_string(), rest.trim())
    } else {
        (
            std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .unwrap_or_else(|_| "root".to_string()),
            trimmed,
        )
    };
    let (host, port) = if let Some((h, p)) = host_port.rsplit_once(':')
        && let Ok(port_num) = p.parse::<u16>()
    {
        (h.trim().to_string(), port_num)
    } else {
        (host_port.to_string(), 22)
    };
    if host.is_empty() {
        return None;
    }
    Some(OpenSshRequest {
        saved_id: None,
        host: Some(host),
        port: Some(port),
        username: Some(username),
        password: None,
        key_path: None,
        passphrase: None,
        auth_method: None,
        cols: None,
        rows: None,
        title: None,
        strict_host_key: None,
    })
}

fn ctrl_digit_tab_index(input: &egui::InputState, tab_count: usize) -> Option<usize> {
    if tab_count == 0 {
        return None;
    }
    const DIGIT_KEYS: [(egui::Key, usize); 9] = [
        (egui::Key::Num1, 1),
        (egui::Key::Num2, 2),
        (egui::Key::Num3, 3),
        (egui::Key::Num4, 4),
        (egui::Key::Num5, 5),
        (egui::Key::Num6, 6),
        (egui::Key::Num7, 7),
        (egui::Key::Num8, 8),
        (egui::Key::Num9, 9),
    ];
    let digit = DIGIT_KEYS
        .iter()
        .find_map(|(key, digit)| input.key_pressed(*key).then_some(*digit))?;
    if digit == 9 {
        if tab_count > 9 {
            Some(tab_count - 1)
        } else if tab_count > 8 {
            Some(8)
        } else {
            None
        }
    } else if tab_count > digit - 1 {
        Some(digit - 1)
    } else {
        None
    }
}

struct DockState {
    sidebar_visible: bool,
    sidebar_tab: SidebarTab,
    sftp_visible: bool,
    multi_exec: bool,
}

fn island_frame(theme: &AppTheme) -> egui::Frame {
    egui::Frame::new()
        .fill(theme.bg_panel)
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0, theme.border.gamma_multiply(0.85)))
        .inner_margin(egui::Margin::same(12))
}

fn dock_button(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    tooltip: &str,
    active: bool,
    theme: &AppTheme,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(42.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, CornerRadius::same(14), with_alpha(theme.fg_primary, 0.10));
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(14), with_alpha(theme.fg_primary, 0.06));
    }
    let col = if active || hovered {
        theme.fg_primary
    } else {
        theme.fg_muted
    };
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_center_size(rect.center(), Vec2::splat(20.0)),
        col,
    );
    if active {
        painter.circle_filled(
            Pos2::new(rect.center().x, rect.bottom() - 4.0),
            2.0,
            theme.accent,
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn render_dock(
    ctx: &egui::Context,
    atlas: &PixelIconAtlas,
    st: DockState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    egui::Area::new(egui::Id::unique("ams_dock"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -8.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(with_alpha(theme.bg_surface, 0.94))
                .corner_radius(CornerRadius::same(20))
                .stroke(Stroke::new(1.0, theme.fg_primary.gamma_multiply(0.12)))
                .shadow(egui::Shadow {
                    offset: [0, 10],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(if theme.is_dark_ui { 150 } else { 50 }),
                })
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let tabs = [
                            (SidebarTab::Sessions, PixelIcon::SshServer, "Sessions & hosts · Ctrl+B"),
                        ];
                        for (tab, icon, tip) in tabs {
                            let active = st.sidebar_visible && st.sidebar_tab == tab;
                            if dock_button(ui, atlas, icon, tip, active, theme).clicked() {
                                actions.push(if active {
                                    AppAction::ToggleSidebar
                                } else {
                                    AppAction::SelectSidebarTab(tab)
                                });
                            }
                        }
                        if dock_button(
                            ui,
                            atlas,
                            PixelIcon::Sftp,
                            "Files (SFTP) next to the terminal",
                            st.sftp_visible,
                            theme,
                        )
                        .clicked()
                        {
                            actions.push(AppAction::ToggleSftpPanel);
                        }
                        let tabs = [
                            (SidebarTab::Snippets, PixelIcon::Snippets, "Snippets & macros"),
                            (SidebarTab::Tunnels, PixelIcon::Tunnel, "SSH tunnels"),
                            (SidebarTab::AiHub, PixelIcon::AiRobot, "AI Hub & MCP"),
                        ];
                        for (tab, icon, tip) in tabs {
                            let active = st.sidebar_visible && st.sidebar_tab == tab;
                            if dock_button(ui, atlas, icon, tip, active, theme).clicked() {
                                actions.push(if active {
                                    AppAction::ToggleSidebar
                                } else {
                                    AppAction::SelectSidebarTab(tab)
                                });
                            }
                        }
                        ui.add_space(2.0);
                        v_divider(ui, 22.0, theme.fg_muted.gamma_multiply(0.5));
                        ui.add_space(2.0);
                        if dock_button(
                            ui,
                            atlas,
                            PixelIcon::MultiExec,
                            "Broadcast typing to all panes",
                            st.multi_exec,
                            theme,
                        )
                        .clicked()
                        {
                            actions.push(AppAction::ToggleMultiExec);
                        }
                        if dock_button(ui, atlas, PixelIcon::Settings, "Settings", false, theme)
                            .clicked()
                        {
                            actions.push(AppAction::OpenSettingsModal);
                        }
                    });
                });
        });
}

fn tab_rename_id(tab_id: u64) -> egui::Id {
    egui::Id::unique(("ams_tab_rename", tab_id))
}

fn with_alpha(color: Color32, alpha: f32) -> Color32 {
    let a = (color.a() as f32 * alpha.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}

fn v_divider(ui: &mut egui::Ui, height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, height), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, color.gamma_multiply(0.75));
}

fn chrome_icon_button(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    tooltip: &str,
    active: bool,
    theme: &AppTheme,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::splat(32.0), egui::Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(9);
    let painter = ui.painter();
    if active {
        painter.rect_filled(
            rect,
            radius,
            theme.accent.gamma_multiply(if theme.is_dark_ui { 0.22 } else { 0.14 }),
        );
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, theme.accent.gamma_multiply(0.45)),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        painter.rect_filled(rect, radius, theme.bg_hover);
    }
    let icon_col = if active {
        theme.accent
    } else if hovered {
        theme.fg_primary
    } else {
        theme.fg_muted
    };
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_center_size(rect.center(), Vec2::splat(17.0)),
        icon_col,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn command_bar_button(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    width: f32,
    theme: &AppTheme,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, 32.0), egui::Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(9);
    let painter = ui.painter();
    let fill = if hovered { theme.bg_hover } else { theme.bg_surface };
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(
            1.0,
            if hovered {
                theme.accent.gamma_multiply(0.55)
            } else {
                theme.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    let icon_col = if hovered { theme.fg_primary } else { theme.fg_muted };
    atlas.paint_colored(
        painter,
        PixelIcon::Search,
        Rect::from_min_size(
            Pos2::new(rect.left() + 11.0, rect.center().y - 7.5),
            Vec2::splat(15.0),
        ),
        icon_col,
    );
    let key_label = "Ctrl K";
    let key_galley = painter.layout_no_wrap(
        key_label.to_string(),
        FontId::monospace(10.0),
        Color32::WHITE,
    );
    let key_w = key_galley.size().x + 12.0;
    let key_rect = Rect::from_min_size(
        Pos2::new(rect.right() - 8.0 - key_w, rect.center().y - 9.5),
        Vec2::new(key_w, 19.0),
    );
    painter.rect_filled(key_rect, CornerRadius::same(6), theme.bg_rail);
    painter.rect_stroke(
        key_rect,
        CornerRadius::same(6),
        Stroke::new(1.0, theme.border),
        egui::StrokeKind::Inside,
    );
    painter.galley_with_override_text_color(
        Pos2::new(
            (key_rect.center().x - key_galley.size().x * 0.5).round(),
            (key_rect.center().y - key_galley.size().y * 0.5).round(),
        ),
        key_galley,
        theme.fg_muted,
    );
    let placeholder = "Search or run a command…";
    let avail_text = (key_rect.left() - 8.0 - (rect.left() + 34.0)).max(20.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        placeholder.to_string(),
        FontId::proportional(12.5),
        theme.fg_muted,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(avail_text);
    let galley = painter.layout_job(job);
    painter.galley(
        Pos2::new(
            (rect.left() + 34.0).round(),
            (rect.center().y - galley.size().y * 0.5).round(),
        ),
        galley,
        theme.fg_muted,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn menu_section_label(ui: &mut egui::Ui, text: &str, theme: &AppTheme) {
    ui.add_space(2.0);
    ui.label(RichText::new(text).size(10.5).color(theme.fg_muted));
    ui.add_space(1.0);
}

fn menu_item(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    label: &str,
    shortcut: Option<&str>,
    theme: &AppTheme,
) -> bool {
    menu_item_ext(ui, atlas, icon, label, shortcut, false, theme)
}

fn menu_check_item(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    label: &str,
    checked: bool,
    theme: &AppTheme,
) -> bool {
    menu_item_ext(ui, atlas, icon, label, None, checked, theme)
}

fn menu_item_ext(
    ui: &mut egui::Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    label: &str,
    shortcut: Option<&str>,
    checked: bool,
    theme: &AppTheme,
) -> bool {
    let width = ui.available_width().max(190.0);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, 30.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, CornerRadius::same(7), theme.bg_hover);
    }
    let icon_col = if checked || hovered {
        if checked { theme.accent } else { theme.fg_primary }
    } else {
        theme.fg_muted
    };
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_min_size(
            Pos2::new(rect.left() + 9.0, rect.center().y - 7.5),
            Vec2::splat(15.0),
        ),
        icon_col,
    );
    painter.text(
        Pos2::new(rect.left() + 33.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        theme.fg_primary,
    );
    if let Some(sc) = shortcut {
        painter.text(
            Pos2::new(rect.right() - 10.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            sc,
            FontId::monospace(10.5),
            theme.fg_muted,
        );
    } else if checked {
        painter.text(
            Pos2::new(rect.right() - 10.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            "✓",
            FontId::proportional(12.0),
            theme.accent,
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn status_separator(ui: &mut egui::Ui, theme: &AppTheme) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(3.0, 3.0), egui::Sense::hover());
    ui.painter().circle_filled(
        rect.center(),
        1.3,
        theme.fg_muted.gamma_multiply(0.55),
    );
}

#[allow(clippy::too_many_arguments)]
fn status_button(
    ui: &mut egui::Ui,
    _atlas: Option<&PixelIconAtlas>,
    icon: Option<PixelIcon>,
    label: &str,
    leading_dot: Option<Color32>,
    active: bool,
    theme: &AppTheme,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(11.5),
        Color32::WHITE,
    );
    let marker_w = if leading_dot.is_some() {
        7.0
    } else if icon.is_some() {
        14.0
    } else {
        0.0
    };
    let gap = if marker_w > 0.0 { 5.0 } else { 0.0 };
    let width = 9.0 + marker_w + gap + galley.size().x + 9.0;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, 24.0), egui::Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(7);
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, radius, theme.accent.gamma_multiply(0.20));
    } else if hovered {
        painter.rect_filled(rect, radius, theme.bg_hover);
    }
    let start_x = rect.left() + 9.0;
    if let Some(dot_col) = leading_dot {
        let cx = start_x + 3.5;
        let cy = rect.center().y;
        painter.circle_filled(Pos2::new(cx, cy), 4.0, dot_col.gamma_multiply(0.26));
        painter.circle_filled(Pos2::new(cx, cy), 2.2, dot_col);
    } else if let Some(icon) = icon
        && let Some(atlas) = _atlas
    {
        atlas.paint_colored(
            painter,
            icon,
            Rect::from_min_size(
                Pos2::new(start_x, rect.center().y - 6.5),
                Vec2::splat(13.0),
            ),
            if active || hovered {
                theme.fg_primary
            } else {
                theme.fg_muted
            },
        );
    }
    painter.galley_with_override_text_color(
        Pos2::new(
            (start_x + marker_w + gap).round(),
            (rect.center().y - galley.size().y * 0.5).round(),
        ),
        galley,
        if active || hovered {
            theme.fg_primary
        } else {
            theme.fg_muted
        },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn status_mini_button(
    ui: &mut egui::Ui,
    glyph: &str,
    tooltip: &str,
    theme: &AppTheme,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, CornerRadius::same(6), theme.bg_hover);
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(13.0),
        if hovered {
            theme.fg_primary
        } else {
            theme.fg_muted
        },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn appearance_theme_item(
    ui: &mut egui::Ui,
    th: ThemeName,
    selected: bool,
    current_theme: &AppTheme,
) -> bool {
    let width = ui.available_width().max(196.0);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, 30.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, CornerRadius::same(7), current_theme.bg_hover);
    }
    let preview = AppTheme::from_name(th);
    let swatch_cols = [
        preview.bg_rail,
        preview.bg_surface,
        preview.accent,
        preview.term_fg,
    ];
    let mut sx = rect.left() + 9.0;
    for col in swatch_cols {
        let sr = Rect::from_center_size(
            Pos2::new(sx + 6.0, rect.center().y),
            Vec2::new(11.0, 11.0),
        );
        painter.rect_filled(sr, CornerRadius::same(8), col);
        painter.rect_stroke(
            sr,
            CornerRadius::same(8),
            Stroke::new(1.0, current_theme.border.gamma_multiply(0.9)),
            egui::StrokeKind::Inside,
        );
        sx += 11.0 + 3.0;
    }
    painter.text(
        Pos2::new(rect.left() + 68.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        th.label(),
        FontId::proportional(12.5),
        if selected || hovered {
            current_theme.fg_primary
        } else {
            current_theme.fg_primary.gamma_multiply(0.9)
        },
    );
    if selected {
        painter.text(
            Pos2::new(rect.right() - 10.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            "✓",
            FontId::proportional(12.0),
            current_theme.accent,
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn render_toast_pill(ctx: &egui::Context, anchor: Pos2, msg: &str, alpha: f32, theme: &AppTheme) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("ams_toast_pill"),
    ));
    let font = FontId::proportional(12.0);
    let text_color = with_alpha(theme.fg_primary, alpha);
    let pad_left = 13.0;
    let pad_right = 16.0;
    let pad_y = 9.0;
    let icon_w = 18.0;
    let icon_gap = 9.0;
    let max_text_w = (anchor.x - 28.0 - pad_left - icon_w - icon_gap - pad_right).max(140.0);
    let galley = painter.layout(msg.to_owned(), font, text_color, max_text_w);
    let text_size = galley.size();
    let w = (pad_left + icon_w + icon_gap + text_size.x + pad_right)
        .min(max_text_w + pad_left + icon_w + icon_gap + pad_right);
    let h = (text_size.y + pad_y * 2.0).max(36.0).max(icon_w + pad_y * 2.0);
    let pill_rect = Rect::from_min_max(Pos2::new(anchor.x - w, anchor.y - h), anchor);

    painter.rect_filled(
        pill_rect.translate(Vec2::new(0.0, 6.0)),
        CornerRadius::same(13),
        with_alpha(Color32::BLACK, 0.30 * alpha),
    );
    painter.rect_filled(
        pill_rect,
        CornerRadius::same(13),
        with_alpha(theme.bg_surface, alpha),
    );
    painter.rect_stroke(
        pill_rect,
        CornerRadius::same(13),
        Stroke::new(1.0, with_alpha(theme.border, alpha)),
        egui::StrokeKind::Inside,
    );
    let icon_center = Pos2::new(pill_rect.left() + pad_left + icon_w * 0.5, pill_rect.center().y);
    painter.circle_filled(
        icon_center,
        icon_w * 0.5,
        with_alpha(theme.accent, 0.22 * alpha),
    );
    let check_col = with_alpha(theme.accent, alpha);
    let check_stroke = Stroke::new(1.8, check_col);
    painter.line_segment(
        [
            Pos2::new(icon_center.x - 4.0, icon_center.y + 0.2),
            Pos2::new(icon_center.x - 1.2, icon_center.y + 3.0),
        ],
        check_stroke,
    );
    painter.line_segment(
        [
            Pos2::new(icon_center.x - 1.2, icon_center.y + 3.0),
            Pos2::new(icon_center.x + 4.4, icon_center.y - 3.0),
        ],
        check_stroke,
    );
    let text_pos = Pos2::new(
        (pill_rect.left() + pad_left + icon_w + icon_gap).round(),
        (pill_rect.center().y - text_size.y * 0.5).round(),
    );
    painter.galley(text_pos, galley, text_color);
}

pub(crate) fn resolve_remote_cwd(raw_cwd: &str, home_dir: Option<&str>) -> Option<String> {
    let c = raw_cwd.trim();
    if c.is_empty() {
        return None;
    }
    if c == "~" {
        return home_dir.map(normalize_abs_posix);
    }
    if let Some(rest) = c.strip_prefix("~/") {
        let home = home_dir.map(normalize_abs_posix)?;
        let sub = rest.trim_end_matches('/');
        return Some(if sub.is_empty() {
            home
        } else if home == "/" {
            format!("/{sub}")
        } else {
            format!("{home}/{sub}")
        });
    }
    if c.starts_with('/') {
        return Some(normalize_abs_posix(c));
    }
    None
}

fn normalize_abs_posix(path: &str) -> String {
    let mut out = path.trim().to_string();
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::resolve_remote_cwd;

    #[test]
    fn resolves_remote_tilde_and_absolute_paths() {
        assert_eq!(resolve_remote_cwd("~", None), None);
        assert_eq!(resolve_remote_cwd("~/backups", None), None);
        assert_eq!(
            resolve_remote_cwd("~", Some("/home/dev/")),
            Some("/home/dev".to_string())
        );
        assert_eq!(
            resolve_remote_cwd("~/backups/", Some("/home/dev")),
            Some("/home/dev/backups".to_string())
        );
        assert_eq!(
            resolve_remote_cwd("~/backups", Some("/")),
            Some("/backups".to_string())
        );
        assert_eq!(
            resolve_remote_cwd("/etc/netplan/", None),
            Some("/etc/netplan".to_string())
        );
        assert_eq!(resolve_remote_cwd("/", None), Some("/".to_string()));
        assert_eq!(resolve_remote_cwd("relative/dir", Some("/home/dev")), None);
    }
}
