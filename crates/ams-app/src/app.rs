use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ams_core::{
    AgentPermissionMode, CredentialVault, DetectedShell, OpenLocalRequest, OpenSshRequest,
    SavedProtocol, SavedSession, SessionHandle, SessionId, SessionManager, SessionStatus,
    SftpEntry, import_ssh_config,
};
use egui::{Color32, RichText, Stroke, Vec2};
use tokio::sync::mpsc;

use crate::actions::{
    AppAction, SessionEditorState, SftpPreviewState, SidebarTab,
};
use crate::fonts::install_fonts;
use crate::modals::{
    CommandPaletteState, SearchOverlayState, SettingsModalState, render_command_palette,
    render_search_overlay, render_session_editor_modal, render_settings_modal,
    render_sftp_preview_modal,
};
use crate::sidebar::{SidebarState, render_sidebar};
use crate::split_pane::{PaneId, PaneNode, SplitDir};
use crate::terminal_widget::{TerminalViewState, render_terminal_pane};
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
    },
    SftpError {
        session_id: SessionId,
        error: String,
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
            return sess.display_title();
        }
        format!("Tab {}", self.id)
    }
}

pub struct AmsTermApp {
    manager: Arc<SessionManager>,
    runtime: Arc<tokio::runtime::Runtime>,
    agent_port: u16,
    shells: Vec<DetectedShell>,
    tabs: Vec<TabWorkspace>,
    active_tab_idx: usize,
    next_tab_id: u64,
    next_pane_id: u64,
    pane_views: HashMap<SessionId, TerminalViewState>,
    known_sessions: HashSet<SessionId>,
    sidebar: SidebarState,
    sidebar_visible: bool,
    multi_exec: bool,
    session_editor: Option<SessionEditorState>,
    command_palette: CommandPaletteState,
    settings_modal: SettingsModalState,
    search_overlay: SearchOverlayState,
    toast: Option<(String, Instant)>,
    clipboard: Option<arboard::Clipboard>,
    bg_tx: mpsc::UnboundedSender<BgMessage>,
    bg_rx: mpsc::UnboundedReceiver<BgMessage>,
    egui_ctx: Option<egui::Context>,
    on_exit_cb: Option<Box<dyn FnOnce() + Send>>,
    last_theme: Option<ams_core::ThemeName>,
    last_font_family: String,
}

