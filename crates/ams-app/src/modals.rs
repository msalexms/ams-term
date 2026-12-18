use std::collections::VecDeque;
use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Scroll};
use ams_core::{
    AuthMethod, DetectedShell, ExplorerDensity, IconPack, SavedProtocol, SearchMatch, SessionHandle,
    SessionManager, ShellType, ThemeName,
};
use egui::{
    Align, Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::actions::{
    AppAction, PendingHostKey, SessionEditorState, SnippetEditorState, SnippetPromptState,
    WizardProtocol,
};
use crate::home::icon_for_shell_type;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas, icon_button};
use crate::split_pane::{LayoutPreset, SplitDir};
use crate::theme::AppTheme;

#[derive(Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub just_opened: bool,
    selected_idx: usize,
    last_query: String,
    /// Base palette items, built once when the palette opens and dropped on close.
    items: Option<Vec<PaletteItem>>,
    /// Filtered items for the current `query`, recomputed only when the query changes.
    filtered: Option<(String, Vec<PaletteItem>)>,
}

#[derive(Default)]
pub struct SettingsModalState {
    pub open: bool,
    pub port_buf: String,
    pub tab: SettingsTab,
    /// Command id waiting for its new shortcut to be pressed.
    pub capturing: Option<String>,
    pub shortcut_msg: Option<String>,
    pub shortcut_filter: String,
    /// Trusted servers shown in the Sessions tab, loaded when it is opened or changed.
    pub known_hosts: Option<Vec<(String, String, String)>>,
    pub update: UpdateUi,
}

/// What the About tab shows about updates.
#[derive(Default, Clone)]
pub enum UpdateUi {
    #[default]
    Unknown,
    Checking,
    UpToDate,
    Available(ams_core::update::Release),
    Failed(String),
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

fn style_modal_scrollbars(ui: &mut Ui, theme: &AppTheme) {
    ui.style_mut().spacing.scroll = egui::style::ScrollStyle::solid();
    ui.style_mut().spacing.scroll.bar_width = 7.0;
    ui.style_mut().spacing.scroll.bar_inner_margin = 5.0;
    ui.style_mut().spacing.scroll.handle_min_length = 28.0;
    let vis = ui.visuals_mut();
    vis.widgets.inactive.bg_fill = theme.fg_muted.gamma_multiply(0.55);
    vis.widgets.hovered.bg_fill = theme.fg_muted;
    vis.widgets.active.bg_fill = theme.accent;
}

fn editor_modal_frame(theme: &AppTheme) -> egui::Frame {
    egui::Frame::new()
        .fill(theme.bg_surface)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(16))
        .shadow(egui::Shadow {
            offset: [0, 18],
            blur: 44,
            spread: 0,
            color: Color32::from_black_alpha(if theme.is_dark_ui { 145 } else { 52 }),
        })
        .inner_margin(egui::Margin::ZERO)
}

fn form_label(ui: &mut Ui, label: &str, theme: &AppTheme) {
    ui.label(
        RichText::new(label)
            .size(10.5)
            .color(theme.fg_muted),
    );
}

fn styled_input_sized(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    password: bool,
    width: f32,
    theme: &AppTheme,
) -> Response {
    let width = width.max(48.0);
    let inner_w = (width - 24.0).max(24.0);
    egui::Frame::new()
        .fill(theme.bg_panel)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::symmetric(11, 5))
        .show(ui, |ui| {
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.add(
                egui::TextEdit::singleline(value)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .font(FontId::proportional(13.0))
                    .text_color(theme.fg_primary)
                    .hint_text(hint)
                    .password(password)
                    .desired_width(inner_w),
            )
        })
        .inner
}

fn form_field(
    ui: &mut Ui,
    label: &str,
    value: &mut String,
    hint: &str,
    password: bool,
    theme: &AppTheme,
) {
    form_label(ui, label, theme);
    let w = ui.available_width();
    styled_input_sized(ui, value, hint, password, w, theme);
}

fn styled_multiline(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    rows: usize,
    theme: &AppTheme,
) -> Response {
    let w = ui.available_width();
    let inner_w = (w - 24.0).max(48.0);
    egui::Frame::new()
        .fill(theme.bg_panel)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.add(
                egui::TextEdit::multiline(value)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .font(FontId::monospace(12.5))
                    .text_color(theme.fg_primary)
                    .hint_text(hint)
                    .desired_rows(rows)
                    .desired_width(inner_w),
            )
        })
        .inner
}

fn protocol_card(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    title: &str,
    subtitle: &str,
    selected: bool,
    theme: &AppTheme,
) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 58.0), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let fill = if selected {
        Color32::from_rgba_unmultiplied(theme.accent.r(), theme.accent.g(), theme.accent.b(), 34)
    } else if hovered {
        theme.bg_hover
    } else {
        theme.bg_panel
    };
    painter.rect_filled(rect, CornerRadius::same(11), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(11),
        Stroke::new(
            if selected { 1.5 } else { 1.0 },
            if selected {
                theme.accent
            } else {
                theme.border
            },
        ),
        StrokeKind::Inside,
    );
    let icon_plate = Rect::from_min_size(
        Pos2::new(rect.left() + 11.0, rect.top() + 13.0),
        Vec2::splat(32.0),
    );
    painter.rect_filled(
        icon_plate,
        CornerRadius::same(9),
        if selected {
            Color32::from_rgba_unmultiplied(theme.accent.r(), theme.accent.g(), theme.accent.b(), 42)
        } else {
            theme.bg_panel
        },
    );
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_center_size(icon_plate.center(), Vec2::splat(18.0)),
        if selected { theme.accent } else { theme.fg_muted },
    );
    painter.text(
        Pos2::new(rect.left() + 51.0, rect.center().y - 7.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(12.5),
        theme.fg_primary,
    );
    painter.text(
        Pos2::new(rect.left() + 51.0, rect.center().y + 8.0),
        Align2::LEFT_CENTER,
        subtitle,
        FontId::proportional(10.0),
        theme.fg_muted,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn choice_chip(ui: &mut Ui, label: &str, selected: bool, theme: &AppTheme) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(12.0), Color32::WHITE);
    let width = galley.size().x + 24.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let fill = if selected {
        Color32::from_rgba_unmultiplied(theme.accent.r(), theme.accent.g(), theme.accent.b(), 38)
    } else if hovered {
        theme.bg_hover
    } else {
        theme.bg_panel
    };
    painter.rect_filled(rect, CornerRadius::same(8), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(
            1.0,
            if selected {
                theme.accent.gamma_multiply(0.75)
            } else {
                theme.border
            },
        ),
        StrokeKind::Inside,
    );
    painter.galley_with_override_text_color(
        Pos2::new(
            (rect.center().x - galley.size().x * 0.5).round(),
            (rect.center().y - galley.size().y * 0.5).round(),
        ),
        galley,
        if selected {
            theme.fg_primary
        } else {
            theme.fg_muted
        },
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn editor_button(ui: &mut Ui, label: &str, primary: bool, theme: &AppTheme) -> bool {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(12.5), Color32::WHITE);
    let width = (galley.size().x + 28.0).max(66.0);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(9);
    let painter = ui.painter();
    if primary {
        let fill = if response.is_pointer_button_down_on() {
            theme.accent.gamma_multiply(0.82)
        } else if hovered {
            theme.accent.gamma_multiply(0.92)
        } else {
            theme.accent
        };
        painter.rect_filled(rect, radius, fill);
        painter.galley_with_override_text_color(
            Pos2::new(
                (rect.center().x - galley.size().x * 0.5).round(),
                (rect.center().y - galley.size().y * 0.5).round(),
            ),
            galley,
            theme.on_accent(),
        );
    } else {
        let fill = if hovered { theme.bg_hover } else { theme.bg_panel };
        painter.rect_filled(rect, radius, fill);
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(
                1.0,
                if hovered {
                    theme.accent.gamma_multiply(0.5)
                } else {
                    theme.border
                },
            ),
            StrokeKind::Inside,
        );
        painter.galley_with_override_text_color(
            Pos2::new(
                (rect.center().x - galley.size().x * 0.5).round(),
                (rect.center().y - galley.size().y * 0.5).round(),
            ),
            galley,
            theme.fg_primary,
        );
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

fn editor_error_banner(ui: &mut Ui, message: &str, theme: &AppTheme) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(
            theme.status_err.r(),
            theme.status_err.g(),
            theme.status_err.b(),
            28,
        ))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(
                theme.status_err.r(),
                theme.status_err.g(),
                theme.status_err.b(),
                90,
            ),
        ))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(message)
                    .size(11.5)
                    .color(theme.status_err),
            );
        });
}

/// Private keys found in `~/.ssh` (name, full path), so users can pick one with a click.
fn discover_ssh_keys() -> Vec<(String, String)> {
    let Some(home) = ams_core::storage::home_dir() else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(home.join(".ssh")) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String)> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !path.is_file() {
                return None;
            }
            let name = path.file_name()?.to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            let has_pub = std::path::Path::new(&format!("{}.pub", path.display())).exists();
            let looks_like_key = (lower.starts_with("id_") && !lower.ends_with(".pub"))
                || lower.ends_with(".pem")
                || lower.ends_with(".key")
                || has_pub;
            looks_like_key.then(|| (name, path.to_string_lossy().into_owned()))
        })
        .collect();
    out.sort();
    out
}

