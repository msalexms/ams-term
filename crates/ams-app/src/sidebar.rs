use std::collections::BTreeMap;
use std::sync::Arc;

use ams_core::{
    AgentPermissionMode, DetectedShell, SavedProtocol, SavedSession, SavedSnippet, SessionKind,
    SessionManager, ShellType,
};
use egui::{CornerRadius, RichText, Stroke, Ui, Vec2};

use crate::actions::{AppAction, SftpBrowserState, SidebarTab};
use crate::home::icon_for_shell_type;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas, icon_button, rail_button};
use crate::split_pane::SplitDir;
use crate::theme::AppTheme;

#[derive(Debug, Clone)]
pub struct TunnelDraftState {
    pub local_bind: String,
    pub local_port_str: String,
    pub remote_host: String,
    pub remote_port_str: String,
    pub error: Option<String>,
}

impl Default for TunnelDraftState {
    fn default() -> Self {
        Self {
            local_bind: "127.0.0.1".to_string(),
            local_port_str: "8080".to_string(),
            remote_host: "127.0.0.1".to_string(),
            remote_port_str: "80".to_string(),
            error: None,
        }
    }
}

#[derive(Default)]
pub struct SidebarState {
    pub active_tab: SidebarTab,
    pub filter: String,
    pub snippet_filter: String,
    pub quick_connect: String,
    pub sftp: SftpBrowserState,
    pub tunnel_draft: TunnelDraftState,
}

