use std::collections::BTreeMap;
use std::sync::Arc;

use ams_core::{
    AgentPermissionMode, DetectedShell, SavedProtocol, SavedSession, SessionKind, SessionManager,
};
use egui::{Color32, RichText, Ui};

use crate::actions::{AppAction, SftpBrowserState, SidebarTab};
use crate::theme::AppTheme;

#[derive(Default)]
pub struct SidebarState {
    pub active_tab: SidebarTab,
    pub filter: String,
    pub quick_connect: String,
    pub sftp: SftpBrowserState,
}

#[allow(clippy::too_many_arguments)]
pub fn render_sidebar(
    ui: &mut Ui,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    shells: &[DetectedShell],
    active_session_id: Option<&str>,
    agent_port: u16,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.add_space(4.0);

    // Sleek 3-pill tab selector: Sessions | SFTP | AI Hub
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let tabs = [
            (SidebarTab::Sessions, "Sessions"),
            (SidebarTab::Sftp, "SFTP"),
            (SidebarTab::AiHub, "AI Hub"),
        ];
        let avail_w = ui.available_width();
        let pill_w = ((avail_w - 8.0) / 3.0).max(56.0);
        for (tab, label) in tabs {
            let selected = state.active_tab == tab;
            let fill = if selected {
                theme.accent.gamma_multiply(0.22)
            } else {
                theme.bg_surface
            };
            let text_col = if selected {
                theme.accent
            } else {
                theme.fg_muted
            };
            let btn = egui::Button::new(RichText::new(label).size(12.0).color(text_col).strong())
                .fill(fill)
                .stroke(egui::Stroke::new(
                    1.0,
                    if selected {
                        theme.accent.gamma_multiply(0.6)
                    } else {
                        theme.border
                    },
                ))
                .min_size(egui::vec2(pill_w, 26.0));
            if ui.add(btn).clicked() {
                state.active_tab = tab;
            }
        }
    });

    ui.add_space(6.0);
    ui.separator();

    match state.active_tab {
        SidebarTab::Sessions => {
            render_sessions_tab(ui, state, manager, shells, theme, actions);
        }
        SidebarTab::Sftp => {
            render_sftp_tab(ui, state, manager, active_session_id, theme, actions);
        }
        SidebarTab::AiHub => {
            render_ai_hub_tab(ui, manager, agent_port, theme, actions);
        }
    }
}

fn render_sessions_tab(
    ui: &mut Ui,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    shells: &[DetectedShell],
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    // Quick SSH connect bar
    ui.label(RichText::new("Quick Connect").size(11.0).color(theme.fg_muted));
    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.quick_connect)
                .hint_text("user@host[:22]")
                .desired_width(ui.available_width() - 48.0),
        );
        let enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (ui.button("Go").clicked() || enter_pressed) && !state.quick_connect.trim().is_empty() {
            actions.push(AppAction::QuickConnectSsh(state.quick_connect.trim().to_string()));
        }
    });

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.filter)
                .hint_text("Filter sessions...")
                .desired_width(ui.available_width()),
        );
    });

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui
            .button(RichText::new("+ New Session").size(11.5).color(theme.accent))
            .clicked()
        {
            actions.push(AppAction::OpenSessionEditor(None));
        }
        if ui
            .button(RichText::new("Import ~/.ssh").size(11.5))
            .on_hover_text("Import hosts from ~/.ssh/config")
            .clicked()
        {
            actions.push(AppAction::ImportSshConfig);
        }
    });

    ui.add_space(4.0);
    ui.separator();

    let filter = state.filter.trim().to_lowercase();
    let saved = manager.saved_sessions();

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Local shells collapsible group
            egui::CollapsingHeader::new(
                RichText::new("Local Shells").size(12.0).strong().color(theme.fg_primary),
            )
            .default_open(true)
            .show(ui, |ui| {
                if shells.is_empty() {
                    for (id, label) in [
                        ("powershell", "Windows PowerShell"),
                        ("cmd", "Command Prompt"),
                    ] {
                        if !filter.is_empty() && !label.to_lowercase().contains(&filter) {
                            continue;
                        }
                        if ui
                            .selectable_label(false, RichText::new(format!(">_  {label}")).size(12.0))
                            .clicked()
                        {
                            actions.push(AppAction::OpenLocalShell {
                                shell: id.to_string(),
                                title: Some(label.to_string()),
                            });
                        }
                    }
                } else {
                    for sh in shells {
                        if !filter.is_empty() && !sh.label.to_lowercase().contains(&filter) {
                            continue;
                        }
                        if ui
                            .selectable_label(
                                false,
                                RichText::new(format!(">_  {}", sh.label)).size(12.0),
                            )
                            .clicked()
                        {
                            actions.push(AppAction::OpenLocalShell {
                                shell: sh.id.clone(),
                                title: Some(sh.label.clone()),
                            });
                        }
                    }
                }
            });

            ui.add_space(4.0);

            // Saved sessions grouped by folder
            let mut folders: BTreeMap<String, Vec<SavedSession>> = BTreeMap::new();
            for s in saved {
                let hay = format!("{} {} {} {}", s.name, s.host, s.username, s.folder).to_lowercase();
                if !filter.is_empty() && !hay.contains(&filter) {
                    continue;
                }
                let folder_name = if s.folder.trim().is_empty() {
                    "Saved Sessions".to_string()
                } else {
                    s.folder.clone()
                };
                folders.entry(folder_name).or_default().push(s);
            }

            if folders.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("No saved SSH sessions yet.\nClick '+ New Session' or 'Import ~/.ssh'.")
                        .size(11.5)
                        .color(theme.fg_muted),
                );
            } else {
                for (folder, items) in folders {
                    egui::CollapsingHeader::new(
                        RichText::new(format!("{folder} ({})", items.len()))
                            .size(12.0)
                            .strong()
                            .color(theme.fg_primary),
                    )
                    .default_open(true)
                    .show(ui, |ui| {
                        for item in items {
                            let badge = if item.protocol == SavedProtocol::Ssh {
                                "SSH"
                            } else {
                                "LOC"
                            };
                            let sub = if item.protocol == SavedProtocol::Ssh {
                                format!("{}@{}:{}", item.username, item.host, item.port)
                            } else {
                                item.shell.clone().unwrap_or_else(|| "local".to_string())
                            };
                            ui.horizontal(|ui| {
                                let label = format!("[{badge}] {}", item.name);
                                let resp = ui
                                    .selectable_label(false, RichText::new(label).size(12.0))
                                    .on_hover_text(&sub);
                                if resp.clicked() || resp.double_clicked() {
                                    actions.push(AppAction::LaunchSavedSession(item.id.clone()));
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button("×")
                                            .on_hover_text("Delete")
                                            .clicked()
                                        {
                                            actions.push(AppAction::DeleteSavedSession(
                                                item.id.clone(),
                                            ));
                                        }
                                        if ui
                                            .small_button("✎")
                                            .on_hover_text("Edit")
                                            .clicked()
                                        {
                                            actions.push(AppAction::OpenSessionEditor(Some(
                                                item.clone(),
                                            )));
                                        }
                                    },
                                );
                            });
                        }
                    });
                }
            }
        });
}

