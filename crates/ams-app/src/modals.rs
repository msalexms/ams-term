use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Scroll};
use ams_core::{
    AuthMethod, DetectedShell, IconPack, SavedProtocol, SearchMatch, SessionHandle, SessionManager,
    ShellType, ThemeName,
};
use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, RichText,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::actions::{
    AppAction, SessionEditorState, SftpPreviewState, SnippetEditorState, WizardProtocol,
};
use crate::home::icon_for_shell_type;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas, toolbar_button};
use crate::split_pane::{LayoutPreset, SplitDir};
use crate::theme::AppTheme;

#[derive(Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub just_opened: bool,
    selected_idx: usize,
    last_query: String,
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
                    if favorite_toggle_button(ui, atlas, ed.favorite, theme).clicked() {
                        ed.favorite = !ed.favorite;
                    }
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
        .fixed_size(Vec2::new(520.0, 420.0))
        .show(ctx, |ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut palette.query)
                    .hint_text("Type a session, shell, snippet, theme, or action...")
                    .desired_width(ui.available_width()),
            );
            if palette.just_opened {
                edit.request_focus();
                palette.just_opened = false;
                palette.selected_idx = 0;
                palette.last_query = palette.query.clone();
            } else if palette.query != palette.last_query {
                palette.selected_idx = 0;
                palette.last_query = palette.query.clone();
            }
            ui.separator();

            let filtered = filter_palette_items(build_palette_items(manager, shells), &palette.query);
            if filtered.is_empty() {
                palette.selected_idx = 0;
            } else if palette.selected_idx >= filtered.len() {
                palette.selected_idx = filtered.len() - 1;
            }

            if ui.input(|i| i.key_pressed(egui::Key::Enter))
                && let Some(item) = filtered.get(palette.selected_idx)
            {
                actions.push(item.action.clone());
                palette.open = false;
                return;
            }

            let arrow_down = ui.input(|i| i.key_pressed(egui::Key::ArrowDown));
            let arrow_up = ui.input(|i| i.key_pressed(egui::Key::ArrowUp));
            let mut moved = false;
            if !filtered.is_empty() {
                if arrow_down {
                    palette.selected_idx = (palette.selected_idx + 1) % filtered.len();
                    moved = true;
                }
                if arrow_up {
                    palette.selected_idx = if palette.selected_idx == 0 {
                        filtered.len() - 1
                    } else {
                        palette.selected_idx - 1
                    };
                    moved = true;
                }
            }

            let mut clicked_action: Option<AppAction> = None;
            let selected_idx = palette.selected_idx;
            egui::ScrollArea::vertical()
                .max_height(310.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let row_width = ui.available_width();
                    for (idx, item) in filtered.iter().enumerate() {
                        let (rect, response) = ui.allocate_exact_size(
                            Vec2::new(row_width, 28.0),
                            Sense::click(),
                        );
                        let selected = idx == selected_idx;
                        let hovered = response.hovered();
                        let painter = ui.painter();
                        if selected {
                            painter.rect_filled(rect, CornerRadius::same(2), theme.bg_surface);
                            let stripe = Rect::from_min_size(
                                rect.min,
                                Vec2::new(2.0, rect.height()),
                            );
                            painter.rect_filled(stripe, CornerRadius::same(1), theme.accent);
                        } else if hovered {
                            painter.rect_filled(rect, CornerRadius::same(2), theme.bg_hover);
                        }

                        let icon_rect = Rect::from_min_size(
                            Pos2::new(rect.left() + 11.0, rect.center().y - 8.0),
                            Vec2::splat(16.0),
                        );
                        atlas.paint(painter, item.icon, icon_rect, Color32::WHITE);

                        let mut right_x = rect.right() - 10.0;
                        if let Some(shortcut) = item.shortcut {
                            let key_galley = painter.layout_no_wrap(
                                shortcut.to_string(),
                                FontId::monospace(10.5),
                                theme.fg_primary,
                            );
                            let key_w = key_galley.size().x + 12.0;
                            let key_rect = Rect::from_min_size(
                                Pos2::new(right_x - key_w, rect.center().y - 9.0),
                                Vec2::new(key_w, 18.0),
                            );
                            painter.rect_filled(
                                key_rect,
                                CornerRadius::same(2),
                                theme.bg_panel,
                            );
                            painter.rect_stroke(
                                key_rect,
                                CornerRadius::same(2),
                                Stroke::new(1.0, theme.border),
                                StrokeKind::Inside,
                            );
                            painter.galley_with_override_text_color(
                                Pos2::new(
                                    key_rect.center().x - key_galley.size().x / 2.0,
                                    key_rect.center().y - key_galley.size().y / 2.0,
                                ),
                                key_galley,
                                if selected {
                                    theme.fg_primary
                                } else {
                                    theme.fg_muted
                                },
                            );
                            right_x = key_rect.left() - 8.0;
                        }

                        let tag_galley = painter.layout_no_wrap(
                            item.category.clone(),
                            FontId::proportional(10.0),
                            theme.fg_muted,
                        );
                        let tag_w = tag_galley.size().x + 10.0;
                        let tag_rect = Rect::from_min_size(
                            Pos2::new(right_x - tag_w, rect.center().y - 8.0),
                            Vec2::new(tag_w, 16.0),
                        );
                        painter.rect_filled(tag_rect, CornerRadius::same(2), theme.bg_panel);
                        painter.rect_stroke(
                            tag_rect,
                            CornerRadius::same(2),
                            Stroke::new(1.0, theme.border),
                            StrokeKind::Inside,
                        );
                        painter.galley_with_override_text_color(
                            Pos2::new(
                                tag_rect.center().x - tag_galley.size().x / 2.0,
                                tag_rect.center().y - tag_galley.size().y / 2.0,
                            ),
                            tag_galley,
                            theme.fg_muted,
                        );

                        let title_left = icon_rect.right() + 8.0;
                        let title_right = (tag_rect.left() - 8.0).max(title_left + 12.0);
                        let title_galley = painter.layout_no_wrap(
                            item.label.clone(),
                            FontId::proportional(12.5),
                            theme.fg_primary,
                        );
                        let title_clip = Rect::from_min_max(
                            Pos2::new(title_left, rect.top()),
                            Pos2::new(title_right, rect.bottom()),
                        )
                        .intersect(painter.clip_rect());
                        painter.with_clip_rect(title_clip).galley_with_override_text_color(
                            Pos2::new(
                                title_left,
                                rect.center().y - title_galley.size().y / 2.0,
                            ),
                            title_galley,
                            if selected {
                                theme.fg_primary
                            } else {
                                theme.fg_primary.gamma_multiply(0.9)
                            },
                        );

                        let response = response.on_hover_cursor(CursorIcon::PointingHand);
                        if moved && selected {
                            response.scroll_to_me(Some(egui::Align::Center));
                        }
                        if response.clicked() {
                            clicked_action = Some(item.action.clone());
                        }
                    }
                });

            if let Some(action) = clicked_action {
                actions.push(action);
                palette.open = false;
                return;
            }

            ui.separator();
            egui::Frame::NONE
                .fill(theme.bg_panel)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .corner_radius(CornerRadius::same(2))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("↑↓ Navigate · Enter Run · Esc Close")
                            .size(10.5)
                            .color(theme.fg_muted),
                    );
                });
        });
}