pub fn render_session_editor_modal(
    ctx: &Context,
    atlas: &PixelIconAtlas,
    editor_opt: &mut Option<SessionEditorState>,
    shells: &[DetectedShell],
    jump_candidates: &[String],
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(ed) = editor_opt.as_mut() else {
        return;
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        actions.push(AppAction::CloseSessionEditor);
        return;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.any()) && ctx.text_edit_focused()
    {
        actions.push(AppAction::SaveSessionEditor { and_connect: true });
        return;
    }

    let is_ssh = ed.wizard_proto == WizardProtocol::Ssh;
    let title = if ed.is_new {
        if is_ssh {
            "New SSH session"
        } else {
            "New local session"
        }
    } else if is_ssh {
        "Edit SSH session"
    } else {
        "Edit local session"
    };
    let mut close_clicked = false;

    egui::Window::new(if ed.is_new {
        "New Session"
    } else {
        "Edit Session"
    })
    .title_bar(false)
    .collapsible(false)
    .resizable(false)
    .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
    .fixed_size(Vec2::new(540.0, 700.0))
    .frame(editor_modal_frame(theme))
    .show(ctx, |ui| {
        // Header
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(22, 15))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                    atlas.paint_colored(
                        ui.painter(),
                        if is_ssh {
                            PixelIcon::SshServer
                        } else {
                            PixelIcon::ShellPowerShell
                        },
                        icon_rect,
                        theme.accent,
                    );
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new(title)
                                .size(17.0)
                                .color(theme.fg_primary),
                        );
                        ui.label(
                            RichText::new(if is_ssh {
                                "Save a host or connect right away"
                            } else {
                                "Pick a shell and optional startup folder"
                            })
                            .size(11.0)
                            .color(theme.fg_muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, atlas, PixelIcon::Close, 13.0, "Close").clicked() {
                            close_clicked = true;
                        }
                        if favorite_toggle_button(ui, atlas, ed.favorite, theme).clicked() {
                            ed.favorite = !ed.favorite;
                        }
                    });
                });
            });
        ui.separator();

        // Scrollable form
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(22, 14))
            .show(ui, |ui| {
                style_modal_scrollbars(ui, theme);
                let card_gap = 8.0;
                let card_w = ((ui.available_width() - card_gap * 2.0) / 3.0).floor();
                ui.spacing_mut().item_spacing.x = card_gap;
                ui.horizontal(|ui| {
                    for (proto, icon, label, sub) in [
                        (WizardProtocol::Ssh, PixelIcon::SshServer, "SSH", "Remote host"),
                        (
                            WizardProtocol::LocalShell,
                            PixelIcon::ShellPowerShell,
                            "Local shell",
                            "PowerShell, cmd, bash",
                        ),
                        (WizardProtocol::Wsl, PixelIcon::ShellWsl, "WSL", "Linux distro"),
                    ] {
                        let resp = ui.allocate_ui_with_layout(
                            Vec2::new(card_w, 58.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                protocol_card(
                                    ui,
                                    atlas,
                                    icon,
                                    label,
                                    sub,
                                    ed.wizard_proto == proto,
                                    theme,
                                )
                            },
                        );
                        if resp.inner.clicked() {
                            ed.wizard_proto = proto;
                        }
                    }
                });
                ui.add_space(12.0);

                egui::ScrollArea::vertical()
                    .id_salt("ams_session_editor_scroll")
                    .max_height(430.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 5.0;
                        form_field(
                            ui,
                            "SESSION NAME",
                            &mut ed.name,
                            "e.g. Production API",
                            false,
                            theme,
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("COLOR").size(10.0).color(theme.fg_muted));
                            ui.add_space(6.0);
                            for c in 0u8..=6 {
                                let (r, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(
                                    crate::sidebar::session_color_name(c),
                                );
                                match crate::sidebar::session_color(c) {
                                    Some(col) => {
                                        ui.painter().circle_filled(r.center(), 6.5, col);
                                    }
                                    None => {
                                        ui.painter().circle_stroke(r.center(), 6.5, Stroke::new(1.0, theme.fg_muted));
                                    }
                                }
                                if ed.color == c {
                                    ui.painter().circle_stroke(r.center(), 9.0, Stroke::new(1.5, theme.fg_primary));
                                }
                                if resp.clicked() {
                                    ed.color = c;
                                }
                            }
                            ui.label(RichText::new("a label to tell servers apart (e.g. red = production)").size(10.0).color(theme.fg_muted));
                        });
                        ui.add_space(6.0);
                        ui.columns(2, |cols| {
                            form_field(
                                &mut cols[0],
                                "FOLDER",
                                &mut ed.folder,
                                "Optional group",
                                false,
                                theme,
                            );
                            match ed.wizard_proto {
                                WizardProtocol::Ssh => form_field(
                                    &mut cols[1],
                                    "REMOTE HOST",
                                    &mut ed.host,
                                    "server.example.com",
                                    false,
                                    theme,
                                ),
                                WizardProtocol::LocalShell => form_field(
                                    &mut cols[1],
                                    "WORKING DIRECTORY",
                                    &mut ed.cwd,
                                    "Optional folder path",
                                    false,
                                    theme,
                                ),
                                WizardProtocol::Wsl => form_field(
                                    &mut cols[1],
                                    "STARTING DIRECTORY",
                                    &mut ed.cwd,
                                    "Optional path",
                                    false,
                                    theme,
                                ),
                            }
                        });
                        ui.add_space(6.0);

                        match ed.wizard_proto {
                            WizardProtocol::Ssh => {
                                ui.columns(2, |cols| {
                                    form_field(
                                        &mut cols[0],
                                        "USERNAME",
                                        &mut ed.username,
                                        "root",
                                        false,
                                        theme,
                                    );
                                    form_field(
                                        &mut cols[1],
                                        "PORT",
                                        &mut ed.port_str,
                                        "22",
                                        false,
                                        theme,
                                    );
                                });
                                ui.add_space(6.0);

                                form_label(ui, "AUTHENTICATION", theme);
                                ui.horizontal(|ui| {
                                    for (method, label) in [
                                        (AuthMethod::Auto, "Auto"),
                                        (AuthMethod::Password, "Password"),
                                        (AuthMethod::KeyFile, "Private key"),
                                    ] {
                                        if choice_chip(
                                            ui,
                                            label,
                                            ed.auth_method == method,
                                            theme,
                                        )
                                        .clicked()
                                        {
                                            ed.auth_method = method;
                                        }
                                    }
                                });
                                ui.add_space(4.0);

                                if ed.auth_method != AuthMethod::KeyFile {
                                    form_field(
                                        ui,
                                        "PASSWORD",
                                        &mut ed.password,
                                        "Stored securely in Windows Credential Manager",
                                        true,
                                        theme,
                                    );
                                    ui.add_space(6.0);
                                }

                                form_label(
                                    ui,
                                    if ed.auth_method == AuthMethod::KeyFile {
                                        "PRIVATE KEY (required)"
                                    } else {
                                        "PRIVATE KEY (optional)"
                                    },
                                    theme,
                                );
                                let row_w = ui.available_width();
                                ui.horizontal(|ui| {
                                    let browse_w = 88.0;
                                    styled_input_sized(
                                        ui,
                                        &mut ed.key_path,
                                        "~/.ssh/id_ed25519",
                                        false,
                                        (row_w - browse_w - 8.0).max(80.0),
                                        theme,
                                    );
                                    if editor_button(ui, "Browse…", false, theme)
                                        && let Some(path) = rfd::FileDialog::new().pick_file()
                                    {
                                        ed.key_path = path.to_string_lossy().into_owned();
                                    }
                                });
                                let found = ed
                                    .discovered_ssh_keys
                                    .get_or_insert_with(discover_ssh_keys)
                                    .clone();
                                if !found.is_empty() {
                                    ui.add_space(4.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new("Found in ~/.ssh:")
                                                .size(11.0)
                                                .color(theme.fg_muted),
                                        );
                                        for (name, full) in found {
                                            if choice_chip(
                                                ui,
                                                &name,
                                                ed.key_path.trim() == full,
                                                theme,
                                            )
                                            .clicked()
                                            {
                                                ed.key_path = full;
                                                if ed.auth_method == AuthMethod::Auto {
                                                    ed.auth_method = AuthMethod::KeyFile;
                                                }
                                            }
                                        }
                                    });
                                }
                                if ed.auth_method == AuthMethod::KeyFile {
                                    ui.add_space(6.0);
                                    form_field(
                                        ui,
                                        "KEY PASSPHRASE (optional)",
                                        &mut ed.password,
                                        "Only if the key is encrypted",
                                        true,
                                        theme,
                                    );
                                }
                                ui.add_space(6.0);
                                form_field(
                                    ui,
                                    "JUMP HOST / BASTION (optional)",
                                    &mut ed.jump_host,
                                    "Saved SSH host name, or user@bastion[:22]",
                                    false,
                                    theme,
                                );
                                let other_jumps: Vec<&String> = jump_candidates
                                    .iter()
                                    .filter(|n| !n.eq_ignore_ascii_case(ed.name.trim()))
                                    .collect();
                                if !other_jumps.is_empty() {
                                    ui.add_space(3.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new("Bastion:")
                                                .size(11.0)
                                                .color(theme.fg_muted),
                                        );
                                        if choice_chip(ui, "Direct", ed.jump_host.trim().is_empty(), theme).clicked() {
                                            ed.jump_host.clear();
                                        }
                                        for cand in other_jumps {
                                            let selected = ed.jump_host.trim().eq_ignore_ascii_case(cand);
                                            if choice_chip(ui, cand, selected, theme).clicked() {
                                                if selected {
                                                    ed.jump_host.clear();
                                                } else {
                                                    ed.jump_host = cand.clone();
                                                }
                                            }
                                        }
                                    });
                                }
                                ui.add_space(4.0);
                                if let Some(v) = settings_toggle_row(
                                    ui,
                                    "Forward SSH agent (-A)",
                                    Some("Allow the remote host to authenticate using your local OpenSSH agent."),
                                    ed.agent_forwarding,
                                    theme,
                                ) {
                                    ed.agent_forwarding = v;
                                }
                                ui.add_space(6.0);
                            }
                            WizardProtocol::LocalShell => {
                                form_label(ui, "SHELL", theme);
                                ui.horizontal_wrapped(|ui| {
                                    for (id, lbl) in [
                                        ("powershell", "PowerShell"),
                                        ("pwsh", "PowerShell 7"),
                                        ("cmd", "Command Prompt"),
                                        ("bash", "Git Bash"),
                                    ] {
                                        if choice_chip(ui, lbl, ed.shell == id, theme).clicked()
                                        {
                                            ed.shell = id.to_string();
                                        }
                                    }
                                });
                                ui.add_space(6.0);
                            }
                            WizardProtocol::Wsl => {
                                form_label(ui, "DISTRIBUTION", theme);
                                let wsl_shells: Vec<_> = shells
                                    .iter()
                                    .filter(|s| matches!(s.shell_type, ShellType::Wsl(_)))
                                    .collect();
                                if wsl_shells.is_empty() {
                                    form_field(
                                        ui,
                                        "WSL DISTRIBUTION",
                                        &mut ed.wsl_distro,
                                        "default or Ubuntu",
                                        false,
                                        theme,
                                    );
                                } else {
                                    ui.horizontal_wrapped(|ui| {
                                        for sh in wsl_shells {
                                            if let ShellType::Wsl(ref d) = sh.shell_type
                                                && choice_chip(
                                                    ui,
                                                    d,
                                                    ed.wsl_distro == *d,
                                                    theme,
                                                )
                                                .clicked()
                                            {
                                                ed.wsl_distro = d.clone();
                                            }
                                        }
                                    });
                                }
                                ui.add_space(6.0);
                            }
                        }

                        form_field(
                            ui,
                            "STARTUP COMMAND",
                            &mut ed.startup_command,
                            "Optional command executed on connect",
                            false,
                            theme,
                        );

                        if let Some(ref err) = ed.error {
                            ui.add_space(8.0);
                            editor_error_banner(ui, err, theme);
                        }
                        if ed.wizard_proto == WizardProtocol::Ssh {
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                let label = if ed.testing { "Testing…" } else { "Test connection" };
                                if editor_button(ui, label, false, theme) && !ed.testing {
                                    actions.push(AppAction::TestSessionConnection);
                                }
                                if ed.testing {
                                    ui.spinner();
                                }
                                if let Some((true, m)) = &ed.test_result {
                                    ui.label(RichText::new(format!("✓ {m}")).size(12.0).color(theme.status_ok));
                                }
                            });
                            if let Some((false, m)) = &ed.test_result {
                                ui.add_space(6.0);
                                editor_error_banner(ui, m, theme);
                            }
                        }
                    });
            });
        ui.separator();

        // Footer
        egui::Frame::new()
            .fill(theme.bg_panel)
            .inner_margin(egui::Margin::symmetric(22, 12))
            .corner_radius(CornerRadius {
                nw: 0,
                ne: 0,
                sw: 16,
                se: 16,
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    if editor_button(ui, "Cancel", false, theme) {
                        close_clicked = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if editor_button(ui, "Save & Connect", true, theme) {
                            actions.push(AppAction::SaveSessionEditor { and_connect: true });
                        }
                        if editor_button(ui, "Save", false, theme) {
                            actions.push(AppAction::SaveSessionEditor { and_connect: false });
                        }
                    });
                });
            });
    });

    if close_clicked {
        actions.push(AppAction::CloseSessionEditor);
    }
}

pub fn render_snippet_editor_modal(
    ctx: &Context,
    atlas: &PixelIconAtlas,
    editor_opt: &mut Option<SnippetEditorState>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(ed) = editor_opt.as_mut() else {
        return;
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        actions.push(AppAction::CloseSnippetEditor);
        return;
    }
    let title = if ed.is_new {
        "New snippet"
    } else {
        "Edit snippet"
    };
    let mut close_clicked = false;

    egui::Window::new("Snippet Editor")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(500.0, 560.0))
        .frame(editor_modal_frame(theme))
        .show(ctx, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(22, 15))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                        atlas.paint_colored(
                            ui.painter(),
                            PixelIcon::Snippets,
                            icon_rect,
                            theme.accent,
                        );
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(
                                RichText::new(title)
                                    .size(17.0)
                                    .color(theme.fg_primary),
                            );
                            ui.label(
                                RichText::new("Reusable commands with one-click run")
                                    .size(11.0)
                                    .color(theme.fg_muted),
                            );
                        });
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if icon_button(ui, atlas, PixelIcon::Close, 13.0, "Close")
                                    .clicked()
                                {
                                    close_clicked = true;
                                }
                            },
                        );
                    });
                });
            ui.separator();
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(22, 14))
                .show(ui, |ui| {
                    style_modal_scrollbars(ui, theme);
                    egui::ScrollArea::vertical()
                        .id_salt("ams_snippet_editor_scroll")
                        .max_height(360.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 5.0;
                            ui.columns(2, |cols| {
                                form_field(
                                    &mut cols[0],
                                    "NAME",
                                    &mut ed.name,
                                    "e.g. Restart nginx",
                                    false,
                                    theme,
                                );
                                form_field(
                                    &mut cols[1],
                                    "CATEGORY",
                                    &mut ed.category,
                                    "e.g. Docker",
                                    false,
                                    theme,
                                );
                            });
                            ui.add_space(6.0);
                            form_label(ui, "COMMAND", theme);
                            styled_multiline(
                                ui,
                                &mut ed.command,
                                "Enter the command to send…",
                                5,
                                theme,
                            );
                            ui.label(
                                RichText::new(
                                    "Tip: use {{var}} or {{var:default}} for prompts. Built-ins: {{host}}, {{user}}, {{cwd}}.",
                                )
                                .size(10.5)
                                .color(theme.fg_muted),
                            );
                            ui.add_space(6.0);
                            form_field(
                                ui,
                                "DESCRIPTION",
                                &mut ed.description,
                                "Optional note shown in the list",
                                false,
                                theme,
                            );
                            ui.add_space(4.0);
                            if let Some(v) = settings_toggle_row(
                                ui,
                                "Run immediately",
                                Some("Append Enter after sending the command."),
                                ed.send_enter,
                                theme,
                            ) {
                                ed.send_enter = v;
                            }
                            if let Some(ref err) = ed.error {
                                ui.add_space(6.0);
                                editor_error_banner(ui, err, theme);
                            }
                        });
                });
            ui.separator();
            egui::Frame::new()
                .fill(theme.bg_panel)
                .inner_margin(egui::Margin::symmetric(22, 12))
                .corner_radius(CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 16,
                    se: 16,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if editor_button(ui, "Cancel", false, theme) {
                            close_clicked = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if editor_button(ui, "Save snippet", true, theme) {
                                actions.push(AppAction::SaveSnippetEditor);
                            }
                        });
                    });
                });
        });

    if close_clicked {
        actions.push(AppAction::CloseSnippetEditor);
    }
}

pub fn render_snippet_prompt_modal(
    ctx: &Context,
    atlas: &PixelIconAtlas,
    prompt_opt: &mut Option<SnippetPromptState>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(prompt) = prompt_opt.as_mut() else {
        return;
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *prompt_opt = None;
        return;
    }

    let mut close_now = false;
    let mut submit_now = ctx.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.any());

    egui::Window::new("Snippet Parameters")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(480.0, 420.0))
        .frame(editor_modal_frame(theme))
        .show(ctx, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(22, 14))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                        atlas.paint_colored(
                            ui.painter(),
                            PixelIcon::Snippets,
                            icon_rect,
                            theme.accent,
                        );
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(
                                RichText::new(format!("Run snippet — {}", prompt.title))
                                    .size(16.0)
                                    .color(theme.fg_primary),
                            );
                            ui.label(
                                RichText::new("Fill in the parameters before sending to the terminal")
                                    .size(11.0)
                                    .color(theme.fg_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, atlas, PixelIcon::Close, 13.0, "Close").clicked() {
                                close_now = true;
                            }
                        });
                    });
                });
            ui.separator();

            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(22, 14))
                .show(ui, |ui| {
                    style_modal_scrollbars(ui, theme);
                    egui::ScrollArea::vertical()
                        .id_salt("ams_snippet_prompt_scroll")
                        .max_height(240.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            let focus_target = prompt.focus_first.then(|| {
                                prompt
                                    .params
                                    .iter()
                                    .find(|p| {
                                        prompt
                                            .values
                                            .get(&p.name)
                                            .is_none_or(|v| v.trim().is_empty())
                                    })
                                    .or_else(|| prompt.params.first())
                                    .map(|p| p.name.clone())
                            }).flatten();
                            for param in &prompt.params {
                                form_label(ui, &param.name.to_ascii_uppercase(), theme);
                                let val = prompt.values.entry(param.name.clone()).or_default();
                                let hint = param
                                    .default_value
                                    .as_deref()
                                    .unwrap_or("Enter value…");
                                let w = ui.available_width();
                                let resp = styled_input_sized(ui, val, hint, false, w, theme);
                                if focus_target.as_deref() == Some(param.name.as_str()) {
                                    resp.request_focus();
                                    prompt.focus_first = false;
                                }
                            }
                            ui.add_space(6.0);
                            form_label(ui, "PREVIEW", theme);
                            let rendered =
                                ams_core::render_snippet_template(&prompt.template, &prompt.values);
                            egui::Frame::new()
                                .fill(theme.bg_panel)
                                .stroke(Stroke::new(1.0, theme.border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        RichText::new(&rendered)
                                            .size(11.5)
                                            .monospace()
                                            .color(theme.fg_primary),
                                    );
                                });
                        });
                });
            ui.separator();

            egui::Frame::new()
                .fill(theme.bg_panel)
                .inner_margin(egui::Margin::symmetric(22, 12))
                .corner_radius(CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 16,
                    se: 16,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if editor_button(ui, "Cancel", false, theme) {
                            close_now = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let label = if prompt.send_enter {
                                "Run  Enter"
                            } else {
                                "Insert  Enter"
                            };
                            if editor_button(ui, label, true, theme) {
                                submit_now = true;
                            }
                        });
                    });
                });
        });

    if close_now {
        *prompt_opt = None;
    } else if submit_now {
        let rendered = ams_core::render_snippet_template(&prompt.template, &prompt.values);
        actions.push(AppAction::RunSnippetResolved {
            command: rendered,
            send_enter: prompt.send_enter,
            broadcast: prompt.broadcast,
        });
        *prompt_opt = None;
    }
}