#[allow(clippy::too_many_arguments)]
pub fn render_activity_rail(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    sidebar_visible: bool,
    active_tab: SidebarTab,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.vertical_centered(|ui| {
        ui.add_space(4.0);
        let items = [
            (SidebarTab::Sessions, PixelIcon::SshServer, "Sessions Tree"),
            (SidebarTab::Sftp, PixelIcon::Sftp, "SFTP Browser"),
            (SidebarTab::Snippets, PixelIcon::Snippets, "Snippets & Macros"),
            (SidebarTab::Tunnels, PixelIcon::Tunnel, "SSH Tunnels (-L)"),
            (SidebarTab::AiHub, PixelIcon::AiRobot, "AI MCP Hub"),
        ];

        for (tab, icon, tooltip) in items {
            let is_active = sidebar_visible && active_tab == tab;
            if rail_button(
                ui,
                atlas,
                icon,
                tooltip,
                is_active,
                theme.accent,
                theme.bg_hover,
                theme.bg_surface,
            )
            .clicked()
            {
                if is_active {
                    actions.push(AppAction::ToggleSidebar);
                } else {
                    actions.push(AppAction::SelectSidebarTab(tab));
                }
            }
            ui.add_space(2.0);
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
            ui.add_space(4.0);
            if rail_button(
                ui,
                atlas,
                PixelIcon::Settings,
                "Settings",
                false,
                theme.accent,
                theme.bg_hover,
                theme.bg_surface,
            )
            .clicked()
            {
                actions.push(AppAction::OpenSettingsModal);
            }
            if rail_button(
                ui,
                atlas,
                PixelIcon::SidebarDock,
                if sidebar_visible {
                    "Collapse Sidebar (Ctrl+B)"
                } else {
                    "Expand Sidebar (Ctrl+B)"
                },
                sidebar_visible,
                theme.accent,
                theme.bg_hover,
                theme.bg_surface,
            )
            .clicked()
            {
                actions.push(AppAction::ToggleSidebar);
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
pub fn render_sidebar_drawer(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    shells: &[DetectedShell],
    active_session_id: Option<&str>,
    agent_port: u16,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let (header_icon, header_title) = match state.active_tab {
        SidebarTab::Sessions => (PixelIcon::SshServer, "SESSIONS"),
        SidebarTab::Sftp => (PixelIcon::Sftp, "SFTP BROWSER"),
        SidebarTab::Snippets => (PixelIcon::Snippets, "SNIPPETS & MACROS"),
        SidebarTab::Tunnels => (PixelIcon::Tunnel, "SSH TUNNELS"),
        SidebarTab::AiHub => (PixelIcon::AiRobot, "AI MCP HUB"),
    };

    ui.horizontal(|ui| {
        atlas.image(ui, header_icon, 16.0);
        ui.label(
            RichText::new(header_title)
                .size(11.0)
                .strong()
                .color(theme.fg_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, atlas, PixelIcon::Close, 12.0, "Collapse Sidebar").clicked() {
                actions.push(AppAction::ToggleSidebar);
            }
        });
    });
    ui.separator();

    match state.active_tab {
        SidebarTab::Sessions => {
            render_sessions_tab(ui, atlas, state, manager, shells, theme, actions);
        }
        SidebarTab::Sftp => {
            render_sftp_tab(ui, atlas, state, manager, active_session_id, theme, actions);
        }
        SidebarTab::Snippets => {
            render_snippets_tab(ui, atlas, state, manager, theme, actions);
        }
        SidebarTab::Tunnels => {
            render_tunnels_tab(ui, atlas, state, manager, active_session_id, theme, actions);
        }
        SidebarTab::AiHub => {
            render_ai_hub_tab(ui, atlas, manager, agent_port, theme, actions);
        }
    }
}

fn render_sessions_tab(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    shells: &[DetectedShell],
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    // Quick SSH connect bar
    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.quick_connect)
                .hint_text("user@host[:22]")
                .desired_width((ui.available_width() - 34.0).max(90.0)),
        );
        let enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (icon_button(ui, atlas, PixelIcon::QuickConnect, 15.0, "Quick Connect SSH").clicked()
            || enter_pressed)
            && !state.quick_connect.trim().is_empty()
        {
            actions.push(AppAction::QuickConnectSsh(
                state.quick_connect.trim().to_string(),
            ));
        }
    });

    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.filter)
                .hint_text("Filter sessions...")
                .desired_width((ui.available_width() - 60.0).max(80.0)),
        );
        if icon_button(ui, atlas, PixelIcon::NewSession, 15.0, "New Session Wizard").clicked() {
            actions.push(AppAction::OpenSessionEditor(None));
        }
        if icon_button(ui, atlas, PixelIcon::Key, 15.0, "Import ~/.ssh/config").clicked() {
            actions.push(AppAction::ImportSshConfig);
        }
    });

    ui.add_space(4.0);
    ui.separator();

    let filter = state.filter.trim().to_lowercase();
    let saved = manager.saved_sessions();
    let favorites: Vec<SavedSession> = saved.iter().filter(|s| s.favorite).cloned().collect();

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Favorites
            if !favorites.is_empty() {
                egui::CollapsingHeader::new(
                    RichText::new(format!("Favorites ({})", favorites.len()))
                        .size(11.5)
                        .strong()
                        .color(theme.accent),
                )
                .default_open(true)
                .show(ui, |ui| {
                    for fav in &favorites {
                        if !filter.is_empty()
                            && !fav.name.to_lowercase().contains(&filter)
                            && !fav.host.to_lowercase().contains(&filter)
                        {
                            continue;
                        }
                        render_saved_session_row(ui, atlas, fav, theme, actions);
                    }
                });
            }

            // Local Shells
            egui::CollapsingHeader::new(
                RichText::new("Local Shells")
                    .size(11.5)
                    .strong()
                    .color(theme.fg_primary),
            )
            .default_open(true)
            .show(ui, |ui| {
                for sh in shells {
                    if !filter.is_empty() && !sh.label.to_lowercase().contains(&filter) {
                        continue;
                    }
                    let icon = icon_for_shell_type(&sh.shell_type);
                    ui.horizontal(|ui| {
                        atlas.image(ui, icon, 15.0);
                        if ui
                            .selectable_label(
                                false,
                                RichText::new(&sh.label).size(12.0).color(theme.fg_primary),
                            )
                            .clicked()
                        {
                            actions.push(AppAction::OpenLocalShell {
                                shell: sh.id.clone(),
                                title: Some(sh.label.clone()),
                            });
                        }
                    });
                }
            });

            // Saved Sessions by folder
            let mut folders: BTreeMap<String, Vec<SavedSession>> = BTreeMap::new();
            for s in saved {
                let hay =
                    format!("{} {} {} {}", s.name, s.host, s.username, s.folder).to_lowercase();
                if !filter.is_empty() && !hay.contains(&filter) {
                    continue;
                }
                let folder_name = if s.folder.trim().is_empty() {
                    "User Sessions".to_string()
                } else {
                    s.folder.clone()
                };
                folders.entry(folder_name).or_default().push(s);
            }

            if folders.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("No saved SSH sessions.\nClick + New or Import ~/.ssh/config.")
                        .size(11.5)
                        .color(theme.fg_muted),
                );
            } else {
                for (folder, items) in folders {
                    egui::CollapsingHeader::new(
                        RichText::new(format!("{folder} ({})", items.len()))
                            .size(11.5)
                            .strong()
                            .color(theme.fg_primary),
                    )
                    .default_open(true)
                    .show(ui, |ui| {
                        for item in items {
                            render_saved_session_row(ui, atlas, &item, theme, actions);
                        }
                    });
                }
            }
        });
}

