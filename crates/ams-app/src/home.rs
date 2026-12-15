use std::sync::Arc;

use ams_core::{DetectedShell, SavedProtocol, SessionManager, ShellType};
use egui::{CornerRadius, RichText, Stroke, Ui, Vec2};

use crate::actions::AppAction;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::theme::AppTheme;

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

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(24.0);
            ui.horizontal(|ui| {
                ui.add_space(28.0);
                ui.vertical(|ui| {
                    ui.set_max_width(860.0);

                    // Header banner
                    ui.horizontal(|ui| {
                        atlas.image(ui, PixelIcon::Logo, 36.0);
                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("ams-term")
                                    .size(20.0)
                                    .strong()
                                    .color(theme.fg_primary),
                            );
                            ui.label(
                                RichText::new(
                                    "Native Rust Terminal  •  SSH / SFTP / Tunnels  •  AI MCP Workspace",
                                )
                                .size(12.0)
                                .color(theme.fg_muted),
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
                            ui.horizontal(|ui| {
                                atlas.image(ui, PixelIcon::QuickConnect, 18.0);
                                ui.label(
                                    RichText::new("Quick SSH Connect")
                                        .size(12.5)
                                        .strong()
                                        .color(theme.fg_primary),
                                );
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(quick_connect)
                                        .hint_text("user@host[:22]")
                                        .desired_width(300.0),
                                );
                                let enter = resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                if (ui.button("Connect").clicked() || enter)
                                    && !quick_connect.trim().is_empty()
                                {
                                    actions.push(AppAction::QuickConnectSsh(
                                        quick_connect.trim().to_string(),
                                    ));
                                }
                                ui.add_space(8.0);
                                if ui.button("New Session Wizard...").clicked() {
                                    actions.push(AppAction::OpenSessionEditor(None));
                                }
                                if ui.button("Import ~/.ssh/config").clicked() {
                                    actions.push(AppAction::ImportSshConfig);
                                }
                            });
                        });

                    ui.add_space(14.0);

                    // Local Shells Strip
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
                            let btn = egui::Frame::new()
                                .fill(theme.bg_panel)
                                .stroke(Stroke::new(1.0, theme.border))
                                .corner_radius(CornerRadius::same(3))
                                .inner_margin(egui::Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        atlas.image(ui, icon, 18.0);
                                        ui.add_space(4.0);
                                        if ui
                                            .selectable_label(
                                                false,
                                                RichText::new(&sh.label)
                                                    .size(12.0)
                                                    .color(theme.fg_primary),
                                            )
                                            .clicked()
                                        {
                                            actions.push(AppAction::OpenLocalShell {
                                                shell: sh.id.clone(),
                                                title: Some(sh.label.clone()),
                                            });
                                        }
                                    });
                                });
                            let _ = btn;
                        }
                    });

                    ui.add_space(16.0);

                    // Favorites Grid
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
                            for fav in favorites {
                                let icon = if fav.protocol == SavedProtocol::Ssh {
                                    PixelIcon::SshServer
                                } else {
                                    icon_for_shell_type(&ShellType::from_shell_hint(
                                        fav.shell.as_deref(),
                                    ))
                                };
                                egui::Frame::new()
                                    .fill(theme.bg_panel)
                                    .stroke(Stroke::new(1.0, theme.border))
                                    .corner_radius(CornerRadius::same(3))
                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            atlas.image(ui, icon, 18.0);
                                            ui.vertical(|ui| {
                                                if ui
                                                    .selectable_label(
                                                        false,
                                                        RichText::new(&fav.name)
                                                            .size(12.5)
                                                            .strong()
                                                            .color(theme.fg_primary),
                                                    )
                                                    .clicked()
                                                {
                                                    actions.push(AppAction::LaunchSavedSession(
                                                        fav.id.clone(),
                                                    ));
                                                }
                                                let sub = if fav.protocol == SavedProtocol::Ssh {
                                                    format!(
                                                        "{}@{}:{}",
                                                        fav.username, fav.host, fav.port
                                                    )
                                                } else {
                                                    fav.shell
                                                        .clone()
                                                        .unwrap_or_else(|| "local".to_string())
                                                };
                                                ui.label(
                                                    RichText::new(sub)
                                                        .size(10.5)
                                                        .color(theme.fg_muted),
                                                );
                                            });
                                        });
                                    });
                            }
                        });
                    }

                    ui.add_space(18.0);

                    // AI MCP + Shortcuts split cards
                    ui.columns(2, |cols| {
                        egui::Frame::new()
                            .fill(theme.bg_panel)
                            .stroke(Stroke::new(1.0, theme.border))
                            .corner_radius(CornerRadius::same(3))
                            .inner_margin(egui::Margin::same(12))
                            .show(&mut cols[0], |ui| {
                                ui.horizontal(|ui| {
                                    atlas.image(ui, PixelIcon::AiRobot, 18.0);
                                    ui.label(
                                        RichText::new("AI Agent MCP Bridge")
                                            .size(12.5)
                                            .strong()
                                            .color(theme.fg_primary),
                                    );
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!("http://127.0.0.1:{agent_port}/mcp"))
                                        .size(11.5)
                                        .monospace()
                                        .color(theme.accent_secondary),
                                );
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Open AI Hub").clicked() {
                                        actions.push(AppAction::SelectSidebarTab(
                                            crate::actions::SidebarTab::AiHub,
                                        ));
                                    }
                                    if ui.button("Copy URL").clicked() {
                                        actions.push(AppAction::CopyText {
                                            text: format!("http://127.0.0.1:{agent_port}/mcp"),
                                            toast: "Copied MCP URL".to_string(),
                                        });
                                    }
                                });
                            });

                        egui::Frame::new()
                            .fill(theme.bg_panel)
                            .stroke(Stroke::new(1.0, theme.border))
                            .corner_radius(CornerRadius::same(3))
                            .inner_margin(egui::Margin::same(12))
                            .show(&mut cols[1], |ui| {
                                ui.horizontal(|ui| {
                                    atlas.image(ui, PixelIcon::CommandPalette, 18.0);
                                    ui.label(
                                        RichText::new("Quick Shortcuts")
                                            .size(12.5)
                                            .strong()
                                            .color(theme.fg_primary),
                                    );
                                });
                                ui.add_space(4.0);
                                for (k, desc) in [
                                    ("Ctrl+T", "New PowerShell tab"),
                                    ("Ctrl+Shift+D / E", "Split Horizontal / Vertical"),
                                    ("Ctrl+K", "Command Palette"),
                                    ("Ctrl+F", "Search Scrollback"),
                                    ("Ctrl+B", "Toggle Sidebar"),
                                ] {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(k)
                                                .size(11.0)
                                                .monospace()
                                                .color(theme.accent),
                                        );
                                        ui.label(
                                            RichText::new(desc).size(11.0).color(theme.fg_muted),
                                        );
                                    });
                                }
                            });
                    });
                });
            });
        });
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