#[derive(Clone)]
struct PaletteItem {
    icon: PixelIcon,
    label: String,
    category: String,
    shortcut: Option<&'static str>,
    action: AppAction,
    rank: u8,
    keywords: String,
}

fn build_palette_items(manager: &SessionManager, shells: &[DetectedShell]) -> Vec<PaletteItem> {
    let mut items = Vec::new();

    for sh in shells {
        items.push(PaletteItem {
            icon: icon_for_shell_type(&sh.shell_type),
            label: format!("Open {}", sh.label),
            category: "Local Shell".to_string(),
            shortcut: None,
            action: AppAction::OpenLocalShell {
                shell: sh.id.clone(),
                title: Some(sh.label.clone()),
            },
            rank: 0,
            keywords: format!("{} {}", sh.id, sh.label),
        });
    }
    items.push(PaletteItem {
        icon: PixelIcon::NewSession,
        label: "New Local Shell".to_string(),
        category: "Local Shell".to_string(),
        shortcut: Some("Ctrl+T"),
        action: AppAction::OpenLocalShell {
            shell: "powershell".to_string(),
            title: None,
        },
        rank: 0,
        keywords: "new local shell powershell terminal ctrl+t".to_string(),
    });

    for s in manager.saved_sessions() {
        let icon = if s.protocol == SavedProtocol::Ssh {
            PixelIcon::SshServer
        } else {
            icon_for_shell_type(&ShellType::from_shell_hint(s.shell.as_deref()))
        };
        let category = if s.protocol == SavedProtocol::Ssh {
            "SSH Session"
        } else {
            "Saved Session"
        };
        items.push(PaletteItem {
            icon,
            label: format!("Connect {}", s.name),
            category: category.to_string(),
            shortcut: None,
            action: AppAction::LaunchSavedSession(s.id.clone()),
            rank: 1,
            keywords: format!("{} {}@{}:{}", s.name, s.username, s.host, s.port),
        });
    }

    for sess in manager.list_sessions() {
        items.push(PaletteItem {
            icon: icon_for_shell_type(&sess.shell_type),
            label: format!("Focus Tab: {}", sess.title),
            category: "Open Tab".to_string(),
            shortcut: None,
            action: AppAction::FocusSession(sess.id.clone()),
            rank: 2,
            keywords: format!("{} {}", sess.title, sess.id),
        });
    }

    for sn in manager.snippets() {
        let category = if sn.category.trim().is_empty() {
            "Snippet".to_string()
        } else {
            sn.category.clone()
        };
        items.push(PaletteItem {
            icon: PixelIcon::Snippets,
            label: format!("Run Snippet: {}", sn.name),
            category: category.clone(),
            shortcut: None,
            action: AppAction::RunSnippet {
                command: sn.command.clone(),
                send_enter: sn.send_enter,
                broadcast: false,
            },
            rank: 3,
            keywords: format!("{} {} {}", sn.name, category, sn.description),
        });
    }

    for (preset, icon, label) in [
        (LayoutPreset::Single, PixelIcon::SplitSingle, "1-Pane"),
        (LayoutPreset::TwoCols, PixelIcon::SplitH, "2-Col"),
        (LayoutPreset::TwoRows, PixelIcon::SplitV, "2-Row"),
        (LayoutPreset::FourGrid, PixelIcon::SplitQuad, "4-Grid"),
    ] {
        items.push(PaletteItem {
            icon,
            label: format!("Layout: {label}"),
            category: "Layout".to_string(),
            shortcut: None,
            action: AppAction::ApplyLayoutPreset(preset),
            rank: 4,
            keywords: format!("layout preset {label}"),
        });
    }
    items.push(PaletteItem {
        icon: PixelIcon::SplitH,
        label: "Split Horizontal".to_string(),
        category: "Layout".to_string(),
        shortcut: Some("Ctrl+Shift+D"),
        action: AppAction::SplitActivePane(SplitDir::Horizontal),
        rank: 4,
        keywords: "split pane horizontally left right".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::SplitV,
        label: "Split Vertical".to_string(),
        category: "Layout".to_string(),
        shortcut: Some("Ctrl+Shift+E"),
        action: AppAction::SplitActivePane(SplitDir::Vertical),
        rank: 4,
        keywords: "split pane vertically top bottom".to_string(),
    });

    items.push(PaletteItem {
        icon: PixelIcon::MultiExec,
        label: "Toggle MultiExec".to_string(),
        category: "Terminal".to_string(),
        shortcut: None,
        action: AppAction::ToggleMultiExec,
        rank: 5,
        keywords: "toggle multi exec broadcast".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::SidebarDock,
        label: "Toggle Sidebar".to_string(),
        category: "View".to_string(),
        shortcut: Some("Ctrl+B"),
        action: AppAction::ToggleSidebar,
        rank: 6,
        keywords: "toggle sidebar view".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::Search,
        label: "Search Scrollback".to_string(),
        category: "Terminal".to_string(),
        shortcut: Some("Ctrl+F"),
        action: AppAction::OpenSearchOverlay,
        rank: 5,
        keywords: "search find scrollback terminal".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::Settings,
        label: "Open Settings".to_string(),
        category: "Preferences".to_string(),
        shortcut: None,
        action: AppAction::OpenSettingsModal,
        rank: 7,
        keywords: "open settings preferences".to_string(),
    });
    let follow_sftp = manager.settings().sftp_follow_terminal;
    items.push(PaletteItem {
        icon: PixelIcon::Sftp,
        label: "Toggle SFTP Follow Terminal Folder".to_string(),
        category: if follow_sftp {
            "SFTP (On)".to_string()
        } else {
            "SFTP (Off)".to_string()
        },
        shortcut: None,
        action: AppAction::SetSftpFollowTerminal(!follow_sftp),
        rank: 6,
        keywords: "sftp follow terminal folder sync cwd".to_string(),
    });

    for th in ThemeName::ALL {
        items.push(PaletteItem {
            icon: PixelIcon::Settings,
            label: format!("Theme: {}", th.label()),
            category: "Appearance".to_string(),
            shortcut: None,
            action: AppAction::SwitchTheme(th),
            rank: 8,
            keywords: format!("theme appearance color {}", th.label()),
        });
    }
    for pack in IconPack::ALL {
        items.push(PaletteItem {
            icon: PixelIcon::Logo,
            label: format!("Icons: {}", pack.label()),
            category: "Appearance".to_string(),
            shortcut: None,
            action: AppAction::SwitchIconPack(pack),
            rank: 8,
            keywords: format!("icons pixel art pack style {}", pack.label()),
        });
    }

    items
}