fn render_saved_session_row(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    item: &SavedSession,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let icon = if item.protocol == SavedProtocol::Ssh {
        PixelIcon::SshServer
    } else {
        icon_for_shell_type(&ShellType::from_shell_hint(item.shell.as_deref()))
    };
    let hover = if item.protocol == SavedProtocol::Ssh {
        format!("{}@{}:{}", item.username, item.host, item.port)
    } else {
        item.shell.clone().unwrap_or_else(|| "local".to_string())
    };

    ui.horizontal(|ui| {
        atlas.image(ui, icon, 15.0);
        let resp = ui
            .selectable_label(
                false,
                RichText::new(&item.name).size(12.0).color(theme.fg_primary),
            )
            .on_hover_text(&hover);
        if resp.clicked() || resp.double_clicked() {
            actions.push(AppAction::LaunchSavedSession(item.id.clone()));
        }
        resp.context_menu(|ui| {
            if ui.button("Connect in New Tab").clicked() {
                actions.push(AppAction::LaunchSavedSession(item.id.clone()));
                ui.close();
            }
            if ui.button("Open in Horizontal Split").clicked() {
                actions.push(AppAction::LaunchSavedInSplit {
                    saved_id: item.id.clone(),
                    dir: SplitDir::Horizontal,
                });
                ui.close();
            }
            if ui.button("Open in Vertical Split").clicked() {
                actions.push(AppAction::LaunchSavedInSplit {
                    saved_id: item.id.clone(),
                    dir: SplitDir::Vertical,
                });
                ui.close();
            }
            ui.separator();
            if ui
                .button(if item.favorite {
                    "Unstar Favorite"
                } else {
                    "Pin to Favorites"
                })
                .clicked()
            {
                actions.push(AppAction::ToggleFavorite(item.id.clone()));
                ui.close();
            }
            if ui.button("Edit Session...").clicked() {
                actions.push(AppAction::OpenSessionEditor(Some(item.clone())));
                ui.close();
            }
            if ui.button("Duplicate").clicked() {
                actions.push(AppAction::DuplicateSavedSession(item.id.clone()));
                ui.close();
            }
            ui.separator();
            if ui.button("Delete").clicked() {
                actions.push(AppAction::DeleteSavedSession(item.id.clone()));
                ui.close();
            }
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, atlas, PixelIcon::Trash, 12.0, "Delete").clicked() {
                actions.push(AppAction::DeleteSavedSession(item.id.clone()));
            }
            if icon_button(ui, atlas, PixelIcon::Edit, 12.0, "Edit").clicked() {
                actions.push(AppAction::OpenSessionEditor(Some(item.clone())));
            }
            let star = if item.favorite {
                PixelIcon::StarFilled
            } else {
                PixelIcon::StarOutline
            };
            if icon_button(ui, atlas, star, 12.0, "Toggle Favorite").clicked() {
                actions.push(AppAction::ToggleFavorite(item.id.clone()));
            }
        });
    });
}

