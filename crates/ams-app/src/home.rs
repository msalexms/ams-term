use std::sync::Arc;

use ams_core::{AgentPermissionMode, DetectedShell, SavedProtocol, SessionManager, ShellType};
use egui::{
    Align, Color32, CornerRadius, CursorIcon, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::actions::{AppAction, SidebarTab};
use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::theme::AppTheme;

const HOME_CONTENT_WIDTH: f32 = 860.0;
const TILE_SIZE: Vec2 = Vec2::new(198.0, 58.0);
const CARD_MIN_HEIGHT: f32 = 176.0;

#[allow(clippy::too_many_arguments)]
pub fn render_home_dashboard(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    manager: &Arc<SessionManager>,
    shells: &[DetectedShell],
    quick_connect: &mut String,
    agent_port: u16,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let saved = manager.saved_sessions();
    let favorites: Vec<_> = saved.iter().filter(|s| s.favorite).cloned().collect();
    let settings = manager.settings();
    let permission_mode = manager.permission_mode();
    let active_sessions = manager
        .list_sessions()
        .iter()
        .filter(|s| s.status.is_alive())
        .count();
    let token_opt = if settings.agent_require_token {
        Some(settings.agent_token.as_str())
    } else {
        None
    };
    let snippets = ams_agent::mcp_config_snippets(agent_port, token_opt);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(22.0);
            ui.horizontal(|ui| {
                ui.add_space(28.0);
                ui.vertical(|ui| {
                    let content_width = ui.available_width().min(HOME_CONTENT_WIDTH);
                    ui.set_width(content_width);

                    // Header banner + live status pill
                    ui.horizontal(|ui| {
                        atlas.image(ui, PixelIcon::Logo, 32.0);
                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new("ams-term")
                                    .size(21.0)
                                    .strong()
                                    .color(theme.fg_primary),
                            );
                            ui.label(
                                RichText::new(
                                    "Native Rust Terminal  •  SSH / SFTP / Tunnels  •  AI MCP Workspace",
                                )
                                .size(11.5)
                                .color(theme.fg_muted),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            render_status_pill(
                                ui,
                                active_sessions,
                                agent_port,
                                permission_mode,
                                theme,
                            );
                        });
                    });

                    ui.add_space(18.0);

                    // Quick Connect + New Session Row
                    egui::Frame::new()
                        .fill(theme.bg_panel)
                        .stroke(Stroke::new(1.0, theme.border))
                        .corner_radius(CornerRadius::same(3))
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                atlas.image(ui, PixelIcon::QuickConnect, 16.0);
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new("Quick SSH Connect")
                                        .size(12.5)
                                        .strong()
                                        .color(theme.fg_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new("Paste ssh user@host -p 2222")
                                            .size(10.5)
                                            .color(theme.fg_muted),
                                    );
                                });
                            });
                            ui.add_space(7.0);
                            ui.horizontal(|ui| {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(quick_connect)
                                        .hint_text("user@host[:22]  or  ssh user@host -p 2222")
                                        .desired_width(320.0),
                                );
                                let enter = resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                let connect_clicked =
                                    compact_button(ui, None, None, "Connect", true, theme);
                                if (connect_clicked || enter)
                                    && !quick_connect.trim().is_empty()
                                    && let Some(spec) = normalize_quick_connect(quick_connect)
                                {
                                    actions.push(AppAction::QuickConnectSsh(spec));
                                }
                                ui.add_space(4.0);
                                if compact_button(
                                    ui,
                                    Some(atlas),
                                    Some(PixelIcon::NewSession),
                                    "New Session Wizard",
                                    false,
                                    theme,
                                ) {
                                    actions.push(AppAction::OpenSessionEditor(None));
                                }
                                if compact_button(
                                    ui,
                                    Some(atlas),
                                    Some(PixelIcon::Key),
                                    "Import ~/.ssh/config",
                                    false,
                                    theme,
                                ) {
                                    actions.push(AppAction::ImportSshConfig);
                                }
                            });
                        });

                    ui.add_space(16.0);

                    // Local Shells full-card tiles
                    ui.label(
                        RichText::new("LOCAL SHELLS")
                            .size(11.0)
                            .strong()
                            .color(theme.fg_muted),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                        for sh in shells {
                            let icon = icon_for_shell_type(&sh.shell_type);
                            let subtitle = match &sh.shell_type {
                                ShellType::Wsl(_) => "WSL2",
                                _ => "Local Shell",
                            };
                            if full_card_tile(
                                ui, atlas, icon, &sh.label, subtitle, false, theme,
                            ) {
                                actions.push(AppAction::OpenLocalShell {
                                    shell: sh.id.clone(),
                                    title: Some(sh.label.clone()),
                                });
                            }
                        }
                    });

                    ui.add_space(16.0);

                    // Favorite Sessions full-card tiles
                    ui.label(
                        RichText::new("FAVORITE SESSIONS")
                            .size(11.0)
                            .strong()
                            .color(theme.fg_muted),
                    );
                    ui.add_space(6.0);
                    if favorites.is_empty() {
                        ui.label(
                            RichText::new(
                                "Star any saved session in the left Sessions tree to pin it here for 1-click launch.",
                            )
                            .size(12.0)
                            .color(theme.fg_muted),
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            for fav in &favorites {
                                let icon = if fav.protocol == SavedProtocol::Ssh {
                                    PixelIcon::SshServer
                                } else {
                                    icon_for_shell_type(&ShellType::from_shell_hint(
                                        fav.shell.as_deref(),
                                    ))
                                };
                                let sub = if fav.protocol == SavedProtocol::Ssh {
                                    if fav.username.trim().is_empty() {
                                        format!("{}:{}", fav.host, fav.port)
                                    } else {
                                        format!(
                                            "{}@{}:{}",
                                            fav.username, fav.host, fav.port
                                        )
                                    }
                                } else {
                                    match ShellType::from_shell_hint(fav.shell.as_deref()) {
                                        ShellType::Wsl(_) => "WSL2".to_string(),
                                        _ => "Local Shell".to_string(),
                                    }
                                };
                                if full_card_tile(
                                    ui, atlas, icon, &fav.name, &sub, true, theme,
                                ) {
                                    actions.push(AppAction::LaunchSavedSession(
                                        fav.id.clone(),
                                    ));
                                }
                            }
                        });
                    }

                    ui.add_space(18.0);

                    // AI Agent Quick-Connect + Keyboard Shortcuts split cards
                    ui.columns(2, |cols| {
                        egui::Frame::new()
                            .fill(theme.bg_panel)
                            .stroke(Stroke::new(1.0, theme.border))
                            .corner_radius(CornerRadius::same(3))
                            .inner_margin(egui::Margin::same(12))
                            .show(&mut cols[0], |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.set_min_height(CARD_MIN_HEIGHT);
                                ui.horizontal(|ui| {
                                    atlas.image(ui, PixelIcon::AiRobot, 18.0);
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new("AI Agent Quick-Connect (MCP)")
                                            .size(12.5)
                                            .strong()
                                            .color(theme.fg_primary),
                                    );
                                });
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    egui::Frame::new()
                                        .fill(theme.bg_surface)
                                        .stroke(Stroke::new(1.0, theme.border))
                                        .corner_radius(CornerRadius::same(3))
                                        .inner_margin(egui::Margin::symmetric(8, 5))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let mcp_dot = if agent_port > 0
                                                    && permission_mode
                                                        != AgentPermissionMode::Paused
                                                {
                                                    theme.status_ok
                                                } else if permission_mode
                                                    == AgentPermissionMode::Paused
                                                {
                                                    theme.status_warn
                                                } else {
                                                    theme.status_err
                                                };
                                                status_dot(ui, mcp_dot, 7.0);
                                                let (endpoint, endpoint_col) =
                                                    if agent_port > 0 {
                                                        (
                                                            format!(
                                                                "http://127.0.0.1:{agent_port}/mcp"
                                                            ),
                                                            theme.accent_secondary,
                                                        )
                                                    } else {
                                                        (
                                                            "MCP Offline".to_string(),
                                                            theme.fg_muted,
                                                        )
                                                    };
                                                ui.label(
                                                    RichText::new(endpoint)
                                                        .size(11.5)
                                                        .monospace()
                                                        .color(endpoint_col),
                                                );
                                            });
                                        });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let guard_dot =
                                            permission_mode_color(permission_mode, theme);
                                        egui::Frame::new()
                                            .fill(theme.bg_surface)
                                            .stroke(Stroke::new(1.0, theme.border))
                                            .corner_radius(CornerRadius::same(3))
                                            .inner_margin(egui::Margin::symmetric(8, 5))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    status_dot(ui, guard_dot, 7.0);
                                                    ui.label(
                                                        RichText::new(permission_mode.label())
                                                            .size(11.0)
                                                            .color(theme.fg_primary),
                                                    );
                                                });
                                            });
                                    });
                                });
                                ui.add_space(10.0);
                                ui.label(
                                    RichText::new("ONE-CLICK MCP CLIENT CONFIG")
                                        .size(10.0)
                                        .strong()
                                        .color(theme.fg_muted),
                                );
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                    if compact_button(
                                        ui,
                                        Some(atlas),
                                        Some(PixelIcon::Copy),
                                        "Copy OpenCode",
                                        false,
                                        theme,
                                    ) {
                                        actions.push(AppAction::CopyText {
                                            text: snippets.opencode.clone(),
                                            toast: "Copied OpenCode MCP config".to_string(),
                                        });
                                    }
                                    if compact_button(
                                        ui,
                                        Some(atlas),
                                        Some(PixelIcon::Copy),
                                        "Copy Claude Code",
                                        false,
                                        theme,
                                    ) {
                                        actions.push(AppAction::CopyText {
                                            text: snippets.claude_code.clone(),
                                            toast: "Copied Claude Code MCP config".to_string(),
                                        });
                                    }
                                    if compact_button(
                                        ui,
                                        Some(atlas),
                                        Some(PixelIcon::Copy),
                                        "Copy Cursor",
                                        false,
                                        theme,
                                    ) {
                                        actions.push(AppAction::CopyText {
                                            text: snippets.cursor.clone(),
                                            toast: "Copied Cursor MCP config".to_string(),
                                        });
                                    }
                                });
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    if compact_button(
                                        ui,
                                        Some(atlas),
                                        Some(PixelIcon::AiRobot),
                                        "View AI Hub",
                                        false,
                                        theme,
                                    ) {
                                        actions.push(AppAction::SelectSidebarTab(SidebarTab::AiHub));
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new("Live activity feed & guard mode")
                                                .size(10.5)
                                                .color(theme.fg_muted),
                                        );
                                    });
                                });
                            });

                        egui::Frame::new()
                            .fill(theme.bg_panel)
                            .stroke(Stroke::new(1.0, theme.border))
                            .corner_radius(CornerRadius::same(3))
                            .inner_margin(egui::Margin::same(12))
                            .show(&mut cols[1], |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.set_min_height(CARD_MIN_HEIGHT);
                                ui.horizontal(|ui| {
                                    atlas.image(ui, PixelIcon::CommandPalette, 18.0);
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new("Keyboard Shortcuts")
                                            .size(12.5)
                                            .strong()
                                            .color(theme.fg_primary),
                                    );
                                });
                                ui.add_space(8.0);
                                let shortcuts = [
                                    ("Ctrl+K", "Command Palette"),
                                    ("Ctrl+T", "New Shell Tab"),
                                    ("Ctrl+1..9", "Switch Tab"),
                                    ("Ctrl+Shift+D/E", "Split Pane"),
                                    ("Ctrl+F", "Search Scrollback"),
                                    ("Ctrl+B", "Toggle Sidebar"),
                                    ("Ctrl+/-", "Zoom"),
                                ];
                                let key_font = FontId::monospace(10.5);
                                let key_col_w = shortcuts
                                    .iter()
                                    .map(|(key, _)| {
                                        let width = ui
                                            .painter()
                                            .layout_no_wrap(
                                                (*key).to_string(),
                                                key_font.clone(),
                                                Color32::WHITE,
                                            )
                                            .size()
                                            .x;
                                        (width + 12.0).max(26.0)
                                    })
                                    .fold(0.0_f32, f32::max)
                                    + 10.0;
                                for (idx, (key, desc)) in shortcuts.iter().enumerate() {
                                    if idx > 0 {
                                        ui.add_space(4.0);
                                    }
                                    shortcut_row(
                                        ui, key, desc, key_col_w, &key_font, theme,
                                    );
                                }
                            });
                    });
                });
            });
        });
}