pub fn render_host_key_modal(
    ctx: &Context,
    atlas: &PixelIconAtlas,
    queue: &mut VecDeque<PendingHostKey>,
    theme: &AppTheme,
) {
    let Some(front) = queue.front() else {
        return;
    };
    let prompt = front.prompt.clone();
    let is_mismatch = matches!(prompt.status, ams_ssh::HostKeyStatus::Mismatch { .. });
    let mut decision: Option<bool> = if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        Some(false)
    } else {
        None
    };

    egui::Window::new("SSH Host Key Verification")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(510.0, if is_mismatch { 430.0 } else { 360.0 }))
        .frame(editor_modal_frame(theme))
        .show(ctx, |ui| {
            let accent = if is_mismatch { theme.status_err } else { theme.accent };
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(22, 15))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                        atlas.paint_colored(
                            ui.painter(),
                            PixelIcon::SshServer,
                            icon_rect,
                            accent,
                        );
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(
                                RichText::new(if is_mismatch {
                                    "Host key changed!"
                                } else {
                                    "Verify SSH host key"
                                })
                                .size(17.0)
                                .color(if is_mismatch { theme.status_err } else { theme.fg_primary }),
                            );
                            ui.label(
                                RichText::new(format!("{}  ·  {}", prompt.key_id, prompt.algorithm))
                                    .size(11.0)
                                    .color(theme.fg_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, atlas, PixelIcon::Close, 13.0, "Reject").clicked() {
                                decision = Some(false);
                            }
                        });
                    });
                });
            ui.separator();

            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(22, 14))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    match &prompt.status {
                        ams_ssh::HostKeyStatus::Unknown => {
                            ui.label(
                                RichText::new(
                                    "First time connecting to this server. Confirm its SHA-256 fingerprint matches before trusting it:",
                                )
                                .size(12.0)
                                .color(theme.fg_primary),
                            );
                            ui.add_space(8.0);
                            fingerprint_card(
                                ui,
                                "SERVER FINGERPRINT",
                                &prompt.algorithm,
                                &prompt.fingerprint,
                                theme.border,
                                theme,
                            );
                        }
                        ams_ssh::HostKeyStatus::Mismatch {
                            expected_algorithm,
                            expected_fingerprint,
                        } => {
                            editor_error_banner(
                                ui,
                                "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! Someone could be intercepting this connection (MITM), or the server was reinstalled.",
                                theme,
                            );
                            ui.add_space(8.0);
                            fingerprint_card(
                                ui,
                                "EXPECTED (SAVED)",
                                expected_algorithm,
                                expected_fingerprint,
                                theme.border,
                                theme,
                            );
                            ui.add_space(6.0);
                            fingerprint_card(
                                ui,
                                "PRESENTED BY SERVER",
                                &prompt.algorithm,
                                &prompt.fingerprint,
                                theme.status_err.gamma_multiply(0.75),
                                theme,
                            );
                        }
                    }
                });
            ui.separator();

            egui::Frame::new()
                .fill(theme.bg_panel)
                .inner_margin(egui::Margin::symmetric(22, 12))
                .corner_radius(CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 16,
                    se: 16,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if is_mismatch {
                            if editor_button(ui, "Disconnect", true, theme) {
                                decision = Some(false);
                            }
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if editor_danger_button(ui, "Replace Key & Connect", theme) {
                                    decision = Some(true);
                                }
                            });
                        } else {
                            if editor_button(ui, "Cancel", false, theme) {
                                decision = Some(false);
                            }
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if editor_button(ui, "Trust & Connect", true, theme) {
                                    decision = Some(true);
                                }
                            });
                        }
                    });
                });
        });

    if let Some(accepted) = decision
        && let Some(item) = queue.pop_front()
    {
        let _ = item.reply.send(accepted);
    }
}

fn fingerprint_card(
    ui: &mut Ui,
    title: &str,
    algorithm: &str,
    fingerprint: &str,
    border: Color32,
    theme: &AppTheme,
) {
    egui::Frame::new()
        .fill(theme.bg_panel)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if algorithm.is_empty() {
                        title.to_string()
                    } else {
                        format!("{title}  ·  {algorithm}")
                    })
                    .size(10.0)
                    .color(theme.fg_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(fingerprint.to_string());
                    }
                });
            });
            ui.label(
                RichText::new(fingerprint)
                    .size(11.5)
                    .monospace()
                    .color(theme.fg_primary),
            );
        });
}

fn editor_danger_button(ui: &mut Ui, label: &str, theme: &AppTheme) -> bool {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(12.5), Color32::WHITE);
    let width = (galley.size().x + 28.0).max(80.0);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(9);
    let painter = ui.painter();
    let fill = if hovered {
        theme.status_err.gamma_multiply(0.28)
    } else {
        theme.status_err.gamma_multiply(0.16)
    };
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, theme.status_err.gamma_multiply(0.75)),
        StrokeKind::Inside,
    );
    painter.galley_with_override_text_color(
        Pos2::new(
            (rect.center().x - galley.size().x * 0.5).round(),
            (rect.center().y - galley.size().y * 0.5).round(),
        ),
        galley,
        theme.status_err,
    );
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

pub fn render_command_palette(
    ctx: &Context,
    atlas: &PixelIconAtlas,
    palette: &mut CommandPaletteState,
    manager: &Arc<SessionManager>,
    shells: &[DetectedShell],
    open_files: &[(u64, String, String)],
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    if !palette.open {
        // Drop the cached item lists so the next open rebuilds against fresh state.
        palette.items = None;
        palette.filtered = None;
        return;
    }

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        palette.open = false;
        return;
    }

    let frame = egui::Frame::new()
        .fill(theme.bg_surface)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(16))
        .shadow(egui::Shadow {
            offset: [0, 18],
            blur: 44,
            spread: 0,
            color: Color32::from_black_alpha(if theme.is_dark_ui { 145 } else { 52 }),
        })
        .inner_margin(egui::Margin::same(0));

    egui::Window::new("Command Palette")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 74.0))
        .fixed_size(Vec2::new(620.0, 458.0))
        .frame(frame)
        .show(ctx, |ui| {
            // Search field
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(18, 14))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(19.0), Sense::hover());
                        atlas.paint_colored(
                            ui.painter(),
                            PixelIcon::Search,
                            icon_rect,
                            theme.accent,
                        );
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut palette.query)
                                .frame(egui::Frame::NONE)
                                .margin(egui::Margin::ZERO)
                                .font(FontId::proportional(16.0))
                                .text_color(theme.fg_primary)
                                .hint_text("Search sessions, shells, themes and actions…")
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
                    });
                });
            ui.separator();

            // Build the base list once per open; re-filter only when the query changes.
            if palette.items.is_none() {
                palette.items = Some(build_palette_items(manager, shells, open_files));
                palette.filtered = None;
            }
            if palette
                .filtered
                .as_ref()
                .map_or(true, |(q, _)| *q != palette.query)
            {
                let items = palette.items.as_ref().unwrap();
                let filtered = filter_palette_items(items, &palette.query);
                palette.filtered = Some((palette.query.clone(), filtered));
            }
            let filtered = &palette.filtered.as_ref().unwrap().1;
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
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(8, 8))
                .show(ui, |ui| {
                    style_modal_scrollbars(ui, theme);
                    egui::ScrollArea::vertical()
                        .id_salt("ams_palette_results")
                        .max_height(336.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if filtered.is_empty() {
                                ui.add_space(34.0);
                                ui.vertical_centered(|ui| {
                                    let (icon_rect, _) = ui.allocate_exact_size(
                                        Vec2::splat(28.0),
                                        Sense::hover(),
                                    );
                                    atlas.paint_colored(
                                        ui.painter(),
                                        PixelIcon::Search,
                                        icon_rect,
                                        theme.fg_muted.gamma_multiply(0.7),
                                    );
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new("No matching commands")
                                            .size(13.5)
                                            .color(theme.fg_primary),
                                    );
                                    ui.label(
                                        RichText::new("Try a shell name, action or theme")
                                            .size(11.5)
                                            .color(theme.fg_muted),
                                    );
                                });
                                ui.add_space(34.0);
                                return;
                            }
                            let row_width = ui.available_width();
                            let browsing = palette.query.trim().is_empty();
                            let mut last_group = None;
                            for (idx, item) in filtered.iter().enumerate() {
                                if browsing {
                                    let g = palette_group(item);
                                    if last_group != Some(g.0) {
                                        if last_group.is_some() {
                                            ui.add_space(4.0);
                                        }
                                        last_group = Some(g.0);
                                        crate::menu::section(ui, g.1, theme);
                                    }
                                }
                                let (rect, response) = ui.allocate_exact_size(
                                    Vec2::new(row_width, 32.0),
                                    Sense::click(),
                                );
                                let selected = idx == selected_idx;
                                let hovered = response.hovered();
                                let painter = ui.painter();
                                if selected {
                                    painter.rect_filled(
                                        rect,
                                        CornerRadius::same(7),
                                        Color32::from_rgba_unmultiplied(
                                            theme.accent.r(),
                                            theme.accent.g(),
                                            theme.accent.b(),
                                            34,
                                        ),
                                    );
                                } else if hovered {
                                    painter.rect_filled(
                                        rect,
                                        CornerRadius::same(7),
                                        theme.bg_hover,
                                    );
                                }

                                let icon_rect = Rect::from_min_size(
                                    Pos2::new(rect.left() + 12.0, rect.center().y - 7.5),
                                    Vec2::splat(15.0),
                                );
                                atlas.paint_colored(
                                    painter,
                                    item.icon,
                                    icon_rect,
                                    if selected {
                                        theme.accent
                                    } else {
                                        theme.fg_muted
                                    },
                                );

                                let mut right_x = rect.right() - 12.0;
                                // Same as the menus: the shortcut in quiet text on the right,
                                // and the kind of item only when results are mixed (a query).
                                if let Some(shortcut) = item.shortcut {
                                    let key_galley = painter.layout_no_wrap(
                                        shortcut.to_string(),
                                        FontId::proportional(11.0),
                                        theme.fg_muted,
                                    );
                                    let left = right_x - key_galley.size().x;
                                    painter.galley(
                                        Pos2::new(left.round(), (rect.center().y - key_galley.size().y * 0.5).round()),
                                        key_galley,
                                        theme.fg_muted,
                                    );
                                    right_x = left - 14.0;
                                }

                                if !browsing {
                                    let tag_galley = painter.layout_no_wrap(
                                        item.category.clone(),
                                        FontId::proportional(10.0),
                                        theme.fg_muted,
                                    );
                                    let tag_left = right_x - tag_galley.size().x;
                                    painter.galley_with_override_text_color(
                                        Pos2::new(
                                            tag_left.round(),
                                            (rect.center().y - tag_galley.size().y * 0.5).round(),
                                        ),
                                        tag_galley,
                                        theme.fg_muted.gamma_multiply(0.75),
                                    );
                                    right_x = tag_left - 12.0;
                                }

                                let title_left = icon_rect.right() + 10.0;
                                let title_right =
                                    (right_x).max(title_left + 24.0);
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
                                        title_left.round(),
                                        (rect.center().y - title_galley.size().y * 0.5).round(),
                                    ),
                                    title_galley,
                                    theme.fg_primary,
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
                });

            if let Some(action) = clicked_action {
                actions.push(action);
                palette.open = false;
                return;
            }

            ui.separator();
            egui::Frame::NONE
                .fill(theme.bg_panel)
                .inner_margin(egui::Margin::symmetric(16, 9))
                .corner_radius(CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 16,
                    se: 16,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("↑↓ Navigate   ↵ Open   esc Close")
                                .size(10.5)
                                .color(theme.fg_muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{} results", filtered.len()))
                                    .size(10.5)
                                    .color(theme.fg_muted),
                            );
                        });
                    });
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