fn render_sftp_tab(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    active_session_id: Option<&str>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(sid) = active_session_id else {
        ui.add_space(8.0);
        ui.label(
            RichText::new("No active session.\nOpen an SSH session to browse remote files.")
                .size(12.0)
                .color(theme.fg_muted),
        );
        return;
    };

    let Some(session) = manager.get_session(sid) else {
        return;
    };

    if !matches!(session.kind, SessionKind::Ssh { .. }) || session.sftp().is_none() {
        ui.add_space(8.0);
        ui.label(
            RichText::new("SFTP Browser activates automatically when an SSH tab is focused.")
                .size(12.0)
                .color(theme.fg_muted),
        );
        ui.add_space(6.0);
        if ui.button("New SSH Session...").clicked() {
            actions.push(AppAction::OpenSessionEditor(None));
        }
        return;
    }

    if state.sftp.bound_session_id.as_deref() != Some(sid) {
        state.sftp.bound_session_id = Some(sid.to_string());
        state.sftp.current_path = ".".to_string();
        state.sftp.path_input = ".".to_string();
        state.sftp.entries.clear();
        state.sftp.error = None;
        actions.push(AppAction::SftpNavigate {
            session_id: sid.to_string(),
            path: ".".to_string(),
        });
    }

    // Path bar
    ui.horizontal(|ui| {
        if icon_button(ui, atlas, PixelIcon::FileParent, 14.0, "Parent directory (..)").clicked() {
            let parent = parent_posix_path(&state.sftp.current_path);
            actions.push(AppAction::SftpNavigate {
                session_id: sid.to_string(),
                path: parent,
            });
        }
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.sftp.path_input)
                .desired_width((ui.available_width() - 32.0).max(80.0)),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            actions.push(AppAction::SftpNavigate {
                session_id: sid.to_string(),
                path: state.sftp.path_input.trim().to_string(),
            });
        }
        if icon_button(ui, atlas, PixelIcon::Refresh, 14.0, "Refresh").clicked() {
            actions.push(AppAction::SftpRefresh(sid.to_string()));
        }
    });

    // Action bar + filter
    ui.horizontal(|ui| {
        if icon_button(ui, atlas, PixelIcon::Upload, 15.0, "Upload file...").clicked() {
            actions.push(AppAction::SftpUpload {
                session_id: sid.to_string(),
                remote_dir: state.sftp.current_path.clone(),
            });
        }
        if icon_button(ui, atlas, PixelIcon::NewFolder, 15.0, "New remote folder").clicked() {
            state.sftp.show_new_folder = !state.sftp.show_new_folder;
        }
        ui.add(
            egui::TextEdit::singleline(&mut state.sftp.filter)
                .hint_text("Filter files...")
                .desired_width((ui.available_width() - 24.0).max(60.0)),
        );
        if state.sftp.loading {
            ui.spinner();
        }
    });

    if state.sftp.show_new_folder {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.sftp.new_folder_name)
                    .hint_text("folder_name")
                    .desired_width((ui.available_width() - 56.0).max(60.0)),
            );
            if ui.small_button("Create").clicked() && !state.sftp.new_folder_name.trim().is_empty()
            {
                let full = join_posix_path(
                    &state.sftp.current_path,
                    state.sftp.new_folder_name.trim(),
                );
                actions.push(AppAction::SftpMkdir {
                    session_id: sid.to_string(),
                    path: full,
                });
                state.sftp.new_folder_name.clear();
                state.sftp.show_new_folder = false;
            }
        });
    }

    if let Some(ref err) = state.sftp.error
        && !err.is_empty()
    {
        ui.colored_label(theme.status_err, RichText::new(err).size(11.5));
    }

    if let Some((del_path, is_dir)) = state.sftp.pending_delete.clone() {
        ui.horizontal(|ui| {
            ui.colored_label(
                theme.status_warn,
                RichText::new(format!("Delete {del_path}?")).size(11.0),
            );
            if ui.small_button("Confirm").clicked() {
                actions.push(AppAction::SftpDelete {
                    session_id: sid.to_string(),
                    path: del_path,
                    is_dir,
                });
                state.sftp.pending_delete = None;
            }
            if ui.small_button("Cancel").clicked() {
                state.sftp.pending_delete = None;
            }
        });
    }

    ui.separator();

    let file_filter = state.sftp.filter.trim().to_lowercase();
    let entries = state.sftp.entries.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for entry in entries {
                if !file_filter.is_empty() && !entry.name.to_lowercase().contains(&file_filter) {
                    continue;
                }
                let icon = PixelIconAtlas::file_icon_for_name(&entry.name, entry.is_dir);
                ui.horizontal(|ui| {
                    atlas.image(ui, icon, 15.0);
                    let name_col = if entry.is_dir {
                        theme.accent
                    } else {
                        theme.fg_primary
                    };
                    let perms_str = entry
                        .permissions
                        .map(|p| format!("{:04o}", p & 0o7777))
                        .unwrap_or_default();
                    let resp = ui
                        .selectable_label(
                            false,
                            RichText::new(&entry.name).size(12.0).color(name_col),
                        )
                        .on_hover_text(format!("{}  {}", entry.path, perms_str));
                    if resp.clicked() || resp.double_clicked() {
                        if entry.is_dir {
                            actions.push(AppAction::SftpNavigate {
                                session_id: sid.to_string(),
                                path: entry.path.clone(),
                            });
                        } else {
                            actions.push(AppAction::SftpOpenPreview {
                                session_id: sid.to_string(),
                                remote_path: entry.path.clone(),
                                file_name: entry.name.clone(),
                            });
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, atlas, PixelIcon::Trash, 12.0, "Delete").clicked() {
                            state.sftp.pending_delete = Some((entry.path.clone(), entry.is_dir));
                        }
                        if !entry.is_dir {
                            if icon_button(ui, atlas, PixelIcon::Download, 12.0, "Download")
                                .clicked()
                            {
                                actions.push(AppAction::SftpDownload {
                                    session_id: sid.to_string(),
                                    remote_path: entry.path.clone(),
                                    file_name: entry.name.clone(),
                                });
                            }
                            ui.label(
                                RichText::new(format_bytes(entry.size))
                                    .size(10.5)
                                    .color(theme.fg_muted),
                            );
                        }
                    });
                });
            }
        });
}