fn fuzzy_match_score(query_lower: &str, haystack_lower: &str) -> Option<i32> {
    if query_lower.is_empty() {
        return Some(0);
    }
    if haystack_lower == query_lower {
        return Some(2400);
    }
    if haystack_lower.starts_with(query_lower) {
        let len_penalty = haystack_lower.chars().count().min(200) as i32;
        return Some(2000 - len_penalty);
    }
    if let Some(byte_pos) = haystack_lower.find(query_lower) {
        let char_pos = haystack_lower[..byte_pos].chars().count().min(150) as i32;
        let len_penalty = haystack_lower.chars().count().min(200) as i32;
        return Some(1500 - char_pos * 2 - len_penalty / 4);
    }

    let q_chars: Vec<char> = query_lower.chars().collect();
    let mut q_idx = 0usize;
    let mut first_match: Option<usize> = None;
    let mut prev_match: Option<usize> = None;
    let mut prev_hay_char: Option<char> = None;
    let mut consecutive = 0i32;
    let mut gaps = 0i32;
    let mut boundary_bonus = 0i32;

    for (idx, ch) in haystack_lower.chars().enumerate() {
        if q_idx >= q_chars.len() {
            break;
        }
        if ch == q_chars[q_idx] {
            if first_match.is_none() {
                first_match = Some(idx);
            }
            if let Some(prev) = prev_match {
                if idx == prev + 1 {
                    consecutive += 1;
                } else {
                    gaps += (idx - prev - 1) as i32;
                }
            }
            if prev_hay_char.is_none_or(|p| !p.is_alphanumeric()) {
                boundary_bonus += 12;
            }
            prev_match = Some(idx);
            q_idx += 1;
        }
        prev_hay_char = Some(ch);
    }
    if q_idx < q_chars.len() {
        return None;
    }
    let start = first_match.unwrap_or(0) as i32;
    Some((320 + boundary_bonus + consecutive * 10 - gaps * 2 - start * 2).clamp(1, 1100))
}