fn render_sftp_tab(
    ui: &mut Ui,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    active_session_id: Option<&str>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(sid) = active_session_id else {
        ui.label(
            RichText::new("No active session.\nOpen an SSH session to browse remote files via SFTP.")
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
        if ui.button("Quick SSH Session").clicked() {
            actions.push(AppAction::OpenSessionEditor(None));
        }
        return;
    }

    // Auto-trigger initial listing when switching to a new SSH session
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
        if ui.small_button("..").on_hover_text("Parent folder").clicked() {
            let parent = parent_posix_path(&state.sftp.current_path);
            actions.push(AppAction::SftpNavigate {
                session_id: sid.to_string(),
                path: parent,
            });
        }
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.sftp.path_input)
                .desired_width(ui.available_width() - 28.0),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            actions.push(AppAction::SftpNavigate {
                session_id: sid.to_string(),
                path: state.sftp.path_input.trim().to_string(),
            });
        }
        if ui.small_button("↻").on_hover_text("Refresh").clicked() {
            actions.push(AppAction::SftpRefresh(sid.to_string()));
        }
    });

    // Action toolbar
    ui.horizontal(|ui| {
        if ui.small_button("Upload").clicked() {
            actions.push(AppAction::SftpUpload {
                session_id: sid.to_string(),
                remote_dir: state.sftp.current_path.clone(),
            });
        }
        if ui.small_button("+ Folder").clicked() {
            state.sftp.show_new_folder = !state.sftp.show_new_folder;
        }
        if state.sftp.loading {
            ui.spinner();
        }
    });

    if state.sftp.show_new_folder {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.sftp.new_folder_name)
                    .hint_text("folder_name")
                    .desired_width(ui.available_width() - 48.0),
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

    if let Some(ref err) = state.sftp.error {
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

    let entries = state.sftp.entries.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for entry in entries {
                ui.horizontal(|ui| {
                    let prefix = if entry.is_dir { "📁" } else { "📄" };
                    let name_col = if entry.is_dir {
                        theme.accent
                    } else {
                        theme.fg_primary
                    };
                    let resp = ui.selectable_label(
                        false,
                        RichText::new(format!("{prefix} {}", entry.name))
                            .size(12.0)
                            .color(name_col),
                    );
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
                        if ui.small_button("×").on_hover_text("Delete").clicked() {
                            state.sftp.pending_delete = Some((entry.path.clone(), entry.is_dir));
                        }
                        if !entry.is_dir {
                            if ui
                                .small_button("↓")
                                .on_hover_text("Download")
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

fn render_ai_hub_tab(
    ui: &mut Ui,
    manager: &Arc<SessionManager>,
    agent_port: u16,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let settings = manager.settings();
    let perm = manager.permission_mode();

    // Server status box
    egui::Frame::group(ui.style())
        .fill(theme.bg_surface)
        .stroke(egui::Stroke::new(1.0, theme.border))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot_col, status_txt) = if agent_port > 0 && perm != AgentPermissionMode::Paused
                {
                    (theme.status_ok, format!("MCP Online :{agent_port}"))
                } else if perm == AgentPermissionMode::Paused {
                    (theme.status_warn, format!("MCP Paused :{agent_port}"))
                } else {
                    (theme.status_err, "MCP Offline".to_string())
                };
                ui.colored_label(dot_col, "●");
                ui.label(RichText::new(status_txt).size(12.5).strong());
            });
            if agent_port > 0 {
                ui.label(
                    RichText::new(format!("http://127.0.0.1:{agent_port}/mcp"))
                        .size(11.0)
                        .color(theme.accent),
                );
            }
        });

    ui.add_space(6.0);
    ui.label(RichText::new("Agent Permission Mode").size(11.5).color(theme.fg_muted));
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
            let masked = format!("{}…", &settings.agent_token[..8.min(settings.agent_token.len())]);
            ui.label(RichText::new(masked).monospace().size(11.0).color(theme.fg_muted));
            if ui.small_button("Copy Token").clicked() {
                actions.push(AppAction::CopyText {
                    text: settings.agent_token.clone(),
                    toast: "Copied Bearer token".to_string(),
                });
            }
        });
    }

    ui.add_space(6.0);
    ui.label(RichText::new("One-Click MCP Config").size(11.5).color(theme.fg_muted));
    let token_opt = if settings.agent_require_token {
        Some(settings.agent_token.as_str())
    } else {
        None
    };

    ui.horizontal_wrapped(|ui| {
        if ui.button("Claude Code").clicked() {
            actions.push(AppAction::CopyText {
                text: build_claude_snippet(agent_port, token_opt),
                toast: "Copied Claude Code MCP config".to_string(),
            });
        }
        if ui.button("OpenCode").clicked() {
            actions.push(AppAction::CopyText {
                text: build_opencode_snippet(agent_port, token_opt),
                toast: "Copied OpenCode MCP config".to_string(),
            });
        }
        if ui.button("Cursor").clicked() {
            actions.push(AppAction::CopyText {
                text: build_cursor_snippet(agent_port, token_opt),
                toast: "Copied Cursor MCP config".to_string(),
            });
        }
        if ui.button("HTTP URL").clicked() {
            actions.push(AppAction::CopyText {
                text: format!("http://127.0.0.1:{agent_port}/mcp"),
                toast: "Copied MCP HTTP endpoint".to_string(),
            });
        }
    });

    ui.add_space(6.0);
    ui.separator();
    ui.label(RichText::new("Live AI Activity Feed").size(11.5).color(theme.fg_muted));

    let events = manager.recent_agent_events();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if events.is_empty() {
                ui.label(
                    RichText::new("No agent calls yet. Connect Claude Code, OpenCode, or Cursor using the buttons above.")
                        .size(11.5)
                        .color(theme.fg_muted),
                );
            } else {
                for ev in events.iter().rev() {
                    let badge_col = if ev.allowed {
                        theme.accent
                    } else {
                        theme.status_err
                    };
                    let ts = ev.timestamp.format("%H:%M:%S");
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("[{ts}]")).size(10.5).color(theme.fg_muted).monospace());
                        ui.label(RichText::new(&ev.tool).size(11.0).color(badge_col).strong());
                    });
                    if !ev.summary.is_empty() {
                        ui.label(
                            RichText::new(&ev.summary)
                                .size(11.0)
                                .color(Color32::from_gray(180).lerp_to_gamma(theme.fg_primary, 0.5)),
                        );
                    }
                    ui.add_space(3.0);
                }
            }
        });
}

fn build_claude_snippet(port: u16, token: Option<&str>) -> String {
    let mut cfg = serde_json::json!({
        "mcpServers": {
            "ams-term": {
                "type": "http",
                "url": format!("http://127.0.0.1:{port}/mcp")
            }
        }
    });
    if let Some(tok) = token {
        cfg["mcpServers"]["ams-term"]["headers"] =
            serde_json::json!({ "Authorization": format!("Bearer {tok}") });
    }
    serde_json::to_string_pretty(&cfg).unwrap_or_default()
}

fn build_opencode_snippet(port: u16, token: Option<&str>) -> String {
    let mut remote = serde_json::json!({
        "type": "remote",
        "url": format!("http://127.0.0.1:{port}/mcp"),
        "enabled": true
    });
    if let Some(tok) = token {
        remote["headers"] = serde_json::json!({ "Authorization": format!("Bearer {tok}") });
    }
    let cfg = serde_json::json!({
        "mcp": {
            "ams-term": remote
        }
    });
    serde_json::to_string_pretty(&cfg).unwrap_or_default()
}

fn build_cursor_snippet(port: u16, token: Option<&str>) -> String {
    build_claude_snippet(port, token)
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

fn format_bytes(bytes: u64) -> String {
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
