use std::sync::Arc;

use ams_core::{
    AuthMethod, DetectedShell, SavedProtocol, SearchMatch, SessionManager, ShellType, ThemeName,
};
use egui::{Align2, Context, CornerRadius, RichText, Stroke, Vec2};

use crate::actions::{
    AppAction, SessionEditorState, SftpPreviewState, SnippetEditorState, WizardProtocol,
};
use crate::home::icon_for_shell_type;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas, toolbar_button};
use crate::split_pane::SplitDir;
use crate::theme::AppTheme;

#[derive(Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub just_opened: bool,
}

#[derive(Default)]
pub struct SettingsModalState {
    pub open: bool,
    pub port_buf: String,
}

#[derive(Default)]
pub struct SearchOverlayState {
    pub open: bool,
    pub query: String,
    pub case_sensitive: bool,
    pub matches: Vec<SearchMatch>,
    pub active_idx: Option<usize>,
    pub just_opened: bool,
}

pub fn render_session_editor_modal(
    ctx: &Context,
    atlas: &PixelIconAtlas,
    editor_opt: &mut Option<SessionEditorState>,
    shells: &[DetectedShell],
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(ed) = editor_opt.as_mut() else {
        return;
    };

    let title = if ed.is_new {
        "Session Settings — New Session"
    } else {
        "Session Settings — Edit Session"
    };

    let mut close_clicked = false;
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(470.0, 420.0))
        .show(ctx, |ui| {
            // MobaXterm-style protocol cards bar
            ui.horizontal(|ui| {
                for (proto, icon, label) in [
                    (WizardProtocol::Ssh, PixelIcon::SshServer, "SSH"),
                    (WizardProtocol::LocalShell, PixelIcon::ShellPowerShell, "Local Shell"),
                    (WizardProtocol::Wsl, PixelIcon::ShellWsl, "WSL"),
                ] {
                    let active = ed.wizard_proto == proto;
                    if toolbar_button(
                        ui,
                        atlas,
                        icon,
                        label,
                        active,
                        false,
                        theme.accent,
                        theme.fg_primary,
                        theme.fg_muted,
                        theme.bg_surface,
                        theme.bg_hover,
                        theme.border,
                    )
                    .clicked()
                    {
                        ed.wizard_proto = proto;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let star_icon = if ed.favorite {
                        PixelIcon::StarFilled
                    } else {
                        PixelIcon::StarOutline
                    };
                    if ui
                        .button(if ed.favorite { "Starred" } else { "Favorite" })
                        .clicked()
                    {
                        ed.favorite = !ed.favorite;
                    }
                    atlas.image(ui, star_icon, 16.0);
                });
            });
            ui.separator();
            ui.add_space(4.0);

            egui::Grid::new("ams_session_editor_grid")
                .num_columns(2)
                .spacing([12.0, 7.0])
                .show(ui, |ui| {
                    ui.label("Session Name");
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.name)
                            .hint_text("e.g. Prod API Server")
                            .desired_width(290.0),
                    );
                    ui.end_row();

                    ui.label("Folder");
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.folder)
                            .hint_text("e.g. Production")
                            .desired_width(290.0),
                    );
                    ui.end_row();

                    match ed.wizard_proto {
                        WizardProtocol::Ssh => {
                            ui.label("Remote Host");
                            ui.add(
                                egui::TextEdit::singleline(&mut ed.host)
                                    .hint_text("192.168.1.10 or server.example.com")
                                    .desired_width(290.0),
                            );
                            ui.end_row();

                            ui.label("Port");
                            ui.add(
                                egui::TextEdit::singleline(&mut ed.port_str).desired_width(90.0),
                            );
                            ui.end_row();

                            ui.label("Username");
                            ui.add(
                                egui::TextEdit::singleline(&mut ed.username).desired_width(290.0),
                            );
                            ui.end_row();

                            ui.label("Auth Method");
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut ed.auth_method, AuthMethod::Auto, "Auto");
                                ui.selectable_value(
                                    &mut ed.auth_method,
                                    AuthMethod::Password,
                                    "Password",
                                );
                                ui.selectable_value(
                                    &mut ed.auth_method,
                                    AuthMethod::KeyFile,
                                    "Private Key",
                                );
                            });
                            ui.end_row();

                            if ed.auth_method != AuthMethod::KeyFile {
                                ui.label("Password");
                                ui.add(
                                    egui::TextEdit::singleline(&mut ed.password)
                                        .password(true)
                                        .hint_text("Stored in Windows Credential Manager")
                                        .desired_width(290.0),
                                );
                                ui.end_row();
                            }

                            ui.label("Private Key");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut ed.key_path)
                                        .hint_text("~/.ssh/id_ed25519")
                                        .desired_width(220.0),
                                );
                                if ui.button("Browse").clicked()
                                    && let Some(path) = rfd::FileDialog::new().pick_file()
                                {
                                    ed.key_path = path.to_string_lossy().into_owned();
                                }
                            });
                            ui.end_row();
                        }
                        WizardProtocol::LocalShell => {
                            ui.label("Shell");
                            ui.horizontal(|ui| {
                                for (id, lbl) in [
                                    ("powershell", "PowerShell"),
                                    ("pwsh", "PS 7"),
                                    ("cmd", "CMD"),
                                    ("bash", "Git Bash"),
                                ] {
                                    ui.selectable_value(&mut ed.shell, id.to_string(), lbl);
                                }
                            });
                            ui.end_row();

                            ui.label("Working Dir");
                            ui.add(
                                egui::TextEdit::singleline(&mut ed.cwd)
                                    .hint_text("Optional folder path")
                                    .desired_width(290.0),
                            );
                            ui.end_row();
                        }
                        WizardProtocol::Wsl => {
                            ui.label("Distribution");
                            ui.horizontal_wrapped(|ui| {
                                let wsl_shells: Vec<_> = shells
                                    .iter()
                                    .filter(|s| matches!(s.shell_type, ShellType::Wsl(_)))
                                    .collect();
                                if wsl_shells.is_empty() {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut ed.wsl_distro)
                                            .hint_text("default or Ubuntu")
                                            .desired_width(200.0),
                                    );
                                } else {
                                    for sh in wsl_shells {
                                        if let ShellType::Wsl(ref d) = sh.shell_type {
                                            ui.selectable_value(
                                                &mut ed.wsl_distro,
                                                d.clone(),
                                                d,
                                            );
                                        }
                                    }
                                }
                            });
                            ui.end_row();

                            ui.label("Starting Dir");
                            ui.add(
                                egui::TextEdit::singleline(&mut ed.cwd)
                                    .hint_text("Optional path")
                                    .desired_width(290.0),
                            );
                            ui.end_row();
                        }
                    }

                    ui.label("Startup Cmd");
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.startup_command)
                            .hint_text("Optional command executed on connect")
                            .desired_width(290.0),
                    );
                    ui.end_row();
                });

            if let Some(ref err) = ed.error {
                ui.add_space(6.0);
                ui.colored_label(theme.status_err, err);
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Save & Connect").clicked() {
                    actions.push(AppAction::SaveSessionEditor { and_connect: true });
                }
                if ui.button("Save").clicked() {
                    actions.push(AppAction::SaveSessionEditor { and_connect: false });
                }
                if ui.button("Cancel").clicked() {
                    close_clicked = true;
                }
            });
        });

    if close_clicked {
        actions.push(AppAction::CloseSessionEditor);
    }
}