fn build_palette_items(
    manager: &SessionManager,
    shells: &[DetectedShell],
    open_files: &[(u64, String, String)],
) -> Vec<PaletteItem> {
    let mut items = Vec::new();

    for (id, name, origin) in open_files {
        items.push(PaletteItem {
            icon: PixelIcon::FileCode,
            label: format!("Go to {name}"),
            category: origin.clone(),
            shortcut: None,
            action: AppAction::EditorActivate(*id),
            rank: 0,
            keywords: format!("file editor open {name} {origin}"),
        });
    }

    for sh in shells {
        items.push(PaletteItem {
            icon: icon_for_shell_type(&sh.shell_type),
            label: format!("Open {}", sh.label),
            category: "Shell".to_string(),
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
        label: "New local shell".to_string(),
        category: "Shell".to_string(),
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
            "SSH"
        } else {
            "Local"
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
            label: format!("Go to tab {}", sess.title),
            category: "Tab".to_string(),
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
            label: format!("Run snippet {}", sn.name),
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
        (LayoutPreset::Single, PixelIcon::SplitSingle, "one pane"),
        (LayoutPreset::TwoCols, PixelIcon::SplitH, "two columns"),
        (LayoutPreset::TwoRows, PixelIcon::SplitV, "two rows"),
        (LayoutPreset::FourGrid, PixelIcon::SplitQuad, "grid of four"),
    ] {
        items.push(PaletteItem {
            icon,
            label: format!("Layout: {label}"),
            category: "Layout".to_string(),
            shortcut: None,
            action: AppAction::ApplyLayoutPreset(preset),
            rank: 4,
            keywords: format!("layout preset {label} 1-pane 2-col 2-row 4-grid"),
        });
    }
    items.push(PaletteItem {
        icon: PixelIcon::SplitH,
        label: "Split right".to_string(),
        category: "Layout".to_string(),
        shortcut: Some("Ctrl+Shift+D"),
        action: AppAction::SplitActivePane(SplitDir::Horizontal),
        rank: 4,
        keywords: "split pane horizontally horizontal left right".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::SplitV,
        label: "Split down".to_string(),
        category: "Layout".to_string(),
        shortcut: Some("Ctrl+Shift+E"),
        action: AppAction::SplitActivePane(SplitDir::Vertical),
        rank: 4,
        keywords: "split pane vertically vertical top bottom".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::SplitSingle,
        label: "Maximize or restore tile".to_string(),
        category: "Layout".to_string(),
        shortcut: Some("Ctrl+Shift+M"),
        action: AppAction::ToggleZoomTile(None),
        rank: 4,
        keywords: "zoom maximize fullscreen tile pane restore".to_string(),
    });
    for (mode, label) in [
        (ams_core::DockMode::Floating, "Floating"),
        (ams_core::DockMode::Top, "In tab bar"),
        (ams_core::DockMode::Rail, "Left rail"),
        (ams_core::DockMode::Hidden, "Hidden"),
    ] {
        items.push(PaletteItem {
            icon: PixelIcon::SidebarDock,
            label: format!("Dock: {label}"),
            category: "View".to_string(),
            shortcut: None,
            action: AppAction::SetDockMode(mode),
            rank: 6,
            keywords: format!("dock position toolbar rail bar {label}"),
        });
    }
    items.push(PaletteItem {
        icon: PixelIcon::SidebarDock,
        label: "Next dock position".to_string(),
        category: "View".to_string(),
        shortcut: Some("Ctrl+Shift+J"),
        action: AppAction::CycleDockMode,
        rank: 6,
        keywords: "dock cycle position toolbar rail".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::FileCode,
        label: "Sync editors by time".to_string(),
        category: "Editor".to_string(),
        shortcut: None,
        action: AppAction::EditorToggleTimeSync,
        rank: 6,
        keywords: "log time sync editors side scroll timestamp".to_string(),
    });

    items.push(PaletteItem {
        icon: PixelIcon::MultiExec,
        label: "Broadcast typing to all panes".to_string(),
        category: "Terminal".to_string(),
        shortcut: None,
        action: AppAction::ToggleMultiExec,
        rank: 5,
        keywords: "toggle multi exec multiexec broadcast".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::SidebarDock,
        label: "Show or hide the sidebar".to_string(),
        category: "View".to_string(),
        shortcut: Some("Ctrl+B"),
        action: AppAction::ToggleSidebar,
        rank: 6,
        keywords: "toggle sidebar view".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::Search,
        label: "Search the terminal".to_string(),
        category: "Terminal".to_string(),
        shortcut: Some("Ctrl+F"),
        action: AppAction::OpenSearchOverlay,
        rank: 5,
        keywords: "search find scrollback terminal".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::FileCode,
        label: "Open file…".to_string(),
        category: "Editor".to_string(),
        shortcut: Some("Ctrl+O"),
        action: AppAction::EditorOpenLocalDialog,
        rank: 6,
        keywords: "open file editor edit local text code".to_string(),
    });
    items.push(PaletteItem {
        icon: PixelIcon::Settings,
        label: "Settings".to_string(),
        category: "View".to_string(),
        shortcut: None,
        action: AppAction::OpenSettingsModal,
        rank: 7,
        keywords: "open settings preferences options".to_string(),
    });
    let follow_sftp = manager.settings().sftp_follow_terminal;
    items.push(PaletteItem {
        icon: PixelIcon::Sftp,
        label: if follow_sftp { "Files: stop following the terminal's folder".to_string() } else { "Files: follow the terminal's folder".to_string() },
        category: "Files".to_string(),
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

/// The section an item is listed under while the palette has no query.
fn palette_group(item: &PaletteItem) -> (u8, &'static str) {
    match item.rank {
        0 if matches!(item.action, AppAction::EditorActivate(_)) => (0, "Open files"),
        2 => (1, "Tabs"),
        0 | 1 => (2, "Sessions"),
        3 => (3, "Snippets"),
        4 => (4, "Layout"),
        5 => (5, "Terminal"),
        _ if item.category == "Editor" => (6, "Editor"),
        6 | 7 => (7, "View"),
        _ => (8, "Appearance"),
    }
}

fn filter_palette_items(items: &[PaletteItem], query: &str) -> Vec<PaletteItem> {
    let q = query.trim().to_lowercase();
    let mut scored: Vec<(&PaletteItem, i32)> = items
        .iter()
        .filter_map(|item| palette_item_score(&q, item).map(|score| (item, score)))
        .collect();
    if q.is_empty() {
        // No query: browse by section, in a fixed order (the sort is stable).
        scored.sort_by_key(|(item, _)| palette_group(item).0);
        return scored.into_iter().map(|(item, _)| item.clone()).collect();
    }
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.rank.cmp(&b.0.rank)));
    scored.into_iter().map(|(item, _)| item.clone()).collect()
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    Appearance,
    Terminal,
    Editor,
    Shortcuts,
    Sessions,
    Agents,
    About,
}

impl SettingsTab {
    const ALL: [SettingsTab; 7] = [
        SettingsTab::Appearance,
        SettingsTab::Terminal,
        SettingsTab::Editor,
        SettingsTab::Shortcuts,
        SettingsTab::Sessions,
        SettingsTab::Agents,
        SettingsTab::About,
    ];

    fn label(self) -> &'static str {
        match self {
            SettingsTab::Appearance => "Appearance",
            SettingsTab::Terminal => "Terminal",
            SettingsTab::Editor => "Editor",
            SettingsTab::Shortcuts => "Shortcuts",
            SettingsTab::Sessions => "Sessions",
            SettingsTab::Agents => "AI agents",
            SettingsTab::About => "About",
        }
    }

    fn blurb(self) -> &'static str {
        match self {
            SettingsTab::Appearance => "Theme, icons and transparency",
            SettingsTab::Terminal => "Text, scrollback and mouse behaviour",
            SettingsTab::Editor => "The built-in file editor",
            SettingsTab::Shortcuts => "Click a shortcut, then press the new keys",
            SettingsTab::Sessions => "Import and export your saved sessions",
            SettingsTab::Agents => "The local MCP server for AI tools",
            SettingsTab::About => "Version, updates and your data",
        }
    }

    fn icon(self) -> PixelIcon {
        match self {
            SettingsTab::Appearance => PixelIcon::AiSpark,
            SettingsTab::Terminal => PixelIcon::ShellBash,
            SettingsTab::Editor => PixelIcon::FileCode,
            SettingsTab::Shortcuts => PixelIcon::CommandPalette,
            SettingsTab::Sessions => PixelIcon::Download,
            SettingsTab::Agents => PixelIcon::AiRobot,
            SettingsTab::About => PixelIcon::AiSpark,
        }
    }
}

const SCROLLBACK_STEPS: [usize; 6] = [1_000, 5_000, 10_000, 25_000, 50_000, 100_000];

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
    if let Some(id) = modal.capturing.clone() {
        match crate::keymap::capture(ctx) {
            Some(crate::keymap::Captured::Cancel) => {
                modal.capturing = None;
                modal.shortcut_msg = None;
            }
            Some(crate::keymap::Captured::Combo(combo)) => {
                let text = combo.display();
                let current = manager.settings().keybindings.clone();
                let moved_from = crate::keymap::conflict(&current, &combo, &id);
                manager.update_settings(|s| {
                    if let Some(other) = &moved_from {
                        s.keybindings.insert(other.clone(), String::new());
                    }
                    if crate::keymap::default_text(&id) == text {
                        s.keybindings.remove(&id);
                    } else {
                        s.keybindings.insert(id.clone(), text.clone());
                    }
                });
                modal.shortcut_msg = Some(match moved_from {
                    Some(other) => format!(
                        "{text} moved here from \"{}\"",
                        shortcut_label(manager, &other)
                    ),
                    None => format!("Set to {text}"),
                });
                modal.capturing = None;
            }
            None => {}
        }
    } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        modal.open = false;
        modal.port_buf.clear();
        modal.shortcut_filter.clear();
        return;
    }

    let settings = manager.settings();
    if modal.port_buf.is_empty() {
        modal.port_buf = settings.agent_port.to_string();
    }
    let current_theme = AppTheme::from_name(settings.theme);
    let frame = egui::Frame::new()
        .fill(current_theme.bg_surface)
        .stroke(Stroke::new(1.0, current_theme.border))
        .corner_radius(CornerRadius::same(16))
        .shadow(egui::Shadow {
            offset: [0, 18],
            blur: 44,
            spread: 0,
            color: Color32::from_black_alpha(if current_theme.is_dark_ui { 145 } else { 52 }),
        })
        .inner_margin(egui::Margin::ZERO);

    let avail = ctx.content_rect().size();
    let win_w = 840.0_f32.min((avail.x - 32.0).max(560.0));
    let body_h = 500.0_f32.min((avail.y - 160.0).max(320.0));
    const NAV_W: f32 = 204.0;

    egui::Window::new("Settings")
        .id(egui::Id::NULL.with("ams_settings_win"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(win_w, 0.0))
        .frame(frame)
        .show(ctx, |ui| {
            let mut close_now = false;
            ui.set_width(win_w);
            ui.set_max_width(win_w);

            // Header
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(22, 15))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                        atlas.paint_colored(
                            ui.painter(),
                            PixelIcon::Settings,
                            icon_rect,
                            current_theme.accent,
                        );
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(
                                RichText::new("Settings")
                                    .size(17.0)
                                    .strong()
                                    .color(current_theme.fg_primary),
                            );
                            ui.label(
                                RichText::new("Appearance, behaviour, editor and shortcuts")
                                    .size(11.0)
                                    .color(current_theme.fg_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(ui, atlas, PixelIcon::Close, 13.0, "Close settings")
                                .clicked()
                            {
                                close_now = true;
                            }
                        });
                    });
                });
            ui.separator();

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;

                // ── Section navigation ──
                let (nav_rect, _) =
                    ui.allocate_exact_size(Vec2::new(NAV_W, body_h), Sense::hover());
                ui.painter().rect_filled(
                    nav_rect,
                    CornerRadius::ZERO,
                    current_theme.bg_panel.gamma_multiply(0.6),
                );
                let mut nav_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(nav_rect.shrink2(Vec2::new(10.0, 12.0)))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                nav_ui.spacing_mut().item_spacing.y = 4.0;
                for tab in SettingsTab::ALL {
                    if settings_nav_item(
                        &mut nav_ui,
                        atlas,
                        tab.icon(),
                        tab.label(),
                        modal.tab == tab,
                        &current_theme,
                    )
                    .clicked()
                    {
                        modal.tab = tab;
                    }
                }
                let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, body_h), Sense::hover());
                ui.painter()
                    .rect_filled(sep, 0.0, current_theme.border.gamma_multiply(0.8));

                // ── Section content ──
                let content_w = win_w - NAV_W - 1.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(content_w, body_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(24, 16))
                            .show(ui, |ui| {
                                ui.set_width((content_w - 48.0).max(200.0));
                                style_modal_scrollbars(ui, &current_theme);
                                ui.label(
                                    RichText::new(modal.tab.label())
                                        .size(16.0)
                                        .strong()
                                        .color(current_theme.fg_primary),
                                );
                                ui.label(
                                    RichText::new(modal.tab.blurb())
                                        .size(11.0)
                                        .color(current_theme.fg_muted),
                                );
                                ui.add_space(10.0);
                                egui::ScrollArea::vertical()
                                    .id_salt(("ams_settings_content", modal.tab as u8))
                                    .max_width((content_w - 48.0).max(200.0))
                                    .max_height((body_h - 32.0 - 48.0).max(120.0))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        ui.set_width((content_w - 64.0).max(180.0));
                                        settings_section_body(
                                            ui,
                                            modal,
                                            &settings,
                                            manager,
                                            atlas,
                                            &current_theme,
                                            actions,
                                        );
                                    });
                            });
                    },
                );
            });
            ui.separator();

            // Footer
            egui::Frame::new()
                .fill(current_theme.bg_panel)
                .inner_margin(egui::Margin::symmetric(22, 12))
                .corner_radius(CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 16,
                    se: 16,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Changes are saved automatically")
                                .size(10.5)
                                .color(current_theme.fg_muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if modal_done_button(ui, "Done", &current_theme) {
                                close_now = true;
                            }
                        });
                    });
                });

            if close_now {
                modal.open = false;
                modal.port_buf.clear();
                modal.shortcut_filter.clear();
            }
        });
}