impl AmsTermApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        manager: Arc<SessionManager>,
        runtime: Arc<tokio::runtime::Runtime>,
        agent_port: u16,
        on_exit_cb: Option<Box<dyn FnOnce() + Send>>,
    ) -> Self {
        let settings = manager.settings();
        install_fonts(&cc.egui_ctx, &settings.font_family);
        let theme = AppTheme::from_name(settings.theme);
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
            tabs: Vec::new(),
            active_tab_idx: 0,
            next_tab_id: 1,
            next_pane_id: 1,
            pane_views: HashMap::new(),
            known_sessions: HashSet::new(),
            sidebar: SidebarState::default(),
            sidebar_visible: settings.sidebar_visible,
            multi_exec: false,
            session_editor: None,
            command_palette: CommandPaletteState::default(),
            settings_modal: SettingsModalState::default(),
            search_overlay: SearchOverlayState::default(),
            toast: None,
            clipboard: arboard::Clipboard::new().ok(),
            bg_tx,
            bg_rx,
            egui_ctx: Some(cc.egui_ctx.clone()),
            on_exit_cb,
            last_theme: Some(settings.theme),
            last_font_family: settings.font_family,
        };

        // Open initial local shell immediately on launch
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

    fn spawn_ssh_request(&self, req: OpenSshRequest, target_pane: Option<(u64, PaneId)>, focus: bool) {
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
        self.known_sessions.insert(sid.clone());
        self.pane_views.entry(sid.clone()).or_default();

        if let Some((tab_id, pane_id)) = target_pane
            && let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id)
            && set_pane_session(&mut tab.root, pane_id, sid.clone())
        {
            if focus {
                tab.active_pane = pane_id;
                self.manager.set_active_session_id(Some(sid));
            }
            return;
        }

        let tab_id = self.alloc_tab_id();
        let pane_id = self.alloc_pane_id();
        self.tabs.push(TabWorkspace {
            id: tab_id,
            root: PaneNode::single(pane_id, Some(sid.clone())),
            active_pane: pane_id,
        });
        if focus || self.tabs.len() == 1 {
            self.active_tab_idx = self.tabs.len() - 1;
            self.manager.set_active_session_id(Some(sid));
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
                } => {
                    if self.sidebar.sftp.bound_session_id.as_deref() == Some(&session_id) {
                        self.sidebar.sftp.loading = false;
                        self.sidebar.sftp.error = None;
                        self.sidebar.sftp.current_path = path.clone();
                        self.sidebar.sftp.path_input = path;
                        self.sidebar.sftp.entries = entries;
                    }
                }
                BgMessage::SftpError { session_id, error } => {
                    if self.sidebar.sftp.bound_session_id.as_deref() == Some(&session_id) {
                        self.sidebar.sftp.loading = false;
                        self.sidebar.sftp.error = Some(error);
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
            }
        }
    }

    /// Ensures sessions created externally (e.g., via AI MCP tools) automatically appear as GUI tabs.
    fn sync_external_sessions(&mut self) {
        let live_ids: Vec<SessionId> = self
            .manager
            .list_sessions()
            .into_iter()
            .map(|s| s.id)
            .collect();

        for sid in live_ids {
            if !self.known_sessions.contains(&sid)
                && let Some(sess) = self.manager.get_session(&sid)
            {
                self.attach_session_to_ui(sess, None, false);
            }
        }
    }

    fn close_tab(&mut self, tab_idx: usize) {
        if tab_idx >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(tab_idx);
        let mut sids = Vec::new();
        tab.root.collect_session_ids(&mut sids);
        let manager = self.manager.clone();
        self.runtime.spawn(async move {
            for sid in sids {
                let _ = manager.close_session(&sid).await;
            }
        });
        if self.active_tab_idx >= self.tabs.len() && !self.tabs.is_empty() {
            self.active_tab_idx = self.tabs.len() - 1;
        }
        let active_sid = self.active_session_id();
        self.manager.set_active_session_id(active_sid);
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
                    if let Some(saved) = self.manager.get_saved_session(&saved_id) {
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
                            let ctx2 = ctx.clone();
                            self.runtime.spawn(async move {
                                match manager.open_local(req).await {
                                    Ok(session) => {
                                        let _ = tx.send(BgMessage::SessionOpened {
                                            session,
                                            target_pane: None,
                                            focus: true,
                                        });
                                    }
                                    Err(e) => {
                                        let _ = tx.send(BgMessage::ErrorToast(e.to_string()));
                                    }
                                }
                                ctx2.request_repaint();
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
                            self.spawn_ssh_request(req, None, true);
                        }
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
                AppAction::SaveSessionEditor => {
                    if let Some(mut ed) = self.session_editor.take() {
                        if ed.name.trim().is_empty() {
                            ed.name = if ed.protocol == SavedProtocol::Ssh {
                                format!("{}@{}", ed.username.trim(), ed.host.trim())
                            } else {
                                ed.shell.trim().to_string()
                            };
                        }
                        if ed.protocol == SavedProtocol::Ssh && ed.host.trim().is_empty() {
                            ed.error = Some("Host is required for SSH sessions".to_string());
                            self.session_editor = Some(ed);
                            continue;
                        }
                        let port = ed.port_str.trim().parse::<u16>().unwrap_or(22);
                        let saved = SavedSession {
                            id: ed.id.clone(),
                            name: ed.name.trim().to_string(),
                            folder: ed.folder.trim().to_string(),
                            protocol: ed.protocol,
                            host: ed.host.trim().to_string(),
                            port,
                            username: ed.username.trim().to_string(),
                            auth_method: ed.auth_method,
                            key_path: if ed.key_path.trim().is_empty() {
                                None
                            } else {
                                Some(ed.key_path.trim().to_string())
                            },
                            shell: if ed.shell.trim().is_empty() {
                                None
                            } else {
                                Some(ed.shell.trim().to_string())
                            },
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
                            created_at: chrono::Utc::now(),
                        };

                        if !ed.password.is_empty() {
                            let _ = CredentialVault::store_secret(&saved.id, &ed.password);
                        }
                        if let Err(e) = self.manager.upsert_saved_session(saved) {
                            self.set_toast(format!("Failed to save: {e}"));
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
                AppAction::ImportSshConfig => match import_ssh_config() {
                    Ok(entries) => {
                        let total = entries.len();
                        match self.manager.merge_imported_saved(entries) {
                            Ok(added) => {
                                self.set_toast(format!(
                                    "Imported {added} new host(s) ({total} found in ~/.ssh/config)"
                                ));
                            }
                            Err(e) => self.set_toast(format!("Import save failed: {e}")),
                        }
                    }
                    Err(e) => self.set_toast(format!("Failed reading ~/.ssh/config: {e}")),
                },
                AppAction::SftpNavigate { session_id, path } => {
                    self.trigger_sftp_list(session_id, path);
                }
                AppAction::SftpRefresh(session_id) => {
                    let p = self.sidebar.sftp.current_path.clone();
                    self.trigger_sftp_list(session_id, p);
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
                                        });
                                    }
                                }
                                Err(e) => {
                                    let _ = tx.send(BgMessage::SftpError {
                                        session_id,
                                        error: e.to_string(),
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
                                    });
                                }
                                Err(e) => {
                                    let _ = tx.send(BgMessage::SftpError {
                                        session_id,
                                        error: e.to_string(),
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
                                    });
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::SftpError {
                                    session_id,
                                    error: e.to_string(),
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
                                    });
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(BgMessage::SftpError {
                                    session_id,
                                    error: e.to_string(),
                                });
                            }
                        }
                        ctx2.request_repaint();
                    });
                }
                AppAction::CopyText { text, toast } => {
                    self.copy_to_clipboard(&text, Some(&toast));
                }
                AppAction::SetPermissionMode(mode) => {
                    self.manager.set_permission_mode(mode);
                    self.set_toast(format!("AI mode: {}", mode.label()));
                }
                AppAction::SetRequireToken(req) => {
                    self.manager.update_settings(|s| s.agent_require_token = req);
                }
                AppAction::SwitchTheme(th) => {
                    self.manager.update_settings(|s| s.theme = th);
                    let app_theme = AppTheme::from_name(th);
                    app_theme.apply_egui_visuals(ctx);
                    self.last_theme = Some(th);
                }
                AppAction::AdjustFontSize(delta) => {
                    self.manager.update_settings(|s| {
                        s.font_size = (s.font_size + delta).clamp(9.0, 28.0);
                    });
                }
                AppAction::ToggleSidebar => {
                    self.sidebar_visible = !self.sidebar_visible;
                    let v = self.sidebar_visible;
                    self.manager.update_settings(|s| s.sidebar_visible = v);
                }
                AppAction::SplitActivePane(dir) => {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab_idx) {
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
                AppAction::ToggleMultiExec => {
                    self.multi_exec = !self.multi_exec;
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
                            tab.active_pane = pid;
                            self.manager.set_active_session_id(Some(sid));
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
                AppAction::OpenSearchOverlay => {
                    self.search_overlay.open = true;
                    self.search_overlay.just_opened = true;
                }
                AppAction::OpenSettingsModal => {
                    self.settings_modal.open = true;
                }
                AppAction::CloseModals => {
                    self.session_editor = None;
                    self.command_palette.open = false;
                    self.settings_modal.open = false;
                    self.search_overlay.open = false;
                }
            }
        }
    }

    fn trigger_sftp_list(&mut self, session_id: SessionId, path: String) {
        let Some(sess) = self.manager.get_session(&session_id) else {
            return;
        };
        let Some(sftp) = sess.sftp() else {
            return;
        };
        self.sidebar.sftp.loading = true;
        self.sidebar.sftp.error = None;
        let tx = self.bg_tx.clone();
        let ctx = self.egui_ctx.clone();
        self.runtime.spawn(async move {
            let resolved = match sftp.canonicalize(&path).await {
                Ok(p) => p,
                Err(_) => path.clone(),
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
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::SftpError {
                        session_id,
                        error: e.to_string(),
                    });
                }
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn handle_global_shortcuts(&mut self, ctx: &egui::Context, actions: &mut Vec<AppAction>) {
        ctx.input(|i| {
            if i.key_pressed(egui::Key::Escape)
                && (self.session_editor.is_some()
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
                    self.command_palette.open = !self.command_palette.open;
                    self.command_palette.just_opened = self.command_palette.open;
                    self.command_palette.query.clear();
                } else if i.key_pressed(egui::Key::F) {
                    actions.push(AppAction::OpenSearchOverlay);
                } else if i.key_pressed(egui::Key::Equals) || i.key_pressed(egui::Key::Plus) {
                    actions.push(AppAction::AdjustFontSize(1.0));
                } else if i.key_pressed(egui::Key::Minus) {
                    actions.push(AppAction::AdjustFontSize(-1.0));
                } else if i.key_pressed(egui::Key::Tab) && self.tabs.len() > 1 {
                    self.active_tab_idx = (self.active_tab_idx + 1) % self.tabs.len();
                }
            } else if m.ctrl && m.shift && !m.alt {
                if i.key_pressed(egui::Key::D) {
                    actions.push(AppAction::SplitActivePane(SplitDir::Horizontal));
                } else if i.key_pressed(egui::Key::E) {
                    actions.push(AppAction::SplitActivePane(SplitDir::Vertical));
                } else if i.key_pressed(egui::Key::Tab) && self.tabs.len() > 1 {
                    self.active_tab_idx = if self.active_tab_idx == 0 {
                        self.tabs.len() - 1
                    } else {
                        self.active_tab_idx - 1
                    };
                }
            }
        });
    }
}