pub fn render_snippet_editor_modal(
    ctx: &Context,
    editor_opt: &mut Option<SnippetEditorState>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(ed) = editor_opt.as_mut() else {
        return;
    };
    let title = if ed.is_new {
        "New Snippet / Macro"
    } else {
        "Edit Snippet / Macro"
    };

    let mut close_clicked = false;
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(430.0, 310.0))
        .show(ctx, |ui| {
            egui::Grid::new("ams_snippet_editor_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut ed.name).desired_width(290.0));
                    ui.end_row();

                    ui.label("Category");
                    ui.add(egui::TextEdit::singleline(&mut ed.category).desired_width(290.0));
                    ui.end_row();

                    ui.label("Command");
                    ui.add(
                        egui::TextEdit::multiline(&mut ed.command)
                            .font(egui::TextStyle::Monospace)
                            .desired_rows(4)
                            .desired_width(290.0),
                    );
                    ui.end_row();

                    ui.label("Description");
                    ui.add(egui::TextEdit::singleline(&mut ed.description).desired_width(290.0));
                    ui.end_row();
                });

            ui.checkbox(&mut ed.send_enter, "Execute immediately (append Enter)");
            if let Some(ref err) = ed.error {
                ui.colored_label(theme.status_err, err);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Save Snippet").clicked() {
                    actions.push(AppAction::SaveSnippetEditor);
                }
                if ui.button("Cancel").clicked() {
                    close_clicked = true;
                }
            });
        });

    if close_clicked {
        actions.push(AppAction::CloseSnippetEditor);
    }
}