fn palette_item_score(query_lower: &str, item: &PaletteItem) -> Option<i32> {
    if query_lower.is_empty() {
        return Some(0);
    }
    let label = item.label.to_lowercase();
    let category = item.category.to_lowercase();
    let keywords = item.keywords.to_lowercase();
    let mut best = fuzzy_match_score(query_lower, &label);
    if let Some(score) = fuzzy_match_score(query_lower, &category) {
        let adjusted = score - 120;
        best = Some(best.map_or(adjusted, |b| b.max(adjusted)));
    }
    if let Some(score) = fuzzy_match_score(query_lower, &keywords) {
        let adjusted = score - 200;
        best = Some(best.map_or(adjusted, |b| b.max(adjusted)));
    }
    best.filter(|&score| score > 0)
}

fn filter_palette_items(items: Vec<PaletteItem>, query: &str) -> Vec<PaletteItem> {
    let q = query.trim().to_lowercase();
    let mut scored: Vec<(PaletteItem, i32)> = items
        .into_iter()
        .filter_map(|item| palette_item_score(&q, &item).map(|score| (item, score)))
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.rank.cmp(&b.0.rank)));
    scored.into_iter().map(|(item, _)| item).collect()
}

pub fn render_settings_modal(
    ctx: &Context,
    modal: &mut SettingsModalState,
    manager: &Arc<SessionManager>,
    atlas: &PixelIconAtlas,
    actions: &mut Vec<AppAction>,
) {
    if !modal.open {
        return;
    }

    let settings = manager.settings();
    if modal.port_buf.is_empty() {
        modal.port_buf = settings.agent_port.to_string();
    }
    let current_theme = AppTheme::from_name(settings.theme);

    egui::Window::new("Settings")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(456.0, 592.0))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;

            section_heading(ui, "Appearance", &current_theme);
            ui.label(
                RichText::new("Color Palette")
                    .size(11.0)
                    .color(current_theme.fg_muted),
            );
            egui::ScrollArea::vertical()
                .id_salt("ams_settings_theme_scroll")
                .max_height(152.0)
                .show(ui, |ui| {
                    egui::Grid::new("ams_settings_theme_grid")
                        .num_columns(2)
                        .spacing([8.0, 8.0])
                        .show(ui, |ui| {
                            for (i, th) in ThemeName::ALL.into_iter().enumerate() {
                                let selected = settings.theme == th;
                                if theme_swatch_card(ui, th, selected, &current_theme).clicked() {
                                    actions.push(AppAction::SwitchTheme(th));
                                }
                                if i % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });
                });

            ui.add_space(4.0);
            ui.label(
                RichText::new("Icon Pack")
                    .size(11.0)
                    .color(current_theme.fg_muted),
            );
            egui::ScrollArea::vertical()
                .id_salt("ams_settings_icon_pack_scroll")
                .max_height(150.0)
                .show(ui, |ui| {
                    egui::Grid::new("ams_settings_icon_pack_grid")
                        .num_columns(2)
                        .spacing([8.0, 6.0])
                        .show(ui, |ui| {
                            for (i, pack) in IconPack::ALL.into_iter().enumerate() {
                                let selected = settings.icon_pack == pack;
                                if icon_pack_card(ui, pack, selected, &current_theme, atlas)
                                    .clicked()
                                {
                                    actions.push(AppAction::SwitchIconPack(pack));
                                }
                                if i % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });
                });

            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(format!("Font Size: {:.0} pt", settings.font_size));
                if mini_button(ui, "-", 22.0, false, &current_theme).clicked() {
                    actions.push(AppAction::AdjustFontSize(-1.0));
                }
                if mini_button(ui, "+", 22.0, false, &current_theme).clicked() {
                    actions.push(AppAction::AdjustFontSize(1.0));
                }
            });

            ui.add_space(2.0);
            ui.separator();
            section_heading(ui, "Terminal Behavior", &current_theme);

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

            let mut follow_sftp = settings.sftp_follow_terminal;
            if ui
                .checkbox(&mut follow_sftp, "SFTP follows active terminal folder")
                .changed()
            {
                actions.push(AppAction::SetSftpFollowTerminal(follow_sftp));
            }

            ui.add_space(2.0);
            ui.separator();
            section_heading(ui, "AI Agent Server", &current_theme);
            ui.horizontal(|ui| {
                ui.label("Preferred Port (restart to rebind):");
                ui.add(egui::TextEdit::singleline(&mut modal.port_buf).desired_width(70.0));
                if ui.button("Apply").clicked()
                    && let Ok(p) = modal.port_buf.trim().parse::<u16>()
                {
                    manager.update_settings(|s| s.agent_port = p);
                }
            });

            ui.add_space(6.0);
            if ui.button("Close").clicked() {
                modal.open = false;
                modal.port_buf.clear();
            }
        });
}