fn render_status_pill(
    ui: &mut Ui,
    active_sessions: usize,
    agent_port: u16,
    permission_mode: AgentPermissionMode,
    theme: &AppTheme,
) {
    egui::Frame::new()
        .fill(theme.bg_panel)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(3))
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            ui.horizontal(|ui| {
                let session_txt = if active_sessions == 1 {
                    "1 active session".to_string()
                } else {
                    format!("{active_sessions} active sessions")
                };
                ui.label(
                    RichText::new(session_txt)
                        .size(11.5)
                        .strong()
                        .color(theme.fg_primary),
                );
                ui.label(RichText::new("│").size(10.0).color(theme.border));

                let (mcp_txt, mcp_col) = if agent_port > 0 {
                    (format!("MCP :{agent_port}"), theme.accent_secondary)
                } else {
                    ("MCP Offline".to_string(), theme.fg_muted)
                };
                ui.label(RichText::new(mcp_txt).size(11.5).strong().color(mcp_col));
                ui.label(RichText::new("│").size(10.0).color(theme.border));

                let dot_col = permission_mode_color(permission_mode, theme);
                status_dot(ui, dot_col, 7.0);
                ui.label(
                    RichText::new(permission_mode.label())
                        .size(11.5)
                        .color(theme.fg_primary),
                );
            });
        });
}