pub fn render_command_palette(
    ctx: &Context,
    atlas: &PixelIconAtlas,
    palette: &mut CommandPaletteState,
    manager: &Arc<SessionManager>,
    shells: &[DetectedShell],
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    if !palette.open {
        return;
    }

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        palette.open = false;
        return;
    }

    egui::Window::new("Command Palette")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 64.0))
        .fixed_size(Vec2::new(500.0, 360.0))
        .show(ctx, |ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut palette.query)
                    .hint_text("Type a session, shell, snippet, theme, or action...")
                    .desired_width(ui.available_width()),
            );
            if palette.just_opened {
                edit.request_focus();
                palette.just_opened = false;
            }
            ui.separator();

            let q = palette.query.trim().to_lowercase();
            let mut items: Vec<(PixelIcon, String, String, AppAction)> = Vec::new();

            for sh in shells {
                items.push((
                    icon_for_shell_type(&sh.shell_type),
                    format!("Open {}", sh.label),
                    "Local Shell".to_string(),
                    AppAction::OpenLocalShell {
                        shell: sh.id.clone(),
                        title: Some(sh.label.clone()),
                    },
                ));
            }
            for s in manager.saved_sessions() {
                let icon = if s.protocol == SavedProtocol::Ssh {
                    PixelIcon::SshServer
                } else {
                    icon_for_shell_type(&ShellType::from_shell_hint(s.shell.as_deref()))
                };
                items.push((
                    icon,
                    format!("Connect {}", s.name),
                    format!("{}@{}:{}", s.username, s.host, s.port),
                    AppAction::LaunchSavedSession(s.id.clone()),
                ));
            }
            for sess in manager.list_sessions() {
                items.push((
                    icon_for_shell_type(&sess.shell_type),
                    format!("Focus Tab: {}", sess.title),
                    sess.id.clone(),
                    AppAction::FocusSession(sess.id.clone()),
                ));
            }
            for sn in manager.snippets() {
                items.push((
                    PixelIcon::Snippets,
                    format!("Run Snippet: {}", sn.name),
                    sn.category.clone(),
                    AppAction::RunSnippet {
                        command: sn.command,
                        send_enter: sn.send_enter,
                        broadcast: false,
                    },
                ));
            }
            items.push((
                PixelIcon::SplitH,
                "Split Pane Horizontally (Left | Right)".to_string(),
                "Layout".to_string(),
                AppAction::SplitActivePane(SplitDir::Horizontal),
            ));
            items.push((
                PixelIcon::SplitV,
                "Split Pane Vertically (Top / Bottom)".to_string(),
                "Layout".to_string(),
                AppAction::SplitActivePane(SplitDir::Vertical),
            ));
            items.push((
                PixelIcon::MultiExec,
                "Toggle MultiExec Broadcast".to_string(),
                "Terminal".to_string(),
                AppAction::ToggleMultiExec,
            ));
            items.push((
                PixelIcon::SidebarDock,
                "Toggle Sidebar (Ctrl+B)".to_string(),
                "View".to_string(),
                AppAction::ToggleSidebar,
            ));
            items.push((
                PixelIcon::Search,
                "Search Scrollback (Ctrl+F)".to_string(),
                "Terminal".to_string(),
                AppAction::OpenSearchOverlay,
            ));
            items.push((
                PixelIcon::Settings,
                "Open Settings".to_string(),
                "Preferences".to_string(),
                AppAction::OpenSettingsModal,
            ));
            for th in ThemeName::ALL {
                items.push((
                    PixelIcon::Settings,
                    format!("Theme: {}", th.label()),
                    "Appearance".to_string(),
                    AppAction::SwitchTheme(th),
                ));
            }

            let filtered: Vec<_> = items
                .into_iter()
                .filter(|(_, label, cat, _)| {
                    q.is_empty()
                        || label.to_lowercase().contains(&q)
                        || cat.to_lowercase().contains(&q)
                })
                .collect();

            if ui.input(|i| i.key_pressed(egui::Key::Enter))
                && let Some((_, _, _, act)) = filtered.first()
            {
                actions.push(act.clone());
                palette.open = false;
                return;
            }

            egui::ScrollArea::vertical()
                .max_height(290.0)
                .show(ui, |ui| {
                    for (icon, label, cat, act) in filtered {
                        ui.horizontal(|ui| {
                            atlas.image(ui, icon, 15.0);
                            if ui
                                .selectable_label(false, RichText::new(&label).size(12.5))
                                .clicked()
                            {
                                actions.push(act);
                                palette.open = false;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(RichText::new(cat).size(11.0).color(theme.fg_muted));
                                },
                            );
                        });
                    }
                });
        });
}