fn render_snippets_tab(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.snippet_filter)
                .hint_text("Filter macros / commands...")
                .desired_width((ui.available_width() - 32.0).max(90.0)),
        );
        if icon_button(ui, atlas, PixelIcon::NewSession, 15.0, "New Snippet / Macro").clicked() {
            actions.push(AppAction::OpenSnippetEditor(None));
        }
    });
    ui.separator();

    let filter = state.snippet_filter.trim().to_lowercase();
    let snippets = manager.snippets();
    let mut grouped: BTreeMap<String, Vec<SavedSnippet>> = BTreeMap::new();
    for sn in snippets {
        let hay = format!("{} {} {} {}", sn.name, sn.category, sn.command, sn.description)
            .to_lowercase();
        if !filter.is_empty() && !hay.contains(&filter) {
            continue;
        }
        let cat = if sn.category.trim().is_empty() {
            "General".to_string()
        } else {
            sn.category.clone()
        };
        grouped.entry(cat).or_default().push(sn);
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (cat, items) in grouped {
                egui::CollapsingHeader::new(
                    RichText::new(format!("{cat} ({})", items.len()))
                        .size(11.5)
                        .strong()
                        .color(theme.fg_primary),
                )
                .default_open(true)
                .show(ui, |ui| {
                    for sn in items {
                        egui::Frame::new()
                            .fill(theme.bg_surface)
                            .stroke(Stroke::new(1.0, theme.border))
                            .corner_radius(CornerRadius::same(2))
                            .inner_margin(egui::Margin::symmetric(6, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&sn.name)
                                            .size(12.0)
                                            .strong()
                                            .color(theme.fg_primary),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if icon_button(
                                                ui,
                                                atlas,
                                                PixelIcon::Trash,
                                                12.0,
                                                "Delete snippet",
                                            )
                                            .clicked()
                                            {
                                                actions
                                                    .push(AppAction::DeleteSnippet(sn.id.clone()));
                                            }
                                            if icon_button(
                                                ui,
                                                atlas,
                                                PixelIcon::Edit,
                                                12.0,
                                                "Edit snippet",
                                            )
                                            .clicked()
                                            {
                                                actions.push(AppAction::OpenSnippetEditor(Some(
                                                    sn.clone(),
                                                )));
                                            }
                                            if icon_button(
                                                ui,
                                                atlas,
                                                PixelIcon::MultiExec,
                                                12.0,
                                                "Run in ALL visible panes",
                                            )
                                            .clicked()
                                            {
                                                actions.push(AppAction::RunSnippet {
                                                    command: sn.command.clone(),
                                                    send_enter: sn.send_enter,
                                                    broadcast: true,
                                                });
                                            }
                                            if icon_button(
                                                ui,
                                                atlas,
                                                PixelIcon::Play,
                                                13.0,
                                                "Run in active terminal",
                                            )
                                            .clicked()
                                            {
                                                actions.push(AppAction::RunSnippet {
                                                    command: sn.command.clone(),
                                                    send_enter: sn.send_enter,
                                                    broadcast: false,
                                                });
                                            }
                                        },
                                    );
                                });
                                ui.label(
                                    RichText::new(&sn.command)
                                        .size(10.5)
                                        .monospace()
                                        .color(theme.fg_muted),
                                );
                            });
                        ui.add_space(3.0);
                    }
                });
            }
        });
}