fn permission_mode_color(mode: AgentPermissionMode, theme: &AppTheme) -> Color32 {
    match mode {
        AgentPermissionMode::FullAccess => theme.status_ok,
        AgentPermissionMode::ReadOnly => theme.status_warn,
        AgentPermissionMode::Paused => theme.status_err,
    }
}

fn status_dot(ui: &mut Ui, color: Color32, diameter: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), diameter * 0.5, color);
    response
}

#[allow(clippy::too_many_arguments)]
fn full_card_tile(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    title: &str,
    subtitle: &str,
    starred: bool,
    theme: &AppTheme,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(TILE_SIZE, Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(3);
    let fill = if hovered {
        theme.bg_hover
    } else {
        theme.bg_panel
    };
    let border = if hovered { theme.accent } else { theme.border };

    let title_font = FontId::proportional(12.5);
    let subtitle_font = FontId::proportional(10.5);
    let icon_rect = Rect::from_min_size(
        Pos2::new(
            (rect.left() + 10.0).round(),
            (rect.center().y - 12.0).round(),
        ),
        Vec2::splat(24.0),
    );
    let text_left = icon_rect.right() + 9.0;
    let star_space = if starred { 17.0 } else { 0.0 };
    let max_text_w = (rect.right() - 9.0 - star_space - text_left).max(0.0);
    let title_text = elide_text(ui, title, title_font.clone(), max_text_w);
    let subtitle_text = elide_text(ui, subtitle, subtitle_font.clone(), max_text_w);
    let title_galley = ui
        .painter()
        .layout_no_wrap(title_text, title_font, Color32::WHITE);
    let subtitle_galley = ui
        .painter()
        .layout_no_wrap(subtitle_text, subtitle_font, Color32::WHITE);
    let title_h = title_galley.size().y;
    let subtitle_h = subtitle_galley.size().y;
    let text_block_h = title_h + 1.0 + subtitle_h;
    let text_top = (rect.center().y - text_block_h * 0.5).round();

    let painter = ui.painter();
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(rect, radius, Stroke::new(1.0, border), StrokeKind::Inside);
    atlas.paint(painter, icon, icon_rect, Color32::WHITE);
    painter.galley_with_override_text_color(
        Pos2::new(text_left.round(), text_top),
        title_galley,
        theme.fg_primary,
    );
    painter.galley_with_override_text_color(
        Pos2::new(text_left.round(), text_top + title_h + 1.0),
        subtitle_galley,
        theme.fg_muted,
    );
    if starred {
        let star_rect = Rect::from_min_size(
            Pos2::new((rect.right() - 16.0).round(), (rect.top() + 6.0).round()),
            Vec2::splat(12.0),
        );
        atlas.paint(painter, PixelIcon::StarFilled, star_rect, theme.status_warn);
    }

    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!("{title}\n{subtitle}"))
        .clicked()
}