pub fn render_settings_modal(
    ctx: &Context,
    modal: &mut SettingsModalState,
    manager: &Arc<SessionManager>,
    actions: &mut Vec<AppAction>,
) {
    if !modal.open {
        return;
    }

    let settings = manager.settings();
    if modal.port_buf.is_empty() {
        modal.port_buf = settings.agent_port.to_string();
    }

    egui::Window::new("Settings")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(420.0, 340.0))
        .show(ctx, |ui| {
            ui.heading("Appearance");
            ui.horizontal_wrapped(|ui| {
                ui.label("Theme:");
                for th in ThemeName::ALL {
                    if ui
                        .selectable_label(settings.theme == th, th.label())
                        .clicked()
                    {
                        actions.push(AppAction::SwitchTheme(th));
                    }
                }
            });

            ui.horizontal(|ui| {
                ui.label(format!("Font Size: {:.0} pt", settings.font_size));
                if ui.small_button("-").clicked() {
                    actions.push(AppAction::AdjustFontSize(-1.0));
                }
                if ui.small_button("+").clicked() {
                    actions.push(AppAction::AdjustFontSize(1.0));
                }
            });

            let mut compact = settings.compact_toolbar;
            if ui
                .checkbox(&mut compact, "Compact toolbar (single-row icon + label)")
                .changed()
            {
                actions.push(AppAction::SetCompactToolbar(compact));
            }

            let mut right_paste = settings.right_click_paste;
            if ui
                .checkbox(
                    &mut right_paste,
                    "Right-click pastes clipboard (use Shift+Right-click for menu)",
                )
                .changed()
            {
                manager.update_settings(|s| s.right_click_paste = right_paste);
            }

            let mut copy_sel = settings.copy_on_select;
            if ui
                .checkbox(&mut copy_sel, "Copy selection automatically")
                .changed()
            {
                manager.update_settings(|s| s.copy_on_select = copy_sel);
            }

            ui.separator();
            ui.heading("AI Agent Server");
            ui.horizontal(|ui| {
                ui.label("Preferred Port (restart to rebind):");
                ui.add(egui::TextEdit::singleline(&mut modal.port_buf).desired_width(70.0));
                if ui.button("Apply").clicked()
                    && let Ok(p) = modal.port_buf.trim().parse::<u16>()
                {
                    manager.update_settings(|s| s.agent_port = p);
                }
            });

            ui.add_space(12.0);
            if ui.button("Close").clicked() {
                modal.open = false;
                modal.port_buf.clear();
            }
        });
}