fn section_heading(ui: &mut Ui, title: &str, theme: &AppTheme) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(3.0, 12.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(1), theme.accent);
        ui.label(
            RichText::new(title)
                .size(12.5)
                .strong()
                .color(theme.fg_primary),
        );
    });
}

fn paint_selectable_card_chrome(
    ui: &mut Ui,
    size: Vec2,
    selected: bool,
    current_theme: &AppTheme,
) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();

    let fill = if selected {
        current_theme.bg_surface
    } else if hovered {
        current_theme.bg_hover
    } else {
        current_theme.bg_panel
    };
    painter.rect_filled(rect, CornerRadius::same(3), fill);
    let stroke_color = if selected || hovered {
        current_theme.accent
    } else {
        current_theme.border
    };
    painter.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(if selected { 1.5 } else { 1.0 }, stroke_color),
        StrokeKind::Inside,
    );
    if selected {
        let stripe = Rect::from_min_size(
            Pos2::new(rect.left() + 1.0, rect.top() + 1.0),
            Vec2::new(2.0, rect.height() - 2.0),
        );
        painter.rect_filled(stripe, CornerRadius::same(1), current_theme.accent);
    }
    (rect, response)
}

fn theme_swatch_card(
    ui: &mut Ui,
    th: ThemeName,
    selected: bool,
    current_theme: &AppTheme,
) -> Response {
    let (rect, response) =
        paint_selectable_card_chrome(ui, Vec2::new(200.0, 34.0), selected, current_theme);
    let painter = ui.painter();

    let preview = AppTheme::from_name(th);
    let swatch_size = 10.0;
    let swatch_gap = 3.0;
    let mut swatch_x = rect.left() + 11.0;
    for color in [preview.bg_ribbon, preview.bg_terminal, preview.accent] {
        let swatch_rect = Rect::from_min_size(
            Pos2::new(swatch_x, rect.center().y - swatch_size / 2.0),
            Vec2::splat(swatch_size),
        );
        painter.rect_filled(swatch_rect, CornerRadius::same(1), color);
        painter.rect_stroke(
            swatch_rect,
            CornerRadius::same(1),
            Stroke::new(1.0, current_theme.border),
            StrokeKind::Inside,
        );
        swatch_x += swatch_size + swatch_gap;
    }

    painter.text(
        Pos2::new(swatch_x + 5.0, rect.center().y),
        Align2::LEFT_CENTER,
        th.label(),
        FontId::proportional(11.5),
        if selected {
            current_theme.fg_primary
        } else {
            current_theme.fg_primary.gamma_multiply(0.92)
        },
    );

    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn icon_pack_card(
    ui: &mut Ui,
    pack: IconPack,
    selected: bool,
    current_theme: &AppTheme,
    atlas: &PixelIconAtlas,
) -> Response {
    let (rect, response) =
        paint_selectable_card_chrome(ui, Vec2::new(200.0, 46.0), selected, current_theme);
    let painter = ui.painter();

    painter.text(
        Pos2::new(rect.left() + 10.0, rect.top() + 11.0),
        Align2::LEFT_CENTER,
        pack.label(),
        FontId::proportional(11.5),
        if selected {
            current_theme.fg_primary
        } else {
            current_theme.fg_primary.gamma_multiply(0.92)
        },
    );

    let strip_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 9.0, rect.top() + 20.0),
        Vec2::new(100.0, 21.0),
    );
    painter.rect_filled(strip_rect, CornerRadius::same(2), current_theme.bg_ribbon);
    painter.rect_stroke(
        strip_rect,
        CornerRadius::same(2),
        Stroke::new(1.0, current_theme.border),
        StrokeKind::Inside,
    );

    let mut ix = strip_rect.left() + 6.0;
    let iy = strip_rect.center().y - 8.0;
    for &icon in &PixelIconAtlas::PREVIEW_ICONS {
        let icon_rect = Rect::from_min_size(Pos2::new(ix, iy), Vec2::splat(16.0));
        atlas.paint_preview(painter, pack, icon, icon_rect);
        ix += 22.0;
    }

    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn mini_button(ui: &mut Ui, label: &str, width: f32, active: bool, theme: &AppTheme) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click());
    let hovered = response.hovered();
    let fill = if active {
        theme.bg_surface
    } else if hovered {
        theme.bg_hover
    } else {
        theme.bg_panel
    };
    let stroke_color = if active || hovered {
        theme.accent
    } else {
        theme.border
    };
    let text_color = if active {
        theme.accent
    } else {
        theme.fg_primary
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(2), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0, stroke_color),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        text_color,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn favorite_toggle_button(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    favorite: bool,
    theme: &AppTheme,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(92.0, 26.0), Sense::click());
    let hovered = response.hovered();
    let fill = if hovered {
        theme.bg_hover
    } else if favorite {
        theme.bg_surface
    } else {
        theme.bg_panel
    };
    let stroke_color = if favorite || hovered {
        theme.accent
    } else {
        theme.border
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(2), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0, stroke_color),
        StrokeKind::Inside,
    );

    let star_icon = if favorite {
        PixelIcon::StarFilled
    } else {
        PixelIcon::StarOutline
    };
    let label = if favorite { "Starred" } else { "Favorite" };
    let content_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.center().y - 8.0),
        Vec2::new(rect.width() - 16.0, 16.0),
    );
    let mut child_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child_ui.spacing_mut().item_spacing.x = 0.0;
    let _ = atlas.image(&mut child_ui, star_icon, 16.0);
    child_ui.add_space(5.0);
    child_ui.label(
        RichText::new(label)
            .size(11.5)
            .color(if favorite {
                theme.fg_primary
            } else {
                theme.fg_muted
            }),
    );

    response.on_hover_cursor(CursorIcon::PointingHand)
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

    let overlay_width = 380.0_f32.min((terminal_rect.width() - 16.0).max(220.0));
    let box_rect = egui::Rect::from_min_size(
        egui::pos2(
            terminal_rect.max.x - overlay_width - 8.0,
            terminal_rect.min.y + 8.0,
        ),
        Vec2::new(overlay_width, 38.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(box_rect), |ui| {
        egui::Frame::window(ui.style())
            .fill(theme.bg_panel)
            .stroke(Stroke::new(1.0, theme.accent))
            .corner_radius(CornerRadius::same(2))
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.horizontal(|ui| {
                    let text_width = (ui.available_width() - 180.0).max(120.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut search.query)
                            .hint_text("Find in scrollback...")
                            .desired_width(text_width),
                    );
                    let just_opened = search.just_opened;
                    if just_opened {
                        resp.request_focus();
                        search.just_opened = false;
                    }
                    let mut changed = resp.changed();

                    let query_active =
                        just_opened || resp.has_focus() || resp.lost_focus() || resp.clicked();
                    let enter_pressed = query_active
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let enter_forward = if enter_pressed {
                        Some(!ui.input(|i| i.modifiers.shift))
                    } else {
                        None
                    };

                    let mut refocus_query = false;
                    if mini_button(ui, "Aa", 26.0, search.case_sensitive, theme).clicked() {
                        search.case_sensitive = !search.case_sensitive;
                        changed = true;
                        refocus_query = true;
                    }

                    if changed {
                        if let Some(sess) = session {
                            search.matches = sess
                                .terminal
                                .search_scrollback(&search.query, search.case_sensitive);
                        } else {
                            search.matches.clear();
                        }
                        search.active_idx = if search.matches.is_empty() {
                            None
                        } else {
                            Some(search.matches.len() - 1)
                        };
                        if let Some(sess) = session {
                            scroll_to_active_match(sess.as_ref(), search);
                        }
                    }

                    if let Some(forward) = enter_forward {
                        step_search_match(search, forward, session);
                        resp.request_focus();
                    }

                    let count_str = if search.matches.is_empty() {
                        "0/0".to_string()
                    } else {
                        let n = search.matches.len();
                        let idx = search.active_idx.unwrap_or(0).min(n - 1);
                        format!("{}/{}", idx + 1, n)
                    };
                    let count_color = if !search.query.is_empty() && search.matches.is_empty() {
                        theme.status_err
                    } else {
                        theme.fg_muted
                    };
                    ui.label(
                        RichText::new(count_str)
                            .monospace()
                            .size(11.0)
                            .color(count_color),
                    );

                    if mini_button(ui, "↑", 22.0, false, theme).clicked() {
                        step_search_match(search, false, session);
                        refocus_query = true;
                    }
                    if mini_button(ui, "↓", 22.0, false, theme).clicked() {
                        step_search_match(search, true, session);
                        refocus_query = true;
                    }
                    if refocus_query && search.open {
                        resp.request_focus();
                    }
                    if mini_button(ui, "×", 22.0, false, theme).clicked() {
                        search.open = false;
                        search.matches.clear();
                        search.active_idx = None;
                    }
                });
            });
    });
}