impl eframe::App for AmsTermApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain_background();
        self.sync_external_sessions();

        // Clear coalesced wakeup flags for live sessions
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
        if self.last_theme != Some(settings.theme) {
            let t = AppTheme::from_name(settings.theme);
            t.apply_egui_visuals(&ctx);
            self.last_theme = Some(settings.theme);
        }
        if self.last_font_family != settings.font_family {
            install_fonts(&ctx, &settings.font_family);
            self.last_font_family = settings.font_family.clone();
        }
        let theme = AppTheme::from_name(settings.theme);

        // Expire toast after 3.5s
        if let Some((_, at)) = &self.toast
            && at.elapsed() > Duration::from_secs(3)
        {
            self.toast = None;
        }

        let mut actions = Vec::new();
        self.handle_global_shortcuts(&ctx, &mut actions);

        // 1. Top bar: Logo + Tabs + Quick Tools
        egui::Panel::top("ams_top_bar")
            .exact_size(38.0)
            .frame(
                egui::Frame::new()
                    .fill(theme.bg_window)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .stroke(Stroke::new(1.0, theme.border)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Brand badge
                    let badge = egui::Button::new(
                        RichText::new("AT").strong().size(12.0).color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(192, 38, 211))
                    .min_size(Vec2::new(26.0, 24.0));
                    if ui
                        .add(badge)
                        .on_hover_text("Toggle Sidebar (Ctrl+B)")
                        .clicked()
                    {
                        actions.push(AppAction::ToggleSidebar);
                    }

                    ui.separator();

                    // Session tabs
                    let mut tab_to_close = None;
                    let mut tab_to_focus = None;
                    egui::ScrollArea::horizontal()
                        .max_width((ui.available_width() - 320.0).max(160.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for (idx, tab) in self.tabs.iter().enumerate() {
                                    let is_active = idx == self.active_tab_idx;
                                    let sid_opt = tab.active_session_id();
                                    let sess_opt =
                                        sid_opt.as_deref().and_then(|s| self.manager.get_session(s));
                                    let title = tab.tab_title(&self.manager);
                                    let short_title = if title.chars().count() > 22 {
                                        let t: String = title.chars().take(21).collect();
                                        format!("{t}…")
                                    } else {
                                        title
                                    };

                                    let (dot_col, ai_live) = match &sess_opt {
                                        Some(s) => {
                                            let c = match s.status() {
                                                SessionStatus::Connected => theme.status_ok,
                                                SessionStatus::Connecting => theme.status_warn,
                                                SessionStatus::Exited(_)
                                                | SessionStatus::Error(_) => theme.status_err,
                                            };
                                            (c, s.is_ai_active_recently())
                                        }
                                        None => (theme.fg_muted, false),
                                    };

                                    let fill = if is_active {
                                        theme.bg_surface
                                    } else {
                                        theme.bg_window
                                    };
                                    let stroke = Stroke::new(
                                        1.0,
                                        if is_active { theme.accent } else { theme.border },
                                    );

                                    egui::Frame::new()
                                        .fill(fill)
                                        .stroke(stroke)
                                        .corner_radius(5.0)
                                        .inner_margin(egui::Margin::symmetric(8, 3))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.colored_label(dot_col, "●");
                                                let lbl = ui.selectable_label(
                                                    false,
                                                    RichText::new(&short_title).size(12.0).color(
                                                        if is_active {
                                                            theme.fg_primary
                                                        } else {
                                                            theme.fg_muted
                                                        },
                                                    ),
                                                );
                                                if lbl.clicked() {
                                                    tab_to_focus = Some(idx);
                                                }
                                                if ai_live {
                                                    ui.label(
                                                        RichText::new("AI")
                                                            .size(10.0)
                                                            .strong()
                                                            .color(theme.accent),
                                                    );
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("×")
                                                                .size(11.5)
                                                                .color(theme.fg_muted),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .clicked()
                                                {
                                                    tab_to_close = Some(idx);
                                                }
                                            });
                                        });
                                }
                            });
                        });

                    if let Some(idx) = tab_to_focus {
                        self.active_tab_idx = idx;
                        let sid = self.active_session_id();
                        self.manager.set_active_session_id(sid);
                    }
                    if let Some(idx) = tab_to_close {
                        self.close_tab(idx);
                    }

                    // '+' quick-new-tab dropdown menu
                    ui.menu_button(RichText::new("+").strong().size(14.0), |ui| {
                        for sh in &self.shells {
                            if ui.button(&sh.label).clicked() {
                                actions.push(AppAction::OpenLocalShell {
                                    shell: sh.id.clone(),
                                    title: Some(sh.label.clone()),
                                });
                                ui.close();
                            }
                        }
                        if self.shells.is_empty() {
                            if ui.button("PowerShell").clicked() {
                                actions.push(AppAction::OpenLocalShell {
                                    shell: "powershell".to_string(),
                                    title: None,
                                });
                                ui.close();
                            }
                            if ui.button("Command Prompt").clicked() {
                                actions.push(AppAction::OpenLocalShell {
                                    shell: "cmd".to_string(),
                                    title: None,
                                });
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui.button("New SSH Session...").clicked() {
                            actions.push(AppAction::OpenSessionEditor(None));
                            ui.close();
                        }
                    });

                    // Right-side minimalist toolbar
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button("⚙")
                            .on_hover_text("Settings")
                            .clicked()
                        {
                            actions.push(AppAction::OpenSettingsModal);
                        }

                        let perm = self.manager.permission_mode();
                        let ai_color = match perm {
                            AgentPermissionMode::FullAccess => theme.status_ok,
                            AgentPermissionMode::ReadOnly => theme.status_warn,
                            AgentPermissionMode::Paused => theme.status_err,
                        };
                        if ui
                            .button(
                                RichText::new(format!("AI :{}", self.agent_port))
                                    .size(11.5)
                                    .color(ai_color)
                                    .strong(),
                            )
                            .on_hover_text("Open AI Hub in sidebar")
                            .clicked()
                        {
                            self.sidebar_visible = true;
                            self.sidebar.active_tab = SidebarTab::AiHub;
                        }

                        if ui
                            .button("⌘K")
                            .on_hover_text("Command Palette (Ctrl+K)")
                            .clicked()
                        {
                            self.command_palette.open = true;
                            self.command_palette.just_opened = true;
                            self.command_palette.query.clear();
                        }

                        let multi_btn = egui::Button::new(
                            RichText::new("MultiExec")
                                .size(11.5)
                                .color(if self.multi_exec {
                                    Color32::BLACK
                                } else {
                                    theme.fg_primary
                                }),
                        )
                        .fill(if self.multi_exec {
                            theme.status_warn
                        } else {
                            theme.bg_surface
                        });
                        if ui
                            .add(multi_btn)
                            .on_hover_text("Broadcast typing to all panes in active tab")
                            .clicked()
                        {
                            actions.push(AppAction::ToggleMultiExec);
                        }

                        if ui
                            .button("Split ⬓")
                            .on_hover_text("Split Vertically (Ctrl+Shift+E)")
                            .clicked()
                        {
                            actions.push(AppAction::SplitActivePane(SplitDir::Vertical));
                        }
                        if ui
                            .button("Split ◫")
                            .on_hover_text("Split Horizontally (Ctrl+Shift+D)")
                            .clicked()
                        {
                            actions.push(AppAction::SplitActivePane(SplitDir::Horizontal));
                        }
                    });
                });
            });

        // 2. Bottom Micro Status Bar
        egui::Panel::bottom("ams_status_bar")
            .exact_size(24.0)
            .frame(
                egui::Frame::new()
                    .fill(theme.bg_window)
                    .inner_margin(egui::Margin::symmetric(10, 3))
                    .stroke(Stroke::new(1.0, theme.border)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(sid) = self.active_session_id()
                        && let Some(sess) = self.manager.get_session(&sid)
                    {
                        let (cols, rows) = sess.terminal.dimensions();
                        ui.label(
                            RichText::new(format!(
                                "{}  |  {}×{}  |  {}",
                                sess.shell_type.display_name(),
                                cols,
                                rows,
                                sid
                            ))
                            .size(11.0)
                            .color(theme.fg_muted),
                        );
                    } else {
                        ui.label(RichText::new("Ready").size(11.0).color(theme.fg_muted));
                    }

                    if self.multi_exec {
                        ui.separator();
                        ui.colored_label(
                            theme.status_warn,
                            RichText::new("BROADCASTING INPUT TO ALL PANES").size(11.0).strong(),
                        );
                    }

                    if let Some((ref msg, _)) = self.toast {
                        ui.separator();
                        ui.colored_label(theme.accent, RichText::new(msg).size(11.0));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "MCP http://127.0.0.1:{}/mcp  •  {}",
                                self.agent_port,
                                self.manager.permission_mode().label()
                            ))
                            .size(11.0)
                            .color(theme.fg_muted),
                        );
                    });
                });
            });

        // 3. Collapsible Left Sidebar
        if self.sidebar_visible {
            let active_sid = self.active_session_id();
            egui::Panel::left("ams_sidebar")
                .resizable(true)
                .default_size(settings.sidebar_width)
                .min_size(200.0)
                .max_size(460.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme.bg_panel)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .stroke(Stroke::new(1.0, theme.border)),
                )
                .show(ui, |ui| {
                    render_sidebar(
                        ui,
                        &mut self.sidebar,
                        &self.manager,
                        &self.shells,
                        active_sid.as_deref(),
                        self.agent_port,
                        &theme,
                        &mut actions,
                    );
                });
        }

        // 4. Central Terminal Workspace
        let modal_open = self.session_editor.is_some()
            || self.command_palette.open
            || self.settings_modal.open
            || self.sidebar.sftp.preview.is_some();

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme.bg_terminal))
            .show(ui, |ui| {
                let avail_rect = ui.available_rect_before_wrap();

                if self.tabs.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.heading("ams-term");
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("Press Ctrl+T for PowerShell, or Ctrl+K for Command Palette.")
                                    .color(theme.fg_muted),
                            );
                            ui.add_space(10.0);
                            if ui.button("Open Local PowerShell").clicked() {
                                actions.push(AppAction::OpenLocalShell {
                                    shell: "powershell".to_string(),
                                    title: None,
                                });
                            }
                        });
                    });
                    return;
                }

                let tab_idx = self.active_tab_idx.min(self.tabs.len() - 1);
                let mut leaves = Vec::new();
                let mut salt = 0u64;
                let active_pane_id = self.tabs[tab_idx].active_pane;
                self.tabs[tab_idx].root.layout_leaves(
                    ui,
                    avail_rect,
                    theme.border,
                    &mut leaves,
                    &mut salt,
                );

                let all_tab_sids: Vec<SessionId> = leaves
                    .iter()
                    .filter_map(|(_, s, _)| s.clone())
                    .collect();

                let allow_kbd =
                    !modal_open && !self.search_overlay.open && !ui.ctx().egui_wants_keyboard_input();
                // Actually when our terminal pane itself holds egui focus, `wants_keyboard_input()` is false unless a TextEdit has focus!
                // Wait: double-check if TextEdit in sidebar holds focus: `wants_keyboard_input()` is true only when a TextEdit is focused!
                let allow_kbd_final = !modal_open && !self.search_overlay.open && allow_kbd;

                let mut newly_focused_pane = None;
                let mut active_pane_rect = avail_rect;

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

                    let wres = render_terminal_pane(
                        ui,
                        rect,
                        &sess,
                        view,
                        &theme,
                        settings.font_size,
                        is_focused,
                        self.multi_exec && all_tab_sids.len() > 1,
                        matches_slice,
                        active_match,
                        settings.copy_on_select,
                        settings.right_click_paste,
                        allow_kbd_final,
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

                // Floating scrollback search overlay inside active pane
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

        // 5. Floating Modals
        render_session_editor_modal(&ctx, &mut self.session_editor, &theme, &mut actions);
        render_command_palette(
            &ctx,
            &mut self.command_palette,
            &self.manager,
            &self.shells,
            &theme,
            &mut actions,
        );
        render_settings_modal(&ctx, &mut self.settings_modal, &self.manager, &mut actions);
        render_sftp_preview_modal(&ctx, &mut self.sidebar.sftp.preview, &theme, &mut actions);

        self.process_actions(actions, &ctx);

        // Keep CPU at 0% when idle; only schedule a delayed tick if a toast or recent AI badge needs expiry.
        if self.toast.is_some()
            || self
                .manager
                .list_sessions()
                .iter()
                .any(|s| s.ai_active_recently)
        {
            ctx.request_repaint_after(Duration::from_millis(500));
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