fn render_tunnels_tab(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    active_session_id: Option<&str>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(sid) = active_session_id else {
        ui.add_space(8.0);
        ui.label(
            RichText::new("No active session.\nOpen an SSH session to manage local port forwards (-L).")
                .size(12.0)
                .color(theme.fg_muted),
        );
        return;
    };

    let Some(session) = manager.get_session(sid) else {
        return;
    };
    let Some(tunnel_ctrl) = session.tunnels() else {
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "SSH Port Forwarding (-L) activates automatically when an SSH tab is focused.",
            )
            .size(12.0)
            .color(theme.fg_muted),
        );
        return;
    };

    egui::Frame::new()
        .fill(theme.bg_surface)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.label(
                RichText::new("New Local Forward (-L)")
                    .size(12.0)
                    .strong()
                    .color(theme.fg_primary),
            );
            ui.add_space(4.0);
            egui::Grid::new("ams_tunnel_form")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Local Bind").size(11.0).color(theme.fg_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.tunnel_draft.local_bind)
                            .desired_width(130.0),
                    );
                    ui.end_row();

                    ui.label(RichText::new("Local Port").size(11.0).color(theme.fg_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.tunnel_draft.local_port_str)
                            .desired_width(80.0),
                    );
                    ui.end_row();

                    ui.label(RichText::new("Remote Host").size(11.0).color(theme.fg_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.tunnel_draft.remote_host)
                            .desired_width(130.0),
                    );
                    ui.end_row();

                    ui.label(RichText::new("Remote Port").size(11.0).color(theme.fg_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.tunnel_draft.remote_port_str)
                            .desired_width(80.0),
                    );
                    ui.end_row();
                });

            if let Some(ref err) = state.tunnel_draft.error {
                ui.colored_label(theme.status_err, RichText::new(err).size(11.0));
            }
            ui.add_space(6.0);
            if ui.button("Start Tunnel").clicked() {
                match (
                    state.tunnel_draft.local_port_str.trim().parse::<u16>(),
                    state.tunnel_draft.remote_port_str.trim().parse::<u16>(),
                ) {
                    (Ok(lp), Ok(rp)) if !state.tunnel_draft.remote_host.trim().is_empty() => {
                        state.tunnel_draft.error = None;
                        actions.push(AppAction::StartTunnel {
                            session_id: sid.to_string(),
                            local_bind: state.tunnel_draft.local_bind.trim().to_string(),
                            local_port: lp,
                            remote_host: state.tunnel_draft.remote_host.trim().to_string(),
                            remote_port: rp,
                        });
                    }
                    _ => {
                        state.tunnel_draft.error =
                            Some("Invalid port or remote host".to_string());
                    }
                }
            }
        });

    ui.add_space(6.0);
    ui.separator();
    ui.label(
        RichText::new("Active Tunnels")
            .size(11.5)
            .strong()
            .color(theme.fg_muted),
    );

    let tunnels = tunnel_ctrl.list_tunnels();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if tunnels.is_empty() {
                ui.label(
                    RichText::new("No active tunnels on this SSH session.")
                        .size(11.5)
                        .color(theme.fg_muted),
                );
            } else {
                for t in tunnels {
                    egui::Frame::new()
                        .fill(theme.bg_surface)
                        .stroke(Stroke::new(1.0, theme.border))
                        .corner_radius(CornerRadius::same(2))
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                atlas.image(ui, PixelIcon::Tunnel, 15.0);
                                ui.label(
                                    RichText::new(format!(
                                        "{}:{} → {}:{}",
                                        t.local_bind, t.local_port, t.remote_host, t.remote_port
                                    ))
                                    .size(11.5)
                                    .monospace()
                                    .color(theme.fg_primary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if icon_button(
                                            ui,
                                            atlas,
                                            PixelIcon::Close,
                                            12.0,
                                            "Stop tunnel",
                                        )
                                        .clicked()
                                        {
                                            actions.push(AppAction::StopTunnel {
                                                session_id: sid.to_string(),
                                                tunnel_id: t.id.clone(),
                                            });
                                        }
                                    },
                                );
                            });
                            ui.label(
                                RichText::new(format!(
                                    "{} active conn  •  {} transferred",
                                    t.active_connections,
                                    format_bytes(t.bytes_transferred)
                                ))
                                .size(10.5)
                                .color(theme.fg_muted),
                            );
                        });
                    ui.add_space(3.0);
                }
            }
        });
}