fn settings_section_body(
    ui: &mut Ui,
    modal: &mut SettingsModalState,
    settings: &ams_core::AppSettings,
    manager: &Arc<SessionManager>,
    atlas: &PixelIconAtlas,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    match modal.tab {
        SettingsTab::Appearance => {
            settings_card(ui, Some("Layout"), theme, |ui| {
                workspace_preview(ui, settings, theme);
                ui.add_space(8.0);
                let d = settings_stepper_row(
                    ui,
                    "Space between islands",
                    Some("Gap between the floating panels and around the window edge (4–24 px)."),
                    &format!("{:.0} px", settings.island_gap),
                    theme,
                );
                if d != 0 {
                    let v = (settings.island_gap + d as f32 * 2.0).clamp(4.0, 24.0);
                    manager.update_settings(|s| s.island_gap = v);
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Dim panels without focus",
                    Some("With two or more terminals or editors on screen, the ones that do not receive the keyboard are slightly darkened."),
                    settings.dim_unfocused,
                    theme,
                ) {
                    manager.update_settings(|s| s.dim_unfocused = v);
                }
                if settings.dim_unfocused
                    && let Some(v) = settings_slider_row(
                        ui,
                        "Dimming strength",
                        Some("How much darker the panels without focus get."),
                        settings.dim_strength,
                        0.05..=0.6,
                        theme,
                    )
                {
                    manager.update_settings(|s| s.dim_strength = v.clamp(0.05, 0.6));
                }
                card_divider(ui, theme);
                use ams_core::DockMode;
                const MODES: [DockMode; 4] =
                    [DockMode::Floating, DockMode::Top, DockMode::Rail, DockMode::Hidden];
                let cur = MODES.iter().position(|m| *m == settings.dock_mode).unwrap_or(0);
                if let Some(i) = settings_choice_row(
                    ui,
                    "Dock position",
                    Some("Floating above the status bar, compact in the tab bar, a rail on the left edge, or hidden (use shortcuts / Ctrl+K). Tab bar and rail modes also slim down the tabs and drop the bottom bar."),
                    &["Floating", "Tab bar", "Left rail", "Hidden"],
                    cur,
                    theme,
                ) {
                    let m = MODES[i];
                    manager.update_settings(|s| s.dock_mode = m);
                }
            });

            settings_card(ui, Some("Theme"), theme, |ui| {
                let card_w = ((ui.available_width() - 10.0) * 0.5).floor();
                let (dark, light) = crate::theme::themes_by_brightness();
                for (title, group, salt) in [("Dark", dark, "dark"), ("Light", light, "light")] {
                    if group.is_empty() {
                        continue;
                    }
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("{title} · {}", group.len()))
                            .size(10.5)
                            .color(theme.fg_muted),
                    );
                    ui.add_space(4.0);
                    egui::Grid::new(("ams_settings_theme_grid", salt))
                        .num_columns(2)
                        .spacing([10.0, 8.0])
                        .show(ui, |ui| {
                            for (i, th) in group.into_iter().enumerate() {
                                if theme_swatch_card(ui, th, settings.theme == th, card_w, theme).clicked() {
                                    actions.push(AppAction::SwitchTheme(th));
                                }
                                if i % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });
                    ui.add_space(6.0);
                }
            });

            settings_card(ui, Some("Icon style"), theme, |ui| {
                let card_w = ((ui.available_width() - 10.0) * 0.5).floor();
                egui::Grid::new("ams_settings_icon_pack_grid")
                    .num_columns(2)
                    .spacing([10.0, 8.0])
                    .show(ui, |ui| {
                        for (i, pack) in IconPack::ALL.into_iter().enumerate() {
                            if icon_pack_card(ui, pack, settings.icon_pack == pack, card_w, theme, atlas)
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

            settings_card(ui, Some("Files explorer"), theme, |ui| {
                let cur_density = match settings.explorer_density {
                    ExplorerDensity::Compact => 0,
                    ExplorerDensity::Comfortable => 1,
                };
                if let Some(i) = settings_choice_row(
                    ui,
                    "Row density",
                    Some("Compact (26 px) fits more items; Comfortable (31 px) adds breathing room."),
                    &["Compact", "Comfortable"],
                    cur_density,
                    theme,
                ) {
                    let d = if i == 1 {
                        ExplorerDensity::Comfortable
                    } else {
                        ExplorerDensity::Compact
                    };
                    actions.push(AppAction::SetExplorerDensity(d));
                }
                card_divider(ui, theme);
                let d = settings_stepper_row(
                    ui,
                    "Explorer font size",
                    Some("Applies to file & folder names in the Files panel (10.5–16 px)."),
                    &format!("{:.1} px", settings.explorer_font_size),
                    theme,
                );
                if d != 0 {
                    actions.push(AppAction::AdjustExplorerFontSize(d as f32 * 0.5));
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Monospace filenames",
                    Some("Render file & folder names using the terminal monospace font."),
                    settings.explorer_mono_names,
                    theme,
                ) {
                    actions.push(AppAction::SetExplorerMonoNames(v));
                }
            });

            settings_card(ui, Some("Backdrop & frosted glass"), theme, |ui| {
                use ams_core::BackdropStyle;
                const STYLES: [BackdropStyle; 5] = [
                    BackdropStyle::Midnight,
                    BackdropStyle::Nebula,
                    BackdropStyle::Aurora,
                    BackdropStyle::Ember,
                    BackdropStyle::Solid,
                ];
                let cur_style = STYLES
                    .iter()
                    .position(|&s| s == settings.backdrop_style)
                    .unwrap_or(0);
                if let Some(i) = settings_choice_row(
                    ui,
                    "Ambient backdrop",
                    Some("Built-in colour atmosphere behind floating tiles. Panels, terminal and editor always stay 100% opaque."),
                    &["Midnight", "Nebula", "Aurora", "Ember", "Solid"],
                    cur_style,
                    theme,
                ) {
                    let chosen = STYLES[i];
                    manager.update_settings(|s| s.backdrop_style = chosen);
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Frosted glass",
                    Some("Blur desktop windows behind the backdrop (Windows 11/10). Turn off for a completely solid backdrop."),
                    settings.frosted_glass,
                    theme,
                ) {
                    manager.update_settings(|s| s.frosted_glass = v);
                }
                card_divider(ui, theme);
                ui.add_enabled_ui(settings.frosted_glass, |ui| {
                    if let Some(v) = settings_slider_row(
                        ui,
                        "Frost tint",
                        Some("How strongly the ambient backdrop tints over the frosted blur (lower = clearer glass, higher = deeper smoke; 100% = solid)."),
                        settings.backdrop_opacity,
                        0.20..=1.0,
                        theme,
                    ) {
                        manager.update_settings(|s| s.backdrop_opacity = v);
                    }
                });
            });
        }
        SettingsTab::Terminal => {
            settings_card(ui, Some("Cursor"), theme, |ui| {
                cursor_preview(ui, settings.cursor_style, settings.cursor_smooth, theme);
                ui.add_space(6.0);
                let cur = match settings.cursor_style {
                    ams_core::CursorStyle::Bar => 0,
                    ams_core::CursorStyle::Block => 1,
                    ams_core::CursorStyle::Underline => 2,
                };
                if let Some(i) = settings_choice_row(
                    ui,
                    "Cursor shape",
                    Some("Programs like vim can still override it while running."),
                    &["Bar", "Block", "Underline"],
                    cur,
                    theme,
                ) {
                    manager.update_settings(|s| {
                        s.cursor_style = [
                            ams_core::CursorStyle::Bar,
                            ams_core::CursorStyle::Block,
                            ams_core::CursorStyle::Underline,
                        ][i]
                    });
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Smooth cursor",
                    Some("Glides as you type and blinks smoothly."),
                    settings.cursor_smooth,
                    theme,
                ) {
                    manager.update_settings(|s| s.cursor_smooth = v);
                }
            });

            settings_card(ui, Some("Text & scrollback"), theme, |ui| {
                let d = settings_stepper_row(
                    ui,
                    "Font size",
                    Some("Also: Ctrl + mouse wheel, or Ctrl + / Ctrl −. Ctrl 0 resets."),
                    &format!("{:.0} pt", settings.font_size),
                    theme,
                );
                if d != 0 {
                    actions.push(AppAction::AdjustFontSize(d as f32));
                }
                card_divider(ui, theme);
                let idx = SCROLLBACK_STEPS
                    .iter()
                    .position(|v| *v >= settings.scrollback_lines)
                    .unwrap_or(SCROLLBACK_STEPS.len() - 1);
                let d = settings_stepper_row(
                    ui,
                    "Scrollback",
                    Some("Lines retained per terminal. Applies to new sessions."),
                    &format!("{} lines", group_thousands(settings.scrollback_lines)),
                    theme,
                );
                if d != 0 {
                    let next = (idx as i32 + d).clamp(0, SCROLLBACK_STEPS.len() as i32 - 1) as usize;
                    let v = SCROLLBACK_STEPS[next];
                    manager.update_settings(|s| s.scrollback_lines = v);
                }
            });

            settings_card(ui, Some("Mouse & clipboard"), theme, |ui| {
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Right-click pastes clipboard",
                    Some("Hold Shift while right-clicking for the context menu."),
                    settings.right_click_paste,
                    theme,
                ) {
                    manager.update_settings(|s| s.right_click_paste = v);
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Copy on selection",
                    Some("Automatically copy highlighted terminal text."),
                    settings.copy_on_select,
                    theme,
                ) {
                    manager.update_settings(|s| s.copy_on_select = v);
                }
            });

            settings_card(ui, Some("Startup & background"), theme, |ui| {
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Restore tabs on startup",
                    Some("Reopen terminals, saved SSH sessions and local files from last time."),
                    settings.restore_tabs,
                    theme,
                ) {
                    manager.update_settings(|s| s.restore_tabs = v);
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Tell me when a long command finishes",
                    Some("If a command running 10s+ ends while you are elsewhere, the taskbar flashes and a notice appears."),
                    settings.notify_long_commands,
                    theme,
                ) {
                    manager.update_settings(|s| s.notify_long_commands = v);
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Reconnect dropped SSH sessions",
                    Some("Retry automatically if connection drops. Typing exit never reconnects."),
                    settings.auto_reconnect,
                    theme,
                ) {
                    manager.update_settings(|s| s.auto_reconnect = v);
                }
            });

            settings_card(ui, Some("SSH files & telemetry"), theme, |ui| {
                if let Some(v) = settings_toggle_row(
                    ui,
                    "SFTP follows terminal folder",
                    Some("Keep the remote file browser synced with the active shell directory."),
                    settings.sftp_follow_terminal,
                    theme,
                ) {
                    actions.push(AppAction::SetSftpFollowTerminal(v));
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Live SSH server telemetry",
                    Some("Poll CPU, RAM, Disk and Uptime in the status bar every 5 s (Linux hosts)."),
                    settings.ssh_telemetry,
                    theme,
                ) {
                    actions.push(AppAction::SetSshTelemetry(v));
                }
            });
        }
        SettingsTab::Editor => {
            let base_rule = settings.editor_rule_for("");
            let update_default_rule = |mut f: Box<dyn FnMut(&mut ams_core::EditorRule)>| {
                manager.update_settings(|s| {
                    if let Some(pos) = s.editor_rules.iter().position(|r| r.ext == "*") {
                        f(&mut s.editor_rules[pos]);
                    } else {
                        let mut r = ams_core::EditorRule::default();
                        f(&mut r);
                        s.editor_rules.push(r);
                    }
                });
            };

            settings_card(ui, Some("Display"), theme, |ui| {
                let d = settings_stepper_row(
                    ui,
                    "Font size",
                    Some("Also: Ctrl + mouse wheel or Ctrl + / − while the editor is focused."),
                    &format!("{:.0} pt", settings.editor_font_size),
                    theme,
                );
                if d != 0 {
                    actions.push(AppAction::AdjustEditorFontSize(d as f32));
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Line numbers",
                    Some("Show the line number gutter along the left edge."),
                    settings.editor_line_numbers,
                    theme,
                ) {
                    manager.update_settings(|s| s.editor_line_numbers = v);
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Highlight current line",
                    Some("Subtly tint the active line where the cursor sits."),
                    settings.editor_highlight_current_line,
                    theme,
                ) {
                    manager.update_settings(|s| s.editor_highlight_current_line = v);
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Big-file minimap",
                    Some("Show the quick-jump file overview strip on large windowed files."),
                    settings.editor_show_minimap,
                    theme,
                ) {
                    manager.update_settings(|s| s.editor_show_minimap = v);
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Word wrap by default",
                    Some("Wrap long lines for generic files (overridable per extension in the status bar)."),
                    base_rule.word_wrap,
                    theme,
                ) {
                    update_default_rule(Box::new(move |r| r.word_wrap = v));
                }
            });

            settings_card(ui, Some("Indentation & saving (default rule)"), theme, |ui| {
                if let Some(i) = settings_choice_row(
                    ui,
                    "Indent style",
                    Some("Whether Tab inserts spaces or literal tab characters by default."),
                    &["Spaces", "Tabs"],
                    if base_rule.use_spaces { 0 } else { 1 },
                    theme,
                ) {
                    let spaces = i == 0;
                    update_default_rule(Box::new(move |r| r.use_spaces = spaces));
                }
                card_divider(ui, theme);
                let width_idx = match base_rule.tab_width {
                    2 => 0,
                    8 => 2,
                    _ => 1,
                };
                if let Some(i) = settings_choice_row(
                    ui,
                    "Tab width",
                    Some("Default columns per indentation level."),
                    &["2", "4", "8"],
                    width_idx,
                    theme,
                ) {
                    let w = [2u8, 4, 8][i];
                    update_default_rule(Box::new(move |r| r.tab_width = w));
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Auto-indent on Enter",
                    Some("Preserve leading whitespace and open blocks automatically."),
                    base_rule.auto_indent,
                    theme,
                ) {
                    update_default_rule(Box::new(move |r| r.auto_indent = v));
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Trim trailing whitespace",
                    Some("Strip trailing spaces at line ends whenever saving files."),
                    base_rule.trim_trailing_ws,
                    theme,
                ) {
                    update_default_rule(Box::new(move |r| r.trim_trailing_ws = v));
                }
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Ensure final newline on save",
                    Some("Keep a single trailing newline at EOF for clean diffs and configs."),
                    base_rule.final_newline,
                    theme,
                ) {
                    update_default_rule(Box::new(move |r| r.final_newline = v));
                }
            });

            settings_card(ui, Some("Per-file language rules"), theme, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Language-specific indentation, wrap and save rules live in the status bar \
                             at the bottom of the editor whenever a file of that type is open.",
                        )
                        .size(11.5)
                        .color(theme.fg_muted),
                    )
                    .wrap_mode(egui::TextWrapMode::Wrap),
                );
                ui.add_space(6.0);
                let chip_font = FontId::monospace(10.5);
                let max_row_w = ui.available_width().max(160.0);
                let chips: Vec<(String, f32)> = settings
                    .editor_rules
                    .iter()
                    .map(|r| {
                        let label = if r.ext == "*" {
                            "* (default)".to_string()
                        } else {
                            format!(".{}", r.ext)
                        };
                        let tw = ui
                            .painter()
                            .layout_no_wrap(label.clone(), chip_font.clone(), theme.fg_muted)
                            .size()
                            .x;
                        (label, (tw + 14.0).ceil())
                    })
                    .collect();
                let mut rows: Vec<Vec<(String, f32)>> = Vec::new();
                let mut cur_row: Vec<(String, f32)> = Vec::new();
                let mut cur_w = 0.0_f32;
                for (label, cw) in chips {
                    let needed = if cur_row.is_empty() { cw } else { cw + 5.0 };
                    if !cur_row.is_empty() && cur_w + needed > max_row_w {
                        rows.push(std::mem::take(&mut cur_row));
                        cur_w = 0.0;
                    }
                    cur_w += if cur_row.is_empty() { cw } else { cw + 5.0 };
                    cur_row.push((label, cw));
                }
                if !cur_row.is_empty() {
                    rows.push(cur_row);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                    for row in rows {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            for (label, cw) in row {
                                let (r, _) = ui.allocate_exact_size(Vec2::new(cw, 22.0), Sense::hover());
                                let p = ui.painter();
                                p.rect_filled(r, CornerRadius::same(6), theme.bg_rail);
                                p.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, theme.border), StrokeKind::Inside);
                                p.text(r.center(), Align2::CENTER_CENTER, &label, chip_font.clone(), theme.fg_muted);
                            }
                        });
                    }
                });
                card_divider(ui, theme);
                if settings_action_row(
                    ui,
                    "Restore default rules",
                    Some("Reset all file extension indentation, wrap and whitespace rules to factory defaults."),
                    "Reset rules",
                    theme,
                ) {
                    manager.update_settings(|s| s.editor_rules = ams_core::storage::default_editor_rules());
                }
            });
        }
        SettingsTab::Shortcuts => shortcuts_body(ui, modal, settings, manager, theme),
        SettingsTab::Sessions => {
            settings_card(ui, Some("Backup & import"), theme, |ui| {
                if settings_action_row(
                    ui,
                    "Export saved sessions",
                    Some("Save hosts, folders and options to a portable .json file. Passwords are never exported."),
                    "Export…",
                    theme,
                ) {
                    actions.push(AppAction::ExportSessionsFile);
                }
                card_divider(ui, theme);
                if settings_action_row(
                    ui,
                    "Import sessions from file",
                    Some("Merge hosts from a previously exported .json file without overwriting existing ones."),
                    "Import…",
                    theme,
                ) {
                    actions.push(AppAction::ImportSessionsFile);
                }
                card_divider(ui, theme);
                if settings_action_row(
                    ui,
                    "Import from ~/.ssh/config",
                    Some("Bring in Host aliases, usernames, ports and key paths from your OpenSSH config."),
                    "Import SSH",
                    theme,
                ) {
                    actions.push(AppAction::ImportSshConfig);
                }
            });

            settings_card(ui, Some("Trusted servers"), theme, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "The first time you connect to a server its key is saved; a different key later triggers a security warning.",
                        )
                        .size(11.5)
                        .color(theme.fg_muted),
                    )
                    .wrap_mode(egui::TextWrapMode::Wrap),
                );
                ui.add_space(6.0);
                let hosts = modal
                    .known_hosts
                    .get_or_insert_with(|| ams_ssh::KnownHostsStore::load_default().list())
                    .clone();
                if hosts.is_empty() {
                    ui.label(RichText::new("No servers remembered yet.").size(12.0).color(theme.fg_muted));
                }
                for (idx, (id, algo, fp)) in hosts.into_iter().enumerate() {
                    if idx > 0 {
                        card_divider(ui, theme);
                    }
                    ui.horizontal(|ui| {
                        let row_w = ui.available_width();
                        let text_w = (row_w - 190.0).max(120.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(text_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_max_width(text_w);
                                ui.label(RichText::new(&id).size(12.5).color(theme.fg_primary));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("{algo}  {fp}"))
                                            .monospace()
                                            .size(10.5)
                                            .color(theme.fg_muted),
                                    )
                                    .truncate(),
                                );
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if mini_button(ui, "Forget", 64.0, false, theme)
                                .on_hover_text("Remove saved fingerprint so you can re-verify next connect")
                                .clicked()
                            {
                                actions.push(AppAction::ForgetKnownHost(id.clone()));
                                modal.known_hosts = None;
                            }
                            if mini_button(ui, "Copy", 56.0, false, theme)
                                .on_hover_text("Copy SHA-256 fingerprint")
                                .clicked()
                            {
                                ui.ctx().copy_text(fp);
                            }
                        });
                    });
                }
            });
        }
        SettingsTab::About => {
            settings_card(ui, Some("AMS Term"), theme, |ui| {
                settings_row_layout(
                    ui,
                    "Installed version",
                    Some("Built with Rust & egui for fast native terminal and SFTP workflows."),
                    90.0,
                    theme,
                    |ui| {
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .monospace()
                                .size(12.5)
                                .strong()
                                .color(theme.accent),
                        );
                    },
                );
                card_divider(ui, theme);
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Check for updates on startup",
                    Some("Queries GitHub public releases only; no telemetry leaves your machine."),
                    settings.check_updates,
                    theme,
                ) {
                    manager.update_settings(|s| s.check_updates = v);
                }
                card_divider(ui, theme);
                let checking = matches!(modal.update, UpdateUi::Checking);
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!checking, |ui| {
                        if mini_button(ui, if checking { "Checking…" } else { "Check now" }, 96.0, false, theme)
                            .clicked()
                        {
                            modal.update = UpdateUi::Checking;
                            actions.push(AppAction::CheckForUpdates);
                        }
                    });
                    match &modal.update {
                        UpdateUi::Unknown => {}
                        UpdateUi::Checking => {
                            ui.label(RichText::new("Contacting GitHub…").size(12.0).color(theme.fg_muted));
                        }
                        UpdateUi::UpToDate => {
                            ui.label(RichText::new("You are on the latest version.").size(12.0).color(theme.fg_muted));
                        }
                        UpdateUi::Failed(e) => {
                            ui.label(RichText::new(format!("Check failed: {e}")).size(12.0).color(theme.status_err));
                        }
                        UpdateUi::Available(r) => {
                            ui.label(RichText::new(format!("Version {} available", r.version)).size(12.0).color(theme.accent));
                            let url = r.download_url.clone().unwrap_or_else(|| r.page_url.clone());
                            if mini_button(ui, "Download", 84.0, true, theme).clicked() {
                                actions.push(AppAction::OpenUrl(url));
                            }
                            if mini_button(ui, "Notes", 66.0, false, theme).clicked() {
                                actions.push(AppAction::OpenUrl(r.page_url.clone()));
                            }
                        }
                    }
                });
            });

            settings_card(ui, Some("Help & local data"), theme, |ui| {
                if settings_action_row(
                    ui,
                    "Welcome guide",
                    Some("Revisit the interactive feature tour anytime."),
                    "Show guide",
                    theme,
                ) {
                    actions.push(AppAction::OpenGuide(crate::welcome::GuideKind::Welcome));
                }
                card_divider(ui, theme);
                if settings_action_row(
                    ui,
                    "What's new",
                    Some("Highlights from recent releases."),
                    "What's new",
                    theme,
                ) {
                    actions.push(AppAction::OpenGuide(crate::welcome::GuideKind::WhatsNew));
                }
                if let Some(dir) = ams_core::storage::config_dir() {
                    card_divider(ui, theme);
                    if settings_action_row(
                        ui,
                        "Backups folder",
                        Some("Sessions and settings are backed up daily (last 7 kept)."),
                        "Open backups",
                        theme,
                    ) {
                        actions.push(AppAction::OpenFolder(
                            dir.join("backups").to_string_lossy().into_owned(),
                        ));
                    }
                    card_divider(ui, theme);
                    if settings_action_row(
                        ui,
                        "Settings folder",
                        Some("Contains settings.toml, sessions.toml and known_hosts.toml."),
                        "Open folder",
                        theme,
                    ) {
                        actions.push(AppAction::OpenFolder(dir.to_string_lossy().into_owned()));
                    }
                }
            });
        }
        SettingsTab::Agents => {
            settings_card(ui, Some("Local MCP server"), theme, |ui| {
                if let Some(v) = settings_toggle_row(
                    ui,
                    "Enable local agent server",
                    Some("Allows AI tools and scripts to drive your terminals. Applies on next launch."),
                    settings.agent_enabled,
                    theme,
                ) {
                    manager.update_settings(|s| s.agent_enabled = v);
                }
                card_divider(ui, theme);
                let parsed = modal.port_buf.trim().parse::<u16>().ok().filter(|p| *p > 0);
                settings_row_layout(
                    ui,
                    "Preferred port",
                    Some("Applied on next launch (default 7878)."),
                    152.0,
                    theme,
                    |ui| {
                        ui.add_enabled_ui(
                            parsed.is_some() && parsed != Some(settings.agent_port),
                            |ui| {
                                if mini_button(ui, "Apply", 64.0, false, theme).clicked()
                                    && let Some(p) = parsed
                                {
                                    manager.update_settings(|s| s.agent_port = p);
                                }
                            },
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut modal.port_buf)
                                .desired_width(68.0)
                                .font(FontId::monospace(12.5)),
                        );
                    },
                );
                if parsed.is_none() {
                    ui.label(
                        RichText::new("Enter a port between 1 and 65535")
                            .size(10.5)
                            .color(theme.status_err),
                    );
                }
            });

            settings_card(ui, Some("Access control"), theme, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Permission level, bearer token and MCP client snippets live in the AI Hub \
                             tab of the Sessions sidebar (robot icon in the dock).",
                        )
                        .size(11.5)
                        .color(theme.fg_muted),
                    )
                    .wrap_mode(egui::TextWrapMode::Wrap),
                );
            });
        }
    }
}