fn step_search_match(
    search: &mut SearchOverlayState,
    forward: bool,
    session: Option<&Arc<SessionHandle>>,
) {
    let len = search.matches.len();
    if len == 0 {
        return;
    }
    let next = match (search.active_idx, forward) {
        (Some(cur), true) => (cur + 1) % len,
        (Some(cur), false) => {
            if cur == 0 {
                len - 1
            } else {
                cur - 1
            }
        }
        (None, true) => 0,
        (None, false) => len - 1,
    };
    search.active_idx = Some(next);
    if let Some(sess) = session {
        scroll_to_active_match(sess.as_ref(), search);
    }
}

fn scroll_to_active_match(sess: &SessionHandle, search: &SearchOverlayState) {
    let Some(idx) = search.active_idx else {
        return;
    };
    let Some(m) = search.matches.get(idx) else {
        return;
    };
    let (cur_off, target_off) = {
        let term = sess.terminal.term.lock();
        let grid = term.grid();
        let cur_off = grid.display_offset() as i32;
        let rows = grid.screen_lines() as i32;
        let history = grid.history_size() as i32;
        let visible_top = -cur_off;
        let visible_bottom = visible_top + rows - 1;
        if m.grid_line >= visible_top && m.grid_line <= visible_bottom {
            return;
        }
        let desired_top_line = m.grid_line - rows / 2;
        let target_off = (-desired_top_line).clamp(0, history);
        (cur_off, target_off)
    };
    if target_off != cur_off {
        sess.terminal
            .scroll_display(Scroll::Delta(target_off - cur_off));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ams_core::{AppSettings, SessionKind, SessionStore};

    fn local_session() -> Arc<SessionHandle> {
        SessionHandle::new(
            "test-session".to_string(),
            "Test".to_string(),
            SessionKind::Local {
                shell: ShellType::PowerShell,
                command: "powershell.exe".to_string(),
                cwd: None,
            },
            ShellType::PowerShell,
            40,
            10,
            1000,
            None,
        )
    }

    #[test]
    fn fuzzy_score_orders_exact_prefix_substring_and_subsequence() {
        let exact = fuzzy_match_score("split", "split").unwrap();
        let prefix = fuzzy_match_score("split", "split horizontal").unwrap();
        let substring = fuzzy_match_score("split", "quick split").unwrap();
        let subsequence = fuzzy_match_score("sph", "split horizontal").unwrap();
        assert!(exact > prefix);
        assert!(prefix > substring);
        assert!(substring > subsequence);
        assert!(fuzzy_match_score("zzz", "split horizontal").is_none());
        assert_eq!(fuzzy_match_score("", "anything"), Some(0));
    }

    #[test]
    fn palette_builds_required_actions_and_sorts_fuzzy_matches() {
        let manager = SessionManager::new(SessionStore::default(), AppSettings::default());
        let shells = vec![DetectedShell {
            id: "powershell".to_string(),
            label: "Windows PowerShell".to_string(),
            shell_type: ShellType::PowerShell,
            command: "powershell.exe".to_string(),
            args: Vec::new(),
        }];
        let items = build_palette_items(&manager, &shells);

        assert!(items
            .iter()
            .any(|i| i.label == "New Local Shell" && i.shortcut == Some("Ctrl+T")));
        assert!(items
            .iter()
            .any(|i| i.label == "Split Horizontal" && i.shortcut == Some("Ctrl+Shift+D")));
        assert!(items
            .iter()
            .any(|i| i.label == "Split Vertical" && i.shortcut == Some("Ctrl+Shift+E")));
        assert!(items
            .iter()
            .any(|i| i.label == "Toggle Sidebar" && i.shortcut == Some("Ctrl+B")));
        assert!(items
            .iter()
            .any(|i| i.label == "Search Scrollback" && i.shortcut == Some("Ctrl+F")));
        assert!(items.iter().any(|i| i.label == "Toggle MultiExec"));
        assert!(items.iter().any(|i| i.label == "Open Settings"));

        for (preset, label) in [
            (LayoutPreset::Single, "1-Pane"),
            (LayoutPreset::TwoCols, "2-Col"),
            (LayoutPreset::TwoRows, "2-Row"),
            (LayoutPreset::FourGrid, "4-Grid"),
        ] {
            assert!(items.iter().any(|i| {
                i.label.contains(label)
                    && matches!(&i.action, AppAction::ApplyLayoutPreset(p) if *p == preset)
            }));
        }
        for th in ThemeName::ALL {
            assert!(items.iter().any(|i| {
                matches!(&i.action, AppAction::SwitchTheme(t) if *t == th)
                    && i.label == format!("Theme: {}", th.label())
            }));
        }
        for pack in IconPack::ALL {
            assert!(items.iter().any(|i| {
                matches!(&i.action, AppAction::SwitchIconPack(p) if *p == pack)
                    && i.label == format!("Icons: {}", pack.label())
            }));
        }

        let filtered = filter_palette_items(build_palette_items(&manager, &shells), "split");
        assert!(filtered.len() >= 2);
        assert!(filtered[0].label.to_lowercase().starts_with("split"));
        assert!(filtered[1].label.to_lowercase().starts_with("split"));
        assert!(filtered.iter().any(|i| i.label == "Split Horizontal"));
        assert!(filtered.iter().any(|i| i.label == "Split Vertical"));

        let fuzzy = filter_palette_items(build_palette_items(&manager, &shells), "thppr");
        assert!(fuzzy.iter().any(|i| i.label == "Theme: Paper Light"));
    }

    #[test]
    fn scroll_to_active_match_centers_offscreen_and_preserves_visible_view() {
        let sess = local_session();
        let mut data = String::new();
        for i in 0..120 {
            if i > 0 {
                data.push_str("\r\n");
            }
            data.push_str(&format!("marker_{i:03}_end"));
        }
        sess.terminal.feed_bytes(data.as_bytes());

        let matches = sess.terminal.search_scrollback("marker_010_end", true);
        assert_eq!(matches.len(), 1);
        let target_line = matches[0].grid_line;
        assert!(target_line < 0);
        let mut search = SearchOverlayState {
            open: true,
            query: "marker_010_end".to_string(),
            case_sensitive: true,
            matches,
            active_idx: Some(0),
            just_opened: false,
        };

        scroll_to_active_match(sess.as_ref(), &search);
        let (offset, expected, rows, history) = {
            let term = sess.terminal.term.lock();
            let grid = term.grid();
            let rows = grid.screen_lines() as i32;
            let history = grid.history_size() as i32;
            let expected = (-(target_line - rows / 2)).clamp(0, history);
            (grid.display_offset() as i32, expected, rows, history)
        };
        assert_eq!(offset, expected);
        assert!(offset > 0);
        assert!(target_line >= -offset && target_line <= -offset + rows - 1);
        let _ = history;

        // The active match is now visible, so re-running must not move the viewport.
        scroll_to_active_match(sess.as_ref(), &search);
        let offset_again = {
            let term = sess.terminal.term.lock();
            term.grid().display_offset() as i32
        };
        assert_eq!(offset_again, offset);

        // Jumping to an on-screen match near the live bottom returns to offset 0.
        let bottom_matches = sess.terminal.search_scrollback("marker_119_end", true);
        assert_eq!(bottom_matches.len(), 1);
        search.query = "marker_119_end".to_string();
        search.matches = bottom_matches;
        search.active_idx = Some(0);
        scroll_to_active_match(sess.as_ref(), &search);
        let offset_bottom = {
            let term = sess.terminal.term.lock();
            term.grid().display_offset() as i32
        };
        assert_eq!(offset_bottom, 0);

        search.active_idx = None;
        scroll_to_active_match(sess.as_ref(), &search);
        let offset_none = {
            let term = sess.terminal.term.lock();
            term.grid().display_offset() as i32
        };
        assert_eq!(offset_none, 0);
    }

    #[test]
    fn modals_render_in_a_headless_frame() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        atlas.ensure_loaded(&ctx);
        atlas.ensure_previews_loaded(&ctx);
        let theme = AppTheme::moba_graphite();
        theme.apply_egui_visuals(&ctx);
        let manager = SessionManager::new(SessionStore::default(), AppSettings::default());
        let shells = vec![DetectedShell {
            id: "powershell".to_string(),
            label: "Windows PowerShell".to_string(),
            shell_type: ShellType::PowerShell,
            command: "powershell.exe".to_string(),
            args: Vec::new(),
        }];

        let mut palette = CommandPaletteState::default();
        palette.open = true;
        palette.query = "theme".to_string();
        let mut settings_modal = SettingsModalState {
            open: true,
            port_buf: String::new(),
        };
        let mut session_editor = Some(SessionEditorState::new_ssh());
        let mut search = SearchOverlayState::default();
        search.open = true;
        search.just_opened = true;
        let mut actions = Vec::new();

        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            render_command_palette(
                ui.ctx(),
                &atlas,
                &mut palette,
                &manager,
                &shells,
                &theme,
                &mut actions,
            );
            render_settings_modal(
                ui.ctx(),
                &mut settings_modal,
                &manager,
                &atlas,
                &mut actions,
            );
            render_session_editor_modal(
                ui.ctx(),
                &atlas,
                &mut session_editor,
                &shells,
                &theme,
                &mut actions,
            );
            egui::CentralPanel::default().show(ui, |ui| {
                let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 500.0));
                render_search_overlay(ui, rect, &mut search, None, &theme);
            });
        });
        assert!(
            !output.shapes.is_empty(),
            "modals should paint shapes in a headless frame"
        );
        output.textures_delta.clear();
    }
}