fn render_ai_hub_tab(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    manager: &Arc<SessionManager>,
    agent_port: u16,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let settings = manager.settings();
    let perm = manager.permission_mode();

    egui::Frame::new()
        .fill(theme.bg_surface)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                atlas.image(ui, PixelIcon::AiRobot, 18.0);
                let (dot_col, status_txt) = if agent_port > 0 && perm != AgentPermissionMode::Paused
                {
                    (theme.status_ok, format!("MCP Ready :{agent_port}"))
                } else if perm == AgentPermissionMode::Paused {
                    (theme.status_warn, format!("MCP Paused :{agent_port}"))
                } else {
                    (theme.status_err, "MCP Offline".to_string())
                };
                ui.colored_label(dot_col, "●");
                ui.label(RichText::new(status_txt).size(12.0).strong());
            });
            if agent_port > 0 {
                ui.label(
                    RichText::new(format!("http://127.0.0.1:{agent_port}/mcp"))
                        .size(11.0)
                        .monospace()
                        .color(theme.accent_secondary),
                );
            }
        });

    ui.add_space(6.0);
    ui.label(
        RichText::new("Permission Guard")
            .size(11.0)
            .color(theme.fg_muted),
    );
    ui.horizontal(|ui| {
        for mode in [
            AgentPermissionMode::FullAccess,
            AgentPermissionMode::ReadOnly,
            AgentPermissionMode::Paused,
        ] {
            let selected = perm == mode;
            if ui
                .selectable_label(
                    selected,
                    RichText::new(mode.label()).size(11.5).color(if selected {
                        theme.accent
                    } else {
                        theme.fg_primary
                    }),
                )
                .clicked()
            {
                actions.push(AppAction::SetPermissionMode(mode));
            }
        }
    });

    ui.add_space(4.0);
    let mut require_tok = settings.agent_require_token;
    if ui
        .checkbox(&mut require_tok, "Require Bearer token")
        .changed()
    {
        actions.push(AppAction::SetRequireToken(require_tok));
    }
    if require_tok {
        ui.horizontal(|ui| {
            let masked = format!(
                "{}…",
                &settings.agent_token[..8.min(settings.agent_token.len())]
            );
            ui.label(
                RichText::new(masked)
                    .monospace()
                    .size(11.0)
                    .color(theme.fg_muted),
            );
            if ui.small_button("Copy Token").clicked() {
                actions.push(AppAction::CopyText {
                    text: settings.agent_token.clone(),
                    toast: "Copied Bearer token".to_string(),
                });
            }
        });
    }

    ui.add_space(6.0);
    ui.label(
        RichText::new("One-Click MCP Config")
            .size(11.0)
            .color(theme.fg_muted),
    );
    let token_opt = if settings.agent_require_token {
        Some(settings.agent_token.as_str())
    } else {
        None
    };
    let snippets = ams_agent::mcp_config_snippets(agent_port, token_opt);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        if ui.button("Claude Code").clicked() {
            actions.push(AppAction::CopyText {
                text: snippets.claude_code.clone(),
                toast: "Copied Claude Code MCP config".to_string(),
            });
        }
        if ui.button("OpenCode").clicked() {
            actions.push(AppAction::CopyText {
                text: snippets.opencode.clone(),
                toast: "Copied OpenCode MCP config".to_string(),
            });
        }
        if ui.button("Cursor").clicked() {
            actions.push(AppAction::CopyText {
                text: snippets.cursor.clone(),
                toast: "Copied Cursor MCP config".to_string(),
            });
        }
        if ui.button("HTTP URL").clicked() {
            actions.push(AppAction::CopyText {
                text: snippets.http_url.clone(),
                toast: "Copied MCP HTTP endpoint".to_string(),
            });
        }
    });

    ui.add_space(6.0);
    ui.separator();
    ui.label(
        RichText::new("Live AI Activity Feed")
            .size(11.0)
            .color(theme.fg_muted),
    );

    let events = manager.recent_agent_events();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if events.is_empty() {
                ui.label(
                    RichText::new(
                        "No agent calls yet. Copy an MCP config above to connect Claude Code, OpenCode, or Cursor.",
                    )
                    .size(11.5)
                    .color(theme.fg_muted),
                );
            } else {
                for ev in events.iter().rev() {
                    let badge_col = if ev.allowed {
                        theme.accent_secondary
                    } else {
                        theme.status_err
                    };
                    let ts = ev.timestamp.format("%H:%M:%S");
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("[{ts}]"))
                                .size(10.5)
                                .color(theme.fg_muted)
                                .monospace(),
                        );
                        ui.label(RichText::new(&ev.tool).size(11.0).color(badge_col).strong());
                    });
                    if !ev.summary.is_empty() {
                        ui.label(
                            RichText::new(&ev.summary)
                                .size(11.0)
                                .color(theme.fg_muted),
                        );
                    }
                    ui.add_space(3.0);
                }
            }
        });
}

fn parent_posix_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." || trimmed == "/" {
        return "..".to_string();
    }
    if let Some((parent, _)) = trimmed.rsplit_once('/') {
        if parent.is_empty() {
            "/".to_string()
        } else {
            parent.to_string()
        }
    } else {
        ".".to_string()
    }
}

fn join_posix_path(dir: &str, name: &str) -> String {
    if dir == "." || dir.is_empty() {
        name.to_string()
    } else if dir == "/" {
        format!("/{name}")
    } else {
        format!("{}/{name}", dir.trim_end_matches('/'))
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}