fn compact_button(
    ui: &mut Ui,
    atlas: Option<&PixelIconAtlas>,
    icon: Option<PixelIcon>,
    label: &str,
    accent_fill: bool,
    theme: &AppTheme,
) -> bool {
    let font = FontId::proportional(11.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, Color32::WHITE);
    let icon_size = if icon.is_some() { 16.0 } else { 0.0 };
    let gap = if icon.is_some() { 5.0 } else { 0.0 };
    let pad_x = 10.0;
    let height = 28.0;
    let min_width = if accent_fill { 76.0 } else { 0.0 };
    let width = (pad_x * 2.0 + icon_size + gap + galley.size().x).max(min_width);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(3);

    let (fill, stroke, text_col) = if accent_fill {
        let fill = if hovered {
            theme.accent.gamma_multiply(0.86)
        } else {
            theme.accent
        };
        let text_col = if theme.is_dark_ui {
            theme.bg_terminal
        } else {
            theme.bg_surface
        };
        (fill, Stroke::new(1.0, theme.accent), text_col)
    } else {
        let fill = if hovered {
            theme.bg_hover
        } else {
            theme.bg_surface
        };
        let stroke = if hovered {
            Stroke::new(1.0, theme.accent)
        } else {
            Stroke::new(1.0, theme.border)
        };
        (fill, stroke, theme.fg_primary)
    };

    let content_w = icon_size + gap + galley.size().x;
    let start_x = (rect.center().x - content_w * 0.5).round();
    let text_y = (rect.center().y - galley.size().y * 0.5).round();
    let painter = ui.painter();
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
    let text_x = if let (Some(atlas), Some(icon)) = (atlas, icon) {
        let icon_rect = Rect::from_min_size(
            Pos2::new(start_x, (rect.center().y - icon_size * 0.5).round()),
            Vec2::splat(icon_size),
        );
        atlas.paint(painter, icon, icon_rect, Color32::WHITE);
        icon_rect.right() + gap
    } else {
        start_x
    };
    painter.galley_with_override_text_color(Pos2::new(text_x.round(), text_y), galley, text_col);

    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn shortcut_row(
    ui: &mut Ui,
    key: &str,
    desc: &str,
    key_col_w: f32,
    key_font: &FontId,
    theme: &AppTheme,
) {
    let row_w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, 18.0), Sense::hover());
    let key_galley = ui
        .painter()
        .layout_no_wrap(key.to_string(), key_font.clone(), Color32::WHITE);
    let desc_galley =
        ui.painter()
            .layout_no_wrap(desc.to_string(), FontId::proportional(11.0), Color32::WHITE);
    let keycap_w = (key_galley.size().x + 12.0).max(26.0);
    let keycap_rect = Rect::from_min_size(
        Pos2::new(rect.left().round(), (rect.center().y - 9.0).round()),
        Vec2::new(keycap_w.round(), 18.0),
    );
    let painter = ui.painter();
    let radius = CornerRadius::same(2);
    painter.rect_filled(keycap_rect, radius, theme.bg_surface);
    painter.rect_stroke(
        keycap_rect,
        radius,
        Stroke::new(1.0, theme.border),
        StrokeKind::Inside,
    );
    painter.galley_with_override_text_color(
        Pos2::new(
            (keycap_rect.center().x - key_galley.size().x * 0.5).round(),
            (keycap_rect.center().y - key_galley.size().y * 0.5).round(),
        ),
        key_galley,
        theme.fg_primary,
    );
    let desc_x = rect.left() + key_col_w;
    painter.galley_with_override_text_color(
        Pos2::new(
            desc_x.round(),
            (rect.center().y - desc_galley.size().y * 0.5).round(),
        ),
        desc_galley,
        theme.fg_muted,
    );
}