pub fn render_sftp_preview_modal(
    ctx: &Context,
    preview_opt: &mut Option<SftpPreviewState>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(prev) = preview_opt.as_mut() else {
        return;
    };

    let mut close = false;
    egui::Window::new(format!("SFTP Editor — {}", prev.file_name))
        .collapsible(false)
        .resizable(true)
        .default_size(Vec2::new(620.0, 440.0))
        .show(ctx, |ui| {
            ui.label(
                RichText::new(&prev.remote_path)
                    .size(11.5)
                    .color(theme.fg_muted),
            );
            if let Some(ref err) = prev.error {
                ui.colored_label(theme.status_err, err);
            }
            egui::ScrollArea::vertical()
                .max_height(330.0)
                .show(ui, |ui| {
                    let resp = ui.add(
                        egui::TextEdit::multiline(&mut prev.content)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .desired_rows(18),
                    );
                    if resp.changed() {
                        prev.dirty = true;
                    }
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!prev.saving, egui::Button::new("Save to Remote"))
                    .clicked()
                {
                    prev.saving = true;
                    actions.push(AppAction::SftpSavePreview {
                        session_id: prev.session_id.clone(),
                        remote_path: prev.remote_path.clone(),
                        content: prev.content.clone(),
                    });
                }
                if prev.saving {
                    ui.spinner();
                }
                if prev.dirty {
                    ui.colored_label(theme.status_warn, "Unsaved changes");
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });

    if close {
        *preview_opt = None;
    }
}

pub fn render_search_overlay(
    ui: &mut egui::Ui,
    terminal_rect: egui::Rect,
    search: &mut SearchOverlayState,
    session: Option<&Arc<ams_core::SessionHandle>>,
    theme: &AppTheme,
) {
    if !search.open {
        return;
    }

    let box_rect = egui::Rect::from_min_size(
        egui::pos2(terminal_rect.max.x - 328.0, terminal_rect.min.y + 8.0),
        Vec2::new(320.0, 36.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(box_rect), |ui| {
        egui::Frame::window(ui.style())
            .fill(theme.bg_panel)
            .stroke(Stroke::new(1.0, theme.accent))
            .corner_radius(CornerRadius::same(2))
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut search.query)
                            .hint_text("Find in scrollback...")
                            .desired_width(140.0),
                    );
                    if search.just_opened {
                        resp.request_focus();
                        search.just_opened = false;
                    }
                    if resp.changed()
                        && let Some(sess) = session
                    {
                        search.matches = sess
                            .terminal
                            .search_scrollback(&search.query, search.case_sensitive);
                        search.active_idx = if search.matches.is_empty() {
                            None
                        } else {
                            Some(search.matches.len() - 1)
                        };
                    }

                    let count_str = match (search.active_idx, search.matches.len()) {
                        (Some(i), n) if n > 0 => format!("{}/{}", i + 1, n),
                        (_, 0) => "0/0".to_string(),
                        _ => format!("{}", search.matches.len()),
                    };
                    ui.label(RichText::new(count_str).size(11.0).color(theme.fg_muted));

                    if ui.small_button("↑").clicked() && !search.matches.is_empty() {
                        let cur = search.active_idx.unwrap_or(0);
                        search.active_idx = Some(if cur == 0 {
                            search.matches.len() - 1
                        } else {
                            cur - 1
                        });
                    }
                    if ui.small_button("↓").clicked() && !search.matches.is_empty() {
                        let cur = search.active_idx.unwrap_or(0);
                        search.active_idx = Some((cur + 1) % search.matches.len());
                    }
                    if ui.small_button("×").clicked() {
                        search.open = false;
                        search.matches.clear();
                        search.active_idx = None;
                    }
                });
            });
    });
}