fn shortcut_label(manager: &Arc<SessionManager>, id: &str) -> String {
    if let Some(sid) = id.strip_prefix("snippet:") {
        return manager
            .snippets()
            .into_iter()
            .find(|s| s.id == sid)
            .map(|s| format!("Snippet: {}", s.name))
            .unwrap_or_else(|| id.to_string());
    }
    crate::keymap::COMMANDS
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.label.to_string())
        .unwrap_or_else(|| id.to_string())
}

fn shortcuts_body(
    ui: &mut Ui,
    modal: &mut SettingsModalState,
    settings: &ams_core::AppSettings,
    manager: &Arc<SessionManager>,
    theme: &AppTheme,
) {
    use crate::keymap::{COMMANDS, default_text, shortcut_text};

    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut modal.shortcut_filter)
                .hint_text("Filter shortcuts…")
                .desired_width(ui.available_width()),
        );
    });
    ui.add_space(6.0);

    if let Some(msg) = &modal.shortcut_msg {
        ui.label(RichText::new(msg).size(11.5).color(theme.accent));
        ui.add_space(4.0);
    }
    let filter = modal.shortcut_filter.trim().to_ascii_lowercase();
    let matches_filter = |label: &str, group: &str| {
        filter.is_empty()
            || label.to_ascii_lowercase().contains(&filter)
            || group.to_ascii_lowercase().contains(&filter)
    };
    let mut start_capture: Option<String> = None;
    let mut set_text: Option<(String, Option<String>)> = None; // None = reset to default

    let mut groups: Vec<&str> = Vec::new();
    for c in COMMANDS {
        if !groups.contains(&c.group) {
            groups.push(c.group);
        }
    }
    for g in groups {
        let items: Vec<_> = COMMANDS
            .iter()
            .filter(|c| c.group == g && matches_filter(c.label, g))
            .collect();
        if items.is_empty() {
            continue;
        }
        settings_card(ui, Some(g), theme, |ui| {
            for (idx, c) in items.iter().enumerate() {
                if idx > 0 {
                    card_divider(ui, theme);
                }
                let cur = shortcut_text(&settings.keybindings, c.id);
                match shortcut_row(
                    ui,
                    c.label,
                    &cur,
                    cur != default_text(c.id),
                    modal.capturing.as_deref() == Some(c.id),
                    theme,
                ) {
                    ShortcutClick::Rebind => start_capture = Some(c.id.to_string()),
                    ShortcutClick::Clear => set_text = Some((c.id.to_string(), Some(String::new()))),
                    ShortcutClick::Reset => set_text = Some((c.id.to_string(), None)),
                    ShortcutClick::None => {}
                }
            }
        });
    }

    let snippets: Vec<_> = manager
        .snippets()
        .into_iter()
        .filter(|sn| matches_filter(&sn.name, "Snippets & macros"))
        .collect();
    if filter.is_empty() || !snippets.is_empty() {
        settings_card(ui, Some("Snippets & macros"), theme, |ui| {
            if snippets.is_empty() {
                ui.label(
                    RichText::new("Create snippets in the sidebar, then bind them to a key here.")
                        .size(11.5)
                        .color(theme.fg_muted),
                );
            } else {
                for (idx, sn) in snippets.iter().enumerate() {
                    if idx > 0 {
                        card_divider(ui, theme);
                    }
                    let id = format!("snippet:{}", sn.id);
                    let cur = settings.keybindings.get(&id).cloned().unwrap_or_default();
                    match shortcut_row(
                        ui,
                        &sn.name,
                        &cur,
                        false,
                        modal.capturing.as_deref() == Some(id.as_str()),
                        theme,
                    ) {
                        ShortcutClick::Rebind => start_capture = Some(id),
                        ShortcutClick::Clear | ShortcutClick::Reset => set_text = Some((id, None)),
                        ShortcutClick::None => {}
                    }
                }
            }
        });
    }

    if mini_button(ui, "Restore all defaults", 150.0, false, theme).clicked() {
        manager.update_settings(|s| s.keybindings.clear());
        modal.capturing = None;
        modal.shortcut_msg = Some("All shortcuts restored".to_string());
    }
    ui.add_space(4.0);

    if let Some((id, val)) = set_text {
        manager.update_settings(|s| match val {
            Some(v) => {
                s.keybindings.insert(id.clone(), v);
            }
            None => {
                s.keybindings.remove(&id);
            }
        });
        modal.capturing = None;
        modal.shortcut_msg = None;
    }
    if let Some(id) = start_capture {
        modal.capturing = Some(id);
        modal.shortcut_msg = None;
    }
}

enum ShortcutClick {
    None,
    Rebind,
    Clear,
    Reset,
}

/// `label ........ [↺] [Ctrl+T] [×]`
fn shortcut_row(
    ui: &mut Ui,
    label: &str,
    combo: &str,
    changed: bool,
    capturing: bool,
    theme: &AppTheme,
) -> ShortcutClick {
    let mut out = ShortcutClick::None;
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(label).size(12.5).color(theme.fg_primary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            if !combo.is_empty() && !capturing
                && mini_button(ui, "×", 22.0, false, theme)
                    .on_hover_text("Remove shortcut")
                    .clicked()
            {
                out = ShortcutClick::Clear;
            }
            let text = if capturing {
                "Press keys…  (Esc cancels)".to_string()
            } else if combo.is_empty() {
                "Unassigned".to_string()
            } else {
                combo.to_string()
            };
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(168.0, 24.0), Sense::click());
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                CornerRadius::same(7),
                if capturing {
                    theme.accent.gamma_multiply(0.14)
                } else if resp.hovered() {
                    theme.bg_hover
                } else {
                    theme.bg_panel
                },
            );
            painter.rect_stroke(
                rect,
                CornerRadius::same(7),
                Stroke::new(
                    1.0,
                    if capturing || resp.hovered() { theme.accent } else { theme.border },
                ),
                StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                FontId::monospace(11.5),
                if combo.is_empty() && !capturing { theme.fg_muted } else { theme.fg_primary },
            );
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                out = ShortcutClick::Rebind;
            }
            if changed
                && !capturing
                && mini_button(ui, "↺", 22.0, false, theme)
                    .on_hover_text("Restore default")
                    .clicked()
            {
                out = ShortcutClick::Reset;
            }
        });
    });
    ui.add_space(1.0);
    out
}

fn group_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Left-hand navigation entry of the settings window.
fn settings_nav_item(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    label: &str,
    selected: bool,
    theme: &AppTheme,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(
            rect,
            CornerRadius::same(9),
            theme.accent.gamma_multiply(0.16),
        );
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.top() + 9.0),
                Pos2::new(rect.left() + 3.0, rect.bottom() - 9.0),
            ),
            CornerRadius::same(2),
            theme.accent,
        );
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(9), theme.bg_hover.gamma_multiply(0.7));
    }
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_center_size(
            Pos2::new(rect.left() + 20.0, rect.center().y),
            Vec2::splat(16.0),
        ),
        if selected { theme.fg_primary } else { theme.fg_muted },
    );
    painter.text(
        Pos2::new(rect.left() + 38.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        if selected { theme.fg_primary } else { theme.fg_muted },
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Rounded grouped card for related settings rows.
fn settings_card(
    ui: &mut Ui,
    title: Option<&str>,
    theme: &AppTheme,
    add_contents: impl FnOnce(&mut Ui),
) {
    if let Some(t) = title {
        ui.label(RichText::new(t).size(11.5).strong().color(theme.fg_muted));
        ui.add_space(4.0);
    }
    let w = ui.available_width();
    egui::Frame::new()
        .fill(theme.bg_panel)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(egui::Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width((w - 28.0).max(160.0));
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 2.0);
            add_contents(ui);
        });
    ui.add_space(12.0);
}

fn card_divider(ui: &mut Ui, theme: &AppTheme) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(r, CornerRadius::ZERO, theme.border.gamma_multiply(0.7));
    ui.add_space(4.0);
}