fn elide_text(ui: &Ui, text: &str, font: FontId, max_width: f32) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    let painter = ui.painter();
    let full = painter.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE);
    if full.size().x <= max_width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let mut candidate: String = chars.iter().collect();
        candidate.push('…');
        let width = painter
            .layout_no_wrap(candidate.clone(), font.clone(), Color32::WHITE)
            .size()
            .x;
        if width <= max_width {
            return candidate;
        }
    }
    "…".to_string()
}

/// Normalizes the home quick-connect input before dispatching.
///
/// Accepts both the compact `user@host[:port]` form and pasted ssh commands
/// such as `ssh user@host -p 2222` (also `-p2222`, `-l user`, `--port`), and
/// rewrites the port into the inline `user@host:port` form expected by the
/// SSH request parser.
fn normalize_quick_connect(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut body = trimmed;
    let bytes = body.as_bytes();
    if bytes.len() >= 4 && bytes[..3].eq_ignore_ascii_case(b"ssh") && bytes[3].is_ascii_whitespace()
    {
        body = body[3..].trim_start();
    }

    let tokens: Vec<&str> = body.split_whitespace().collect();
    let mut port: Option<&str> = None;
    let mut login: Option<&str> = None;
    let mut positional: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i];
        match tok {
            "-p" | "--port" => {
                if let Some(next) = tokens.get(i + 1)
                    && next.parse::<u16>().is_ok()
                {
                    port = Some(next);
                    i += 2;
                    continue;
                }
            }
            "-l" => {
                if let Some(next) = tokens.get(i + 1) {
                    login = Some(next);
                    i += 2;
                    continue;
                }
            }
            "-i" | "-o" | "-F" | "-J" | "-L" | "-R" | "-D" | "-b" | "-c" | "-E" | "-m" | "-O"
            | "-Q" | "-S" | "-W" | "-w" => {
                i += 2;
                continue;
            }
            _ => {
                if let Some(rest) = tok.strip_prefix("-p")
                    && !rest.is_empty()
                    && rest.parse::<u16>().is_ok()
                {
                    port = Some(rest);
                    i += 1;
                    continue;
                }
                if !tok.starts_with('-') {
                    positional.push(tok);
                }
            }
        }
        i += 1;
    }

    let mut target = positional
        .iter()
        .rev()
        .find(|t| t.contains('@'))
        .copied()
        .or_else(|| positional.last().copied())?
        .to_string();

    if let Some(user) = login
        && !target.contains('@')
    {
        target = format!("{user}@{target}");
    }

    if let Some(p) = port {
        if let Some((host, existing)) = target.rsplit_once(':')
            && !host.is_empty()
            && existing.parse::<u16>().is_ok()
        {
            target = host.to_string();
        }
        target.push(':');
        target.push_str(p);
    }

    Some(target)
}

pub fn icon_for_shell_type(sh: &ShellType) -> PixelIcon {
    match sh {
        ShellType::PowerShell | ShellType::Pwsh => PixelIcon::ShellPowerShell,
        ShellType::Cmd => PixelIcon::ShellCmd,
        ShellType::Wsl(_) => PixelIcon::ShellWsl,
        ShellType::Bash => PixelIcon::ShellBash,
        ShellType::PosixSsh => PixelIcon::SshServer,
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_quick_connect;

    #[test]
    fn normalizes_quick_connect_inputs() {
        assert_eq!(
            normalize_quick_connect("user@host").as_deref(),
            Some("user@host")
        );
        assert_eq!(
            normalize_quick_connect("user@host:2200").as_deref(),
            Some("user@host:2200")
        );
        assert_eq!(
            normalize_quick_connect("ssh user@host -p 2222").as_deref(),
            Some("user@host:2222")
        );
        assert_eq!(
            normalize_quick_connect("ssh -p 2200 admin@example.com").as_deref(),
            Some("admin@example.com:2200")
        );
        assert_eq!(
            normalize_quick_connect("  SSH   root@10.0.0.5   -p   2022 ").as_deref(),
            Some("root@10.0.0.5:2022")
        );
        assert_eq!(
            normalize_quick_connect("ssh user@host -p2222").as_deref(),
            Some("user@host:2222")
        );
        assert_eq!(
            normalize_quick_connect("user@host:2200 -p 2222").as_deref(),
            Some("user@host:2222")
        );
        assert_eq!(
            normalize_quick_connect("ssh -i id_ed25519 user@host").as_deref(),
            Some("user@host")
        );
        assert_eq!(
            normalize_quick_connect("ssh -l admin example.com").as_deref(),
            Some("admin@example.com")
        );
        assert_eq!(normalize_quick_connect("   ").as_deref(), None);
        assert_eq!(normalize_quick_connect("-p 2222").as_deref(), None);
    }
}