fn settings_row_layout<R>(
    ui: &mut Ui,
    title: &str,
    desc: Option<&str>,
    control_w: f32,
    theme: &AppTheme,
    control: impl FnOnce(&mut Ui) -> R,
) -> (Rect, R) {
    let row_w = ui.available_width();
    let inner_w = (row_w - 4.0).max(160.0);
    let text_w = (inner_w - control_w - 18.0).max(110.0);
    let row = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(2, 6))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            let row_left = ui.cursor().left();
            let row_top = ui.cursor().top();
            let text_resp = ui.allocate_ui_with_layout(
                Vec2::new(text_w, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(text_w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(title).size(12.5).color(theme.fg_primary),
                        )
                        .wrap_mode(egui::TextWrapMode::Wrap),
                    );
                    if let Some(d) = desc {
                        ui.add(
                            egui::Label::new(
                                RichText::new(d).size(11.0).color(theme.fg_muted),
                            )
                            .wrap_mode(egui::TextWrapMode::Wrap),
                        );
                    }
                },
            );
            let row_h = text_resp.response.rect.height().max(28.0);
            ui.expand_to_include_rect(Rect::from_min_size(
                Pos2::new(row_left, row_top),
                Vec2::new(inner_w, row_h),
            ));
            let ctrl_rect = Rect::from_min_size(
                Pos2::new(row_left + inner_w - control_w, row_top),
                Vec2::new(control_w, row_h),
            );
            let mut ctrl_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(ctrl_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            ctrl_ui.set_max_width(control_w);
            ctrl_ui.spacing_mut().item_spacing.x = 0.0;
            control(&mut ctrl_ui)
        });
    (row.response.rect, row.inner)
}

fn stepper_seg_btn(ui: &mut Ui, label: &str, theme: &AppTheme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(26.0, 24.0), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, CornerRadius::same(6), theme.bg_hover);
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.0),
        if hovered {
            theme.fg_primary
        } else {
            theme.fg_muted
        },
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Row with a title and a segmented pill selector. Returns the picked index.
fn settings_choice_row(
    ui: &mut Ui,
    title: &str,
    desc: Option<&str>,
    options: &[&str],
    current: usize,
    theme: &AppTheme,
) -> Option<usize> {
    let font = FontId::proportional(11.5);
    let widths: Vec<f32> = options
        .iter()
        .map(|l| {
            let w = ui
                .painter()
                .layout_no_wrap((*l).to_string(), font.clone(), theme.fg_primary)
                .size()
                .x;
            (w + 20.0).max(46.0)
        })
        .collect();
    let total_w: f32 =
        widths.iter().sum::<f32>() + 4.0 + (options.len().saturating_sub(1) as f32) * 2.0;
    let mut picked = None;
    settings_row_layout(ui, title, desc, total_w, theme, |ui| {
        egui::Frame::new()
            .fill(theme.bg_rail)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (i, (label, &w)) in options.iter().zip(&widths).enumerate() {
                        let active = i == current;
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
                        let hovered = resp.hovered();
                        let painter = ui.painter();
                        if active {
                            painter.rect_filled(rect, CornerRadius::same(6), theme.bg_surface);
                            painter.rect_stroke(
                                rect,
                                CornerRadius::same(6),
                                Stroke::new(1.0, theme.accent.gamma_multiply(0.75)),
                                StrokeKind::Inside,
                            );
                        } else if hovered {
                            painter.rect_filled(rect, CornerRadius::same(6), theme.bg_hover);
                        }
                        painter.text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            *label,
                            font.clone(),
                            if active || hovered {
                                theme.fg_primary
                            } else {
                                theme.fg_muted
                            },
                        );
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            picked = Some(i);
                        }
                    }
                });
            });
    });
    picked
}

/// Row with a title, optional description and a percentage slider. Returns the new value when changed.
fn settings_slider_row(
    ui: &mut Ui,
    title: &str,
    desc: Option<&str>,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    theme: &AppTheme,
) -> Option<f32> {
    let mut v = value;
    settings_row_layout(ui, title, desc, 204.0, theme, |ui| {
        ui.spacing_mut().slider_width = 146.0;
        ui.add(
            egui::Slider::new(&mut v, range)
                .show_value(true)
                .custom_formatter(|n, _| format!("{:.0}%", n * 100.0))
                .custom_parser(|s| {
                    s.trim()
                        .trim_end_matches('%')
                        .parse::<f64>()
                        .ok()
                        .map(|n| n / 100.0)
                }),
        );
    });
    ((v - value).abs() > f32::EPSILON).then_some(v)
}

/// Row with a title, optional description and a `−  value  +` pill stepper. Returns -1, 0 or +1.
fn settings_stepper_row(
    ui: &mut Ui,
    title: &str,
    desc: Option<&str>,
    value: &str,
    theme: &AppTheme,
) -> i32 {
    let mut delta = 0;
    let val_font = FontId::monospace(11.5);
    let val_w = (ui
        .painter()
        .layout_no_wrap(value.to_string(), val_font.clone(), theme.fg_primary)
        .size()
        .x
        + 14.0)
        .max(66.0);
    let total_w = 26.0 + 2.0 + val_w + 2.0 + 26.0 + 4.0;
    settings_row_layout(ui, title, desc, total_w, theme, |ui| {
        egui::Frame::new()
            .fill(theme.bg_rail)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if stepper_seg_btn(ui, "−", theme).clicked() {
                        delta = -1;
                    }
                    ui.add_sized(
                        [val_w, 24.0],
                        egui::Label::new(
                            RichText::new(value)
                                .font(val_font)
                                .color(theme.fg_primary),
                        ),
                    );
                    if stepper_seg_btn(ui, "+", theme).clicked() {
                        delta = 1;
                    }
                });
            });
    });
    delta
}

fn settings_action_row(
    ui: &mut Ui,
    title: &str,
    desc: Option<&str>,
    button_label: &str,
    theme: &AppTheme,
) -> bool {
    let font = FontId::proportional(12.0);
    let bw = (ui
        .painter()
        .layout_no_wrap(button_label.to_string(), font, theme.fg_primary)
        .size()
        .x
        + 24.0)
        .max(92.0);
    let (_, clicked) = settings_row_layout(ui, title, desc, bw, theme, |ui| {
        mini_button(ui, button_label, bw, false, theme)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
    });
    clicked
}

fn modal_done_button(ui: &mut Ui, label: &str, theme: &AppTheme) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(82.0, 30.0), Sense::click());
    let hovered = response.hovered();
    let fill = if hovered {
        theme.accent.gamma_multiply(0.92)
    } else {
        theme.accent
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(8), fill);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.5),
        theme.on_accent(),
    );
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

fn settings_toggle_row(
    ui: &mut Ui,
    title: &str,
    desc: Option<&str>,
    value: bool,
    theme: &AppTheme,
) -> Option<bool> {
    let (_, clicked) = settings_row_layout(ui, title, desc, 38.0, theme, |ui| {
        let sw = 38.0;
        let sh = 22.0;
        let (track, response) = ui.allocate_exact_size(Vec2::new(sw, sh), Sense::click());
        let painter = ui.painter();
        let track_fill = if value { theme.accent } else { theme.bg_rail };
        painter.rect_filled(track, CornerRadius::same(11), track_fill);
        painter.rect_stroke(
            track,
            CornerRadius::same(11),
            Stroke::new(
                1.0,
                if value {
                    theme.accent
                } else if response.hovered() {
                    theme.accent.gamma_multiply(0.6)
                } else {
                    theme.border
                },
            ),
            StrokeKind::Inside,
        );
        let knob_x = if value {
            track.right() - 11.0
        } else {
            track.left() + 11.0
        };
        // The knob must stand out from the track in either state, whatever the accent colour is.
        let lum = |c: Color32| 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
        let knob = if value {
            if lum(theme.accent) > 140.0 {
                Color32::from_rgb(24, 24, 28)
            } else {
                Color32::WHITE
            }
        } else {
            theme.fg_muted
        };
        painter.circle_filled(Pos2::new(knob_x, track.center().y), 8.0, knob);
        response.on_hover_cursor(CursorIcon::PointingHand).clicked()
    });
    clicked.then_some(!value)
}

/// A live sample of the terminal cursor: types a command in a loop so you can see the shape,
/// the glide while typing and the blink at rest exactly as the terminal will draw them.
fn cursor_preview(ui: &mut Ui, style: ams_core::CursorStyle, smooth: bool, theme: &AppTheme) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 66.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(10), theme.bg_terminal);
    painter.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, theme.border), StrokeKind::Inside);
    let font = FontId::monospace(14.0);
    let (cell_w, cell_h) = ui.ctx().fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font)));
    let prompt = "user@host:~$ ";
    let phrase = "ls -la /var/log";
    let t = ui.input(|i| i.time) as f32;
    let cycle = 7.0;
    let ph = t % cycle;
    let typed = ((ph / 0.14) as usize).min(phrase.chars().count());
    let since_move = if typed >= phrase.chars().count() { ph - phrase.chars().count() as f32 * 0.14 } else { (ph % 0.14).min(0.1) };
    let origin = Pos2::new(rect.left() + 14.0, rect.center().y - cell_h * 0.5);
    let text: String = format!("{prompt}{}", phrase.chars().take(typed).collect::<String>());
    painter.text(origin, Align2::LEFT_TOP, &text, font.clone(), theme.term_fg);
    let target = Pos2::new(origin.x + text.chars().count() as f32 * cell_w, origin.y);
    // Glide (smooth) or jump (classic).
    let id = egui::Id::NULL.with("ams_cursor_preview_pos");
    let prev: Pos2 = ui.data(|d| d.get_temp(id)).unwrap_or(target);
    let dt = ui.input(|i| i.stable_dt).min(0.05);
    let pos = if smooth {
        let k = 1.0 - (-dt / 0.022).exp();
        let p = prev + (target - prev) * k;
        if (target - p).length() < 0.3 { target } else { p }
    } else {
        target
    };
    ui.data_mut(|d| d.insert_temp(id, pos));
    let open = if smooth {
        if since_move > 0.6 {
            let phase = ((since_move - 0.6) / 1.1).fract();
            let wave = 0.5 + 0.5 * (phase * std::f32::consts::TAU).cos();
            wave * wave * (3.0 - 2.0 * wave)
        } else {
            1.0
        }
    } else if (since_move / 0.53) as i32 % 2 == 0 || since_move < 0.4 {
        1.0
    } else {
        0.0
    };
    let col = theme.cursor_bg;
    match style {
        ams_core::CursorStyle::Bar => {
            let h = cell_h * open.max(0.001);
            let r = Rect::from_min_size(Pos2::new(pos.x, pos.y + (cell_h - h) * 0.5), Vec2::new(2.2, h));
            painter.rect_filled(r, CornerRadius::same(2), col);
        }
        ams_core::CursorStyle::Underline => {
            let w = cell_w * open.max(0.001);
            let r = Rect::from_min_size(Pos2::new(pos.x + (cell_w - w) * 0.5, pos.y + cell_h - 2.0), Vec2::new(w, 2.0));
            painter.rect_filled(r, CornerRadius::ZERO, col);
        }
        ams_core::CursorStyle::Block => {
            let r = Rect::from_min_size(pos, Vec2::new(cell_w, cell_h)).scale_from_center(open.sqrt().max(0.001));
            painter.rect_filled(r, CornerRadius::same(3), col);
        }
    }
    painter.text(
        Pos2::new(rect.right() - 10.0, rect.bottom() - 6.0),
        Align2::RIGHT_BOTTOM,
        if smooth { "Smooth" } else { "Classic" },
        FontId::proportional(10.0),
        theme.fg_muted,
    );
    // Animate only while hovered so an idle Settings window doesn't repaint at 60 fps.
    if response.hovered() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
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
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    let stroke_color = if selected || hovered {
        current_theme.accent
    } else {
        current_theme.border
    };
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(if selected { 1.5 } else { 1.0 }, stroke_color),
        StrokeKind::Inside,
    );
    if selected {
        let stripe = Rect::from_min_size(
            Pos2::new(rect.left() + 1.0, rect.top() + 1.0),
            Vec2::new(2.0, rect.height() - 2.0),
        );
        painter.rect_filled(stripe, CornerRadius::same(8), current_theme.accent);
    }
    (rect, response)
}

fn theme_swatch_card(
    ui: &mut Ui,
    th: ThemeName,
    selected: bool,
    width: f32,
    current_theme: &AppTheme,
) -> Response {
    let (rect, response) =
        paint_selectable_card_chrome(ui, Vec2::new(width, 38.0), selected, current_theme);
    let painter = ui.painter();

    let preview = AppTheme::from_name(th);
    let swatch_size = 10.0;
    let swatch_gap = 4.0;
    let mut swatch_x = rect.left() + 13.0;
    for color in [preview.bg_ribbon, preview.bg_terminal, preview.accent] {
        let swatch_rect = Rect::from_min_size(
            Pos2::new(swatch_x, rect.center().y - swatch_size / 2.0),
            Vec2::splat(swatch_size),
        );
        painter.rect_filled(swatch_rect, CornerRadius::same(8), color);
        painter.rect_stroke(
            swatch_rect,
            CornerRadius::same(8),
            Stroke::new(1.0, current_theme.border),
            StrokeKind::Inside,
        );
        swatch_x += swatch_size + swatch_gap;
    }

    painter.text(
        Pos2::new(swatch_x + 6.0, rect.center().y),
        Align2::LEFT_CENTER,
        th.label(),
        FontId::proportional(12.0),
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
    width: f32,
    current_theme: &AppTheme,
    atlas: &PixelIconAtlas,
) -> Response {
    let (rect, response) =
        paint_selectable_card_chrome(ui, Vec2::new(width, 52.0), selected, current_theme);
    let painter = ui.painter();

    painter.text(
        Pos2::new(rect.left() + 13.0, rect.top() + 15.0),
        Align2::LEFT_CENTER,
        pack.label(),
        FontId::proportional(12.0),
        if selected {
            current_theme.fg_primary
        } else {
            current_theme.fg_primary.gamma_multiply(0.92)
        },
    );

    let strip_w = (width - 26.0).min(122.0);
    let strip_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 12.0, rect.top() + 25.0),
        Vec2::new(strip_w, 22.0),
    );
    painter.rect_filled(strip_rect, CornerRadius::same(7), current_theme.bg_ribbon);
    painter.rect_stroke(
        strip_rect,
        CornerRadius::same(7),
        Stroke::new(1.0, current_theme.border),
        StrokeKind::Inside,
    );

    let mut ix = strip_rect.left() + 8.0;
    let iy = strip_rect.center().y - 8.0;
    for &icon in &PixelIconAtlas::PREVIEW_ICONS {
        let icon_rect = Rect::from_min_size(Pos2::new(ix, iy), Vec2::splat(16.0));
        atlas.paint_preview(painter, pack, icon, icon_rect);
        ix += 26.0;
    }

    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn mini_button(ui: &mut Ui, label: &str, width: f32, active: bool, theme: &AppTheme) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::click());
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
    painter.rect_filled(rect, CornerRadius::same(7), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(7),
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
    painter.rect_filled(rect, CornerRadius::same(7), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(7),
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

    let overlay_width = 436.0_f32.min((terminal_rect.width() - 24.0).max(260.0));
    let box_rect = egui::Rect::from_min_size(
        egui::pos2(
            terminal_rect.max.x - overlay_width - 14.0,
            terminal_rect.min.y + 12.0,
        ),
        Vec2::new(overlay_width, 44.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(box_rect), |ui| {
        egui::Frame::new()
            .fill(theme.bg_surface)
            .stroke(Stroke::new(1.0, theme.accent.gamma_multiply(0.55)))
            .corner_radius(CornerRadius::same(12))
            .shadow(egui::Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: Color32::from_black_alpha(if theme.is_dark_ui { 110 } else { 36 }),
            })
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_min_width(overlay_width - 26.0);
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.horizontal_centered(|ui| {
                    // Magnifier glyph
                    let (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    let p = ui.painter();
                    let c = Pos2::new(icon_rect.left() + 7.0, icon_rect.top() + 7.0);
                    let st = Stroke::new(1.6, theme.fg_muted);
                    p.circle_stroke(c, 4.7, st);
                    p.line_segment(
                        [
                            Pos2::new(c.x + 3.4, c.y + 3.4),
                            Pos2::new(icon_rect.left() + 15.0, icon_rect.top() + 15.0),
                        ],
                        st,
                    );

                    let controls_w = 196.0;
                    let text_width = (ui.available_width() - controls_w).max(90.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut search.query)
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::ZERO)
                            .font(FontId::proportional(13.0))
                            .text_color(theme.fg_primary)
                            .hint_text("Find in scrollback…")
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
                    if mini_button(ui, "Aa", 28.0, search.case_sensitive, theme).clicked() {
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

                    if mini_button(ui, "↑", 26.0, false, theme).clicked() {
                        step_search_match(search, false, session);
                        refocus_query = true;
                    }
                    if mini_button(ui, "↓", 26.0, false, theme).clicked() {
                        step_search_match(search, true, session);
                        refocus_query = true;
                    }
                    if refocus_query && search.open {
                        resp.request_focus();
                    }
                    if mini_button(ui, "×", 26.0, false, theme).clicked() {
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
        let items = build_palette_items(&manager, &shells, &[]);

        assert!(items
            .iter()
            .any(|i| i.label == "New local shell" && i.shortcut == Some("Ctrl+T")));
        assert!(items
            .iter()
            .any(|i| i.label == "Split right" && i.shortcut == Some("Ctrl+Shift+D")));
        assert!(items
            .iter()
            .any(|i| i.label == "Split down" && i.shortcut == Some("Ctrl+Shift+E")));
        assert!(items
            .iter()
            .any(|i| i.label == "Show or hide the sidebar" && i.shortcut == Some("Ctrl+B")));
        assert!(items
            .iter()
            .any(|i| i.label == "Search the terminal" && i.shortcut == Some("Ctrl+F")));
        assert!(items.iter().any(|i| i.label == "Broadcast typing to all panes"));
        assert!(items.iter().any(|i| i.label == "Settings"));

        for (preset, label) in [
            (LayoutPreset::Single, "one pane"),
            (LayoutPreset::TwoCols, "two columns"),
            (LayoutPreset::TwoRows, "two rows"),
            (LayoutPreset::FourGrid, "grid of four"),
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

        let items = build_palette_items(&manager, &shells, &[]);
        let filtered = filter_palette_items(&items, "split");
        assert!(filtered.len() >= 2);
        assert!(filtered[0].label.to_lowercase().starts_with("split"));
        assert!(filtered[1].label.to_lowercase().starts_with("split"));
        assert!(filtered.iter().any(|i| i.label == "Split right"));
        assert!(filtered.iter().any(|i| i.label == "Split down"));

        let fuzzy = filter_palette_items(&items, "thppr");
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
            ..Default::default()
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
                &[],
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
                &[],
                &theme,
                &mut actions,
            );
            let mut prompt_opt = Some(SnippetPromptState {
                title: "Docker Logs".to_string(),
                template: "docker logs --tail {{lines:100}} {{container}}".to_string(),
                send_enter: true,
                broadcast: false,
                params: ams_core::extract_snippet_params("docker logs --tail {{lines:100}} {{container}}"),
                values: [("lines".to_string(), "100".to_string())].into_iter().collect(),
                focus_first: true,
            });
            render_snippet_prompt_modal(ui.ctx(), &atlas, &mut prompt_opt, &theme, &mut actions);
            let (tx, _rx) = tokio::sync::oneshot::channel();
            let mut hk_queue = VecDeque::from([PendingHostKey {
                prompt: ams_ssh::HostKeyPrompt {
                    host: "example.com".to_string(),
                    port: 22,
                    key_id: "example.com:22".to_string(),
                    algorithm: "ssh-ed25519".to_string(),
                    fingerprint: "SHA256:testfp".to_string(),
                    status: ams_ssh::HostKeyStatus::Unknown,
                },
                reply: tx,
            }]);
            render_host_key_modal(ui.ctx(), &atlas, &mut hk_queue, &theme);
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

    #[test]
    fn settings_tabs_render_cleanly_within_window_bounds() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        atlas.ensure_loaded(&ctx);
        atlas.ensure_previews_loaded(&ctx);
        let theme = AppTheme::mono_ice();
        theme.apply_egui_visuals(&ctx);
        let manager = SessionManager::new(SessionStore::default(), AppSettings::default());
        let mut actions = Vec::new();
        for tab in [
            SettingsTab::Appearance,
            SettingsTab::Terminal,
            SettingsTab::Editor,
            SettingsTab::Shortcuts,
            SettingsTab::Sessions,
            SettingsTab::Agents,
            SettingsTab::About,
        ] {
            let mut modal = SettingsModalState {
                open: true,
                tab,
                ..Default::default()
            };
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 720.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    render_settings_modal(ui.ctx(), &mut modal, &manager, &atlas, &mut actions);
                });
                assert!(!out.shapes.is_empty(), "tab {:?} rendered shapes", tab);
                out.textures_delta.clear();
            }
            let r = ctx
                .memory(|m| m.area_rect(egui::Id::NULL.with("ams_settings_win")))
                .expect("settings rect");
            assert!(
                r.width() <= 845.0,
                "tab {:?} overflowed settings width: got {}",
                tab,
                r.width()
            );
        }
    }
}

/// Miniature of the workspace with the current theme, backdrop, dock position and
/// island spacing, so Appearance changes can be judged before closing Settings.
fn workspace_preview(ui: &mut Ui, settings: &ams_core::AppSettings, theme: &AppTheme) {
    use ams_core::{BackdropStyle, DockMode};
    let w = ui.available_width().min(520.0);
    let h = (w * 0.46).round();
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let outer = Rect::from_center_size(row.center(), Vec2::new(w, h));
    let p = ui.painter_at(outer);
    let ctx = ui.ctx().clone();
    // Same easing as the real workspace, so the preview moves like the app will.
    let gap_px = ctx.animate_value_with_time(egui::Id::NULL.with("ams_preview_gap"), settings.island_gap, 0.18);
    let s = w / 1440.0;
    let gap = (gap_px * s * 1.6).max(1.5);
    let r = |v: f32| CornerRadius::same((v * s * 1.4).round().clamp(2.0, 255.0) as u8);

    // Backdrop
    let (top, bottom) = match settings.backdrop_style {
        BackdropStyle::Solid => (theme.bg_rail, theme.bg_rail),
        BackdropStyle::Midnight => (Color32::from_rgb(18, 24, 44), Color32::from_rgb(8, 10, 20)),
        BackdropStyle::Nebula => (Color32::from_rgb(64, 78, 168), Color32::from_rgb(38, 30, 84)),
        BackdropStyle::Aurora => (Color32::from_rgb(20, 72, 78), Color32::from_rgb(14, 26, 48)),
        BackdropStyle::Ember => (Color32::from_rgb(92, 40, 26), Color32::from_rgb(30, 14, 18)),
    };
    let tint = if settings.frosted_glass { settings.backdrop_opacity.clamp(0.2, 1.0) } else { 1.0 };
    let desk = Color32::from_rgb(70, 80, 96);
    let mix = |c: Color32| {
        let f = |a: u8, b: u8| (a as f32 * tint + b as f32 * (1.0 - tint)).round() as u8;
        Color32::from_rgb(f(c.r(), desk.r()), f(c.g(), desk.g()), f(c.b(), desk.b()))
    };
    // Rounded gradient: a fan over the rounded outline, coloured by height, so the
    // corners stay inside the frame.
    {
        let (top_c, bot_c) = (mix(top), mix(bottom));
        let lerp_c = |t: f32| {
            let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
            Color32::from_rgb(f(top_c.r(), bot_c.r()), f(top_c.g(), bot_c.g()), f(top_c.b(), bot_c.b()))
        };
        let rad = 10.0f32;
        let mut pts = Vec::new();
        for (c, a0) in [
            (Pos2::new(outer.right() - rad, outer.top() + rad), -90.0f32),
            (Pos2::new(outer.right() - rad, outer.bottom() - rad), 0.0),
            (Pos2::new(outer.left() + rad, outer.bottom() - rad), 90.0),
            (Pos2::new(outer.left() + rad, outer.top() + rad), 180.0),
        ] {
            for i in 0..=8 {
                let ang = (a0 + 90.0 * i as f32 / 8.0).to_radians();
                pts.push(c + Vec2::new(ang.cos(), ang.sin()) * rad);
            }
        }
        let mut mesh = egui::Mesh::default();
        let col_at = |q: Pos2| lerp_c(((q.y - outer.top()) / outer.height()).clamp(0.0, 1.0));
        mesh.colored_vertex(outer.center(), col_at(outer.center()));
        for q in &pts {
            mesh.colored_vertex(*q, col_at(*q));
        }
        let n = pts.len() as u32;
        for i in 0..n {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
        }
        p.add(egui::Shape::mesh(mesh));
    }

    // Tab strip
    let dock = settings.dock_mode;
    let strip_h = if dock == DockMode::Floating { 46.0 } else { 36.0 } * s * 1.25;
    let tab = Rect::from_min_size(outer.min + Vec2::new(34.0 * s * 1.25, strip_h * 0.2), Vec2::new(110.0 * s * 1.6, strip_h * 0.6));
    p.rect_filled(tab, r(10.0), theme.bg_surface);
    p.rect_filled(
        Rect::from_min_size(tab.left_bottom() + Vec2::new(6.0, -1.5), Vec2::new(tab.width() - 12.0, 1.5)),
        CornerRadius::ZERO,
        theme.accent,
    );
    p.circle_filled(Pos2::new(outer.left() + 14.0 * s * 1.25, outer.top() + strip_h * 0.5), 4.0, theme.fg_muted);

    // Dock + status bar
    let status_h = match dock {
        DockMode::Floating => 58.0 * s * 1.25,
        DockMode::Top | DockMode::Rail => 30.0 * s * 1.25,
        DockMode::Hidden => 30.0 * s * 1.25,
    };
    let status_h = if dock == DockMode::Top || dock == DockMode::Rail { 0.0 } else { status_h };
    let rail_w = if dock == DockMode::Rail { 46.0 * s * 1.25 } else { 0.0 };
    let dot = |pos: Pos2| p.circle_filled(pos, 2.2, theme.fg_muted.gamma_multiply(0.9));
    match dock {
        DockMode::Floating => {
            let pill = Rect::from_center_size(
                Pos2::new(outer.center().x, outer.bottom() - status_h * 0.5),
                Vec2::new(w * 0.27, status_h * 0.72),
            );
            p.rect_filled(pill, r(18.0), theme.bg_surface.gamma_multiply(0.92));
            for i in 0..8 {
                dot(Pos2::new(pill.left() + pill.width() * (i as f32 + 0.5) / 8.0, pill.center().y));
            }
        }
        DockMode::Top => {
            for i in 0..5 {
                dot(Pos2::new(outer.right() - 130.0 * s * 1.25 - i as f32 * 9.0, outer.top() + strip_h * 0.5));
            }
        }
        DockMode::Rail => {
            for i in 0..6 {
                dot(Pos2::new(outer.left() + rail_w * 0.5, outer.top() + strip_h + 12.0 + i as f32 * 12.0));
            }
        }
        DockMode::Hidden => {}
    }

    // Islands: sessions | terminal over terminal | editor
    let body = Rect::from_min_max(
        Pos2::new(outer.left() + rail_w + gap, outer.top() + strip_h + gap * 0.5),
        Pos2::new(outer.right() - gap, outer.bottom() - status_h.max(gap)),
    );
    let sess_w = body.width() * 0.2;
    let ed_w = body.width() * 0.34;
    let sess = Rect::from_min_size(body.min, Vec2::new(sess_w, body.height()));
    let ed = Rect::from_min_max(Pos2::new(body.right() - ed_w, body.top()), body.max);
    let mid = Rect::from_min_max(Pos2::new(sess.right() + gap, body.top()), Pos2::new(ed.left() - gap, body.bottom()));
    let half = (mid.height() - gap) * 0.55;
    let t1 = Rect::from_min_size(mid.min, Vec2::new(mid.width(), half));
    let t2 = Rect::from_min_max(Pos2::new(mid.left(), t1.bottom() + gap), mid.max);
    let island = |rect: Rect, fill: Color32, focused: bool| {
        p.rect_filled(rect.translate(Vec2::new(0.0, 2.0)), r(16.0), Color32::from_black_alpha(50));
        p.rect_filled(rect, r(16.0), fill);
        if focused {
            p.rect_stroke(rect, r(16.0), Stroke::new(1.0, theme.accent.gamma_multiply(0.55)), StrokeKind::Inside);
        }
        // header line + a few text lines
        let hy = rect.top() + 9.0;
        p.line_segment(
            [Pos2::new(rect.left() + 2.0, hy + 4.0), Pos2::new(rect.right() - 2.0, hy + 4.0)],
            Stroke::new(1.0, theme.border.gamma_multiply(0.6)),
        );
        let mut y = hy + 10.0;
        let mut i = 0;
        while y < rect.bottom() - 6.0 && i < 9 {
            let lw = (rect.width() - 14.0) * [0.7, 0.45, 0.85, 0.3, 0.6, 0.5, 0.75, 0.4, 0.65][i];
            p.rect_filled(
                Rect::from_min_size(Pos2::new(rect.left() + 7.0, y), Vec2::new(lw.max(4.0), 2.5)),
                CornerRadius::same(1),
                theme.fg_muted.gamma_multiply(0.35),
            );
            y += 7.0;
            i += 1;
        }
    };
    island(sess, theme.bg_panel, false);
    island(t1, theme.bg_terminal, true);
    island(t2, theme.bg_terminal, false);
    island(ed, theme.bg_terminal, false);
    p.rect_stroke(outer, CornerRadius::same(10), Stroke::new(1.0, theme.border), StrokeKind::Inside);
}
