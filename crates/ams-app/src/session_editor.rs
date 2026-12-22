//! The dialog that creates or edits a saved session. What every session needs is always in view;
//! the rest waits under "More options", whose closed row says what is set inside.

use ams_core::{AuthMethod, DetectedShell, ShellType};
use egui::{
    Align, Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::actions::{AppAction, SessionEditorState, WizardProtocol};
use crate::menu;
use crate::modals::{
    editor_button, editor_error_banner, editor_modal_frame, form_label, settings_toggle_row, style_modal_scrollbars,
    styled_input_sized,
};
use crate::pixel_icons::{PixelIcon, PixelIconAtlas, icon_button};
use crate::sidebar::{session_color, session_color_name};
use crate::theme::AppTheme;

const WIDTH: f32 = 540.0;
const GAP: f32 = 10.0;
/// Header, protocol selector and footer: what surrounds the scrolling form.
const CHROME_H: f32 = 176.0;
/// Room for a message of up to three lines above the footer.
const MESSAGE_H: f32 = 76.0;

/// Names the dialog offers in its menus.
#[derive(Default)]
pub struct SessionEditorLists {
    pub folders: Vec<String>,
    pub jump_hosts: Vec<String>,
}

pub fn render_session_editor_modal(
    ctx: &Context,
    atlas: &PixelIconAtlas,
    editor_opt: &mut Option<SessionEditorState>,
    shells: &[DetectedShell],
    lists: &SessionEditorLists,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(ed) = editor_opt.as_mut() else {
        return;
    };
    // With a menu open, Escape closes the menu.
    let menu_open = egui::Popup::is_any_open(ctx);
    if !menu_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        actions.push(AppAction::CloseSessionEditor);
        return;
    }
    if !menu_open && ctx.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.any()) && ctx.text_edit_focused() {
        ed.split_host();
        actions.push(AppAction::SaveSessionEditor { and_connect: true });
        return;
    }

    let is_ssh = ed.wizard_proto == WizardProtocol::Ssh;
    let title = match (ed.is_new, is_ssh) {
        (true, true) => "New SSH session",
        (true, false) => "New local session",
        (false, true) => "Edit SSH session",
        (false, false) => "Edit local session",
    };
    // Hung from the top, so opening "More options" doesn't move what is under the pointer.
    let screen_h = ctx.content_rect().height();
    let top = ((screen_h - 680.0) * 0.5).max(12.0);
    let message_h = if ed.error.is_some() || ed.test_result.is_some() { MESSAGE_H } else { 0.0 };
    let form_h = (screen_h - top - 12.0 - CHROME_H - message_h).max(80.0);
    let mut close_clicked = false;

    egui::Window::new("Session editor")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, top))
        .default_width(WIDTH)
        .frame(editor_modal_frame(theme))
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            egui::Frame::new().inner_margin(egui::Margin { left: 22, right: 16, top: 14, bottom: 12 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(17.0).color(theme.fg_primary));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        close_clicked |= icon_button(ui, atlas, PixelIcon::Close, 13.0, "Close").clicked();
                        let (star, tip) = if ed.favorite {
                            (PixelIcon::StarFilled, "Remove from favorites")
                        } else {
                            (PixelIcon::StarOutline, "Add to favorites")
                        };
                        if icon_button(ui, atlas, star, 16.0, tip).clicked() {
                            ed.favorite = !ed.favorite;
                        }
                    });
                });
            });
            egui::Frame::new().inner_margin(egui::Margin { left: 22, right: 22, top: 0, bottom: 14 }).show(ui, |ui| {
                let kinds = [
                    (WizardProtocol::Ssh, Some(PixelIcon::SshServer), "SSH"),
                    (WizardProtocol::LocalShell, Some(PixelIcon::ShellPowerShell), "Local shell"),
                    (WizardProtocol::Wsl, Some(PixelIcon::ShellWsl), "WSL"),
                ];
                if let Some(k) = segmented(ui, atlas, &kinds, ed.wizard_proto, theme) {
                    ed.wizard_proto = k;
                    ed.error = None;
                }
                ui.add_space(14.0);
                style_modal_scrollbars(ui, theme);
                egui::ScrollArea::vertical()
                    .id_salt("ams_session_editor_scroll")
                    .max_height(form_h)
                    .min_scrolled_height(form_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(GAP, 5.0);
                        // Text boxes grow to this; without it they are as tall as the menus beside them.
                        ui.spacing_mut().interact_size.y = 0.0;
                        match ed.wizard_proto {
                            WizardProtocol::Ssh => ssh_fields(ui, atlas, ed, theme),
                            WizardProtocol::LocalShell => {
                                form_label(ui, "Shell", theme);
                                let options = [
                                    ("powershell", None, "PowerShell"),
                                    ("pwsh", None, "PowerShell 7"),
                                    ("cmd", None, "Command Prompt"),
                                    ("bash", None, "Git Bash"),
                                ];
                                if let Some(s) = segmented(ui, atlas, &options, ed.shell.as_str(), theme) {
                                    ed.shell = s.to_string();
                                }
                                ui.add_space(7.0);
                                start_dir_field(ui, atlas, ed, theme);
                            }
                            WizardProtocol::Wsl => {
                                form_label(ui, "Distribution", theme);
                                distro_field(ui, ed, shells, theme);
                                ui.add_space(7.0);
                                start_dir_field(ui, atlas, ed, theme);
                            }
                        }
                        ui.add_space(7.0);
                        name_and_folder(ui, ed, &lists.folders, theme);
                        ui.add_space(9.0);
                        more_options(ui, ed, &lists.jump_hosts, theme);
                    });
                // Outside the scrolling form, so they are never out of view.
                let test = if is_ssh { ed.test_result.as_ref() } else { None };
                if let Some(err) = ed.error.as_ref().or(test.filter(|t| !t.0).map(|t| &t.1)) {
                    ui.add_space(12.0);
                    editor_error_banner(ui, err, theme);
                } else if let Some((true, m)) = test {
                    ui.add_space(12.0);
                    ui.label(RichText::new(format!("✓ {m}")).size(12.0).color(theme.status_ok));
                }
            });

            egui::Frame::new()
                .fill(theme.bg_panel)
                .inner_margin(egui::Margin::symmetric(22, 12))
                .corner_radius(CornerRadius { nw: 0, ne: 0, sw: 16, se: 16 })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.horizontal(|ui| {
                        if is_ssh {
                            if ed.testing {
                                ui.spinner();
                                ui.label(RichText::new("Testing…").size(12.5).color(theme.fg_muted));
                            } else if quiet_button(ui, "Test connection", theme) {
                                ed.split_host();
                                ed.error = None;
                                actions.push(AppAction::TestSessionConnection);
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let connect = if is_ssh { "Save & Connect" } else { "Save & Open" };
                            for (label, primary, and_connect) in [(connect, true, true), ("Save", false, false)] {
                                if editor_button(ui, label, primary, theme) {
                                    ed.split_host();
                                    actions.push(AppAction::SaveSessionEditor { and_connect });
                                }
                            }
                            close_clicked |= editor_button(ui, "Cancel", false, theme);
                        });
                    });
                });
        });

    if close_clicked {
        actions.push(AppAction::CloseSessionEditor);
    }
}

fn ssh_fields(ui: &mut Ui, atlas: &PixelIconAtlas, ed: &mut SessionEditorState, theme: &AppTheme) {
    let (user_w, port_w) = (134.0, 68.0);
    let host_w = ui.available_width() - user_w - port_w - GAP * 2.0;
    ui.horizontal_top(|ui| {
        column(ui, host_w, |ui| {
            let resp = field(ui, "Host", &mut ed.host, "server.example.com or user@host:port", false, theme);
            if std::mem::take(&mut ed.focus_host) {
                resp.request_focus();
            }
            if resp.lost_focus() {
                ed.split_host();
            }
        });
        column(ui, user_w, |ui| field(ui, "Username", &mut ed.username, "root", false, theme));
        column(ui, port_w, |ui| field(ui, "Port", &mut ed.port_str, "22", false, theme));
    });
    ui.add_space(7.0);

    form_label(ui, "Sign in with", theme);
    // Agent sign-in isn't implemented: it tries the same things as Auto.
    let shown = if ed.auth_method == AuthMethod::Agent { AuthMethod::Auto } else { ed.auth_method };
    let methods = [
        (AuthMethod::Auto, None, "Automatic"),
        (AuthMethod::Password, None, "Password"),
        (AuthMethod::KeyFile, None, "Private key"),
    ];
    if let Some(m) = segmented(ui, atlas, &methods, shown, theme) {
        ed.auth_method = m;
        ed.key_in_use = !ed.key_path.trim().is_empty();
    }
    ui.add_space(3.0);
    let key_only = shown == AuthMethod::KeyFile;
    // A key chosen earlier is tried by every method, so it can't be hidden.
    if key_only || ed.key_in_use {
        form_label(ui, if key_only { "Key file" } else { "Key file (optional)" }, theme);
        key_field(ui, ed, theme);
        ui.add_space(3.0);
    }
    let (label, hint) = match shown {
        AuthMethod::KeyFile => ("Passphrase", "Only if the key has one"),
        AuthMethod::Password => ("Password", "Kept in Windows Credential Manager"),
        _ => ("Password (optional)", "Leave empty to use the keys in ~/.ssh"),
    };
    field(ui, label, &mut ed.password, hint, true, theme);
}

fn key_field(ui: &mut Ui, ed: &mut SessionEditorState, theme: &AppTheme) {
    let found = ed.discovered_ssh_keys.get_or_insert_with(crate::modals::discover_ssh_keys);
    let key_path = &mut ed.key_path;
    input_with_menu(ui, key_path, "~/.ssh/id_ed25519", "Choose a key", theme, |ui, key_path| {
        if !found.is_empty() {
            menu::section(ui, "In ~/.ssh", theme);
            for (name, full) in found.iter() {
                if menu::check(ui, name, key_path.trim() == full, theme) {
                    *key_path = full.clone();
                }
            }
            menu::divider(ui, theme);
        }
        if menu::item(ui, "Browse…", None, theme)
            && let Some(path) = rfd::FileDialog::new().pick_file()
        {
            *key_path = path.to_string_lossy().into_owned();
        }
    });
}

fn start_dir_field(ui: &mut Ui, atlas: &PixelIconAtlas, ed: &mut SessionEditorState, theme: &AppTheme) {
    if ed.wizard_proto == WizardProtocol::Wsl {
        field(ui, "Start in", &mut ed.cwd, "Home folder", false, theme);
        return;
    }
    form_label(ui, "Start in", theme);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (w, h) = (ui.available_width(), input_height(ui));
        input(ui, &mut ed.cwd, "Home folder", false, w - h - 6.0, theme);
        let browse = square_button(ui, h, "Browse…", theme, |p, r, ink| {
            atlas.paint_colored(p, PixelIcon::FolderOpen, Rect::from_center_size(r.center(), Vec2::splat(14.0)), ink);
        });
        if browse.clicked()
            && let Some(path) = rfd::FileDialog::new().pick_folder()
        {
            ed.cwd = path.to_string_lossy().into_owned();
        }
    });
}

fn distro_field(ui: &mut Ui, ed: &mut SessionEditorState, shells: &[DetectedShell], theme: &AppTheme) {
    let distros: Vec<&String> = shells
        .iter()
        .filter_map(|s| match &s.shell_type {
            ShellType::Wsl(d) => Some(d),
            _ => None,
        })
        .collect();
    let w = ui.available_width();
    if distros.is_empty() {
        input(ui, &mut ed.wsl_distro, "default or Ubuntu", false, w, theme);
        return;
    }
    let is_default = matches!(ed.wsl_distro.trim(), "" | "default");
    let shown = if is_default { "Default distribution" } else { ed.wsl_distro.as_str() };
    let resp = dropdown(ui, shown, false, w, theme);
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(w - 16.0);
        let mut picked = None;
        if menu::check(ui, "Default distribution", is_default, theme) {
            picked = Some("default".to_string());
        }
        for d in distros {
            if menu::check(ui, d, ed.wsl_distro == *d, theme) {
                picked = Some(d.clone());
            }
        }
        if let Some(d) = picked {
            ed.wsl_distro = d;
        }
    });
}

fn name_and_folder(ui: &mut Ui, ed: &mut SessionEditorState, folders: &[String], theme: &AppTheme) {
    let half = ((ui.available_width() - GAP) * 0.5).floor();
    // What saving without a name will call it.
    let hint = match ed.wizard_proto {
        WizardProtocol::Ssh if !ed.host.trim().is_empty() && !ed.host.contains('@') => format!("{}@{}", ed.username.trim(), ed.host.trim()),
        _ => "Optional".to_string(),
    };
    ui.horizontal_top(|ui| {
        column(ui, half, |ui| {
            form_label(ui, "Name", theme);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let h = input_height(ui);
                input(ui, &mut ed.name, &hint, false, half - h - 6.0, theme);
                color_button(ui, &mut ed.color, h, theme);
            });
        });
        column(ui, half, |ui| {
            form_label(ui, "Folder", theme);
            folder_field(ui, ed, folders, half, theme);
        });
    });
}

fn folder_field(ui: &mut Ui, ed: &mut SessionEditorState, folders: &[String], w: f32, theme: &AppTheme) {
    if ed.new_folder {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let h = input_height(ui);
            let resp = input(ui, &mut ed.folder, "New folder name", false, w - h - 6.0, theme);
            if std::mem::take(&mut ed.focus_folder) {
                resp.request_focus();
            }
            if square_button(ui, h, "Choose an existing folder", theme, |p, r, ink| {
                let st = Stroke::new(1.4, ink);
                p.line_segment([r.center() - Vec2::splat(3.5), r.center() + Vec2::splat(3.5)], st);
                p.line_segment([r.center() + Vec2::new(-3.5, 3.5), r.center() + Vec2::new(3.5, -3.5)], st);
            })
            .clicked()
            {
                ed.new_folder = false;
                ed.folder.clear();
            }
        });
        return;
    }
    let current = ed.folder.trim().to_string();
    let shown = if current.is_empty() { "No folder" } else { current.as_str() };
    let resp = dropdown(ui, shown, current.is_empty(), w, theme);
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(w - 16.0);
        if menu::check(ui, "No folder", current.is_empty(), theme) {
            ed.folder.clear();
        }
        egui::ScrollArea::vertical().max_height(menu::ROW_H * 8.0).show(ui, |ui| {
            for f in folders {
                if menu::check(ui, f, *f == current, theme) {
                    ed.folder = f.clone();
                }
            }
        });
        menu::divider(ui, theme);
        if menu::item(ui, "New folder…", None, theme) {
            ed.folder.clear();
            ed.new_folder = true;
            ed.focus_folder = true;
        }
    });
}

/// The session's color label; the menu has the palette.
fn color_button(ui: &mut Ui, color: &mut u8, side: f32, theme: &AppTheme) {
    let dot = |p: &egui::Painter, at: Pos2, c: u8| match session_color(c) {
        Some(col) => {
            p.circle_filled(at, 6.0, col);
        }
        None => {
            p.circle_stroke(at, 5.5, Stroke::new(1.2, theme.fg_muted));
        }
    };
    let tip = format!("Color label: {}", session_color_name(*color));
    let resp = square_button(ui, side, &tip, theme, |p, r, _| dot(p, r.center(), *color));
    egui::Popup::menu(&resp).show(|ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for c in 0u8..=6 {
                let (r, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                if resp.hovered() || *color == c {
                    ui.painter().rect_filled(r, CornerRadius::same(6), theme.bg_hover);
                }
                dot(ui.painter(), r.center(), c);
                if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(session_color_name(c)).clicked() {
                    *color = c;
                }
            }
        });
    });
}

fn more_options(ui: &mut Ui, ed: &mut SessionEditorState, jump_hosts: &[String], theme: &AppTheme) {
    let summary = if ed.show_more { String::new() } else { ed.more_summary() };
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click());
    let ink = if resp.hovered() || resp.has_focus() { theme.fg_primary } else { theme.fg_muted };
    let p = ui.painter_at(rect);
    let c = Pos2::new(rect.left() + 5.0, rect.center().y);
    chevron(&p, c, ed.show_more, ink);
    let label = p.text(Pos2::new(rect.left() + 17.0, c.y), Align2::LEFT_CENTER, "More options", FontId::proportional(12.5), ink);
    if !summary.is_empty() {
        let galley = elided(ui, &summary, 11.5, theme.fg_muted, rect.right() - label.right() - 12.0);
        p.galley(Pos2::new(label.right() + 12.0, c.y - galley.size().y * 0.5), galley, theme.fg_muted);
    }
    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        ed.show_more = !ed.show_more;
    }
    if !ed.show_more {
        return;
    }
    ui.add_space(3.0);
    if ed.wizard_proto != WizardProtocol::Ssh {
        field(ui, "Run on start", &mut ed.startup_command, "Optional command", false, theme);
        return;
    }
    field(ui, "Run after connecting", &mut ed.startup_command, "Optional command", false, theme);
    ui.add_space(7.0);
    form_label(ui, "Connect through (jump host)", theme);
    input_with_menu(ui, &mut ed.jump_host, "Direct, or user@bastion:22", "Choose a saved session", theme, |ui, jump| {
        if menu::check(ui, "Direct", jump.trim().is_empty(), theme) {
            jump.clear();
        }
        egui::ScrollArea::vertical().max_height(menu::ROW_H * 8.0).show(ui, |ui| {
            for name in jump_hosts {
                if menu::check(ui, name, jump.trim().eq_ignore_ascii_case(name), theme) {
                    *jump = name.clone();
                }
            }
        });
    });
    ui.add_space(4.0);
    let desc = "Lets this server sign in to others with the keys in your SSH agent.";
    if let Some(v) = settings_toggle_row(ui, "Forward SSH agent", Some(desc), ed.agent_forwarding, theme) {
        ed.agent_forwarding = v;
    }
    let desc = "Shows the server's windows here. Trusted hosts only: they can reach your display. Needs an X server.";
    if let Some(v) = settings_toggle_row(ui, "Forward X11 applications", Some(desc), ed.x11_forwarding, theme) {
        ed.x11_forwarding = v;
    }
}

fn column<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(Vec2::new(w, 0.0), egui::Layout::top_down(Align::Min), |ui| {
        ui.set_width(w);
        add(ui)
    })
    .inner
}

fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, password: bool, theme: &AppTheme) -> Response {
    form_label(ui, label, theme);
    let w = ui.available_width();
    input(ui, value, hint, password, w, theme)
}

/// A text box that shows when it has the focus.
fn input(ui: &mut Ui, value: &mut String, hint: &str, password: bool, w: f32, theme: &AppTheme) -> Response {
    let resp = styled_input_sized(ui, value, hint, password, w, theme);
    if resp.has_focus() {
        let r = Rect::from_center_size(resp.rect.center(), Vec2::new(w, resp.rect.height() + 12.0));
        ui.painter().rect_stroke(r, CornerRadius::same(9), Stroke::new(1.0, theme.accent), StrokeKind::Inside);
    }
    resp
}

/// Height of `input`: a line of text, its margins and the border.
fn input_height(ui: &Ui) -> f32 {
    ui.ctx().fonts_mut(|f| f.row_height(&FontId::proportional(13.0))) + 12.0
}

/// A text box with a button that offers values for it.
fn input_with_menu(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    tip: &str,
    theme: &AppTheme,
    items: impl FnOnce(&mut Ui, &mut String),
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (w, h) = (ui.available_width(), input_height(ui));
        input(ui, value, hint, false, w - h - 6.0, theme);
        let resp = square_button(ui, h, tip, theme, |p, r, ink| chevron(p, r.center(), true, ink));
        egui::Popup::menu(&resp).align(egui::RectAlign::BOTTOM_END).show(|ui| {
            ui.set_min_width(200.0);
            items(ui, value);
        });
    });
}

fn square_button(
    ui: &mut Ui,
    side: f32,
    tip: &str,
    theme: &AppTheme,
    paint: impl FnOnce(&egui::Painter, Rect, Color32),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
    let ink = control_box(ui, rect, &resp, theme);
    paint(ui.painter(), rect, ink);
    resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
}

/// The value of a menu, looking like the text boxes next to it.
fn dropdown(ui: &mut Ui, text: &str, muted: bool, w: f32, theme: &AppTheme) -> Response {
    let h = input_height(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let ink = control_box(ui, rect, &resp, theme);
    let galley = elided(ui, text, 13.0, if muted { theme.fg_muted } else { theme.fg_primary }, w - 40.0);
    let p = ui.painter();
    p.galley(Pos2::new(rect.left() + 12.0, (rect.center().y - galley.size().y * 0.5).round()), galley, theme.fg_primary);
    chevron(p, Pos2::new(rect.right() - 16.0, rect.center().y), true, ink);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Background and border of a control; returns the ink for what goes inside.
fn control_box(ui: &Ui, rect: Rect, resp: &Response, theme: &AppTheme) -> Color32 {
    let lit = resp.has_focus() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(resp));
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(9), if resp.hovered() { theme.bg_hover } else { theme.bg_panel });
    let border = if lit { theme.accent } else { theme.border };
    p.rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, border), StrokeKind::Inside);
    if lit || resp.hovered() { theme.fg_primary } else { theme.fg_muted }
}

fn elided(ui: &Ui, text: &str, size: f32, color: Color32, max_w: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(0.0));
    ui.ctx().fonts_mut(|f| f.layout_job(job))
}

fn chevron(p: &egui::Painter, c: Pos2, down: bool, ink: Color32) {
    let pts = if down { [(-3.5, -1.5), (0.0, 2.0), (3.5, -1.5)] } else { [(-1.5, -3.5), (2.0, 0.0), (-1.5, 3.5)] };
    p.line(pts.iter().map(|&(x, y)| c + Vec2::new(x, y)).collect(), Stroke::new(1.4, ink));
}

/// One row to pick one of a few options; returns the one clicked.
fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    options: &[(T, Option<PixelIcon>, &str)],
    current: T,
    theme: &AppTheme,
) -> Option<T> {
    let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
    let radius = CornerRadius::same(9);
    ui.painter().rect_filled(bar, radius, theme.bg_panel);
    ui.painter().rect_stroke(bar, radius, Stroke::new(1.0, theme.border), StrokeKind::Inside);
    let inner = bar.shrink(3.0);
    let w = inner.width() / options.len() as f32;
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let mut picked = None;
    for (i, &(value, icon, label)) in options.iter().enumerate() {
        let rect = Rect::from_min_size(inner.min + Vec2::new(w * i as f32, 0.0), Vec2::new(w, inner.height()));
        let resp = ui.interact(rect, id.with(i), Sense::click());
        let on = value == current;
        let p = ui.painter();
        if on {
            p.rect_filled(rect, CornerRadius::same(7), theme.accent.gamma_multiply(0.16));
        }
        if on || resp.has_focus() {
            let edge = theme.accent.gamma_multiply(if resp.has_focus() { 1.0 } else { 0.6 });
            p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0, edge), StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(7), theme.bg_hover);
        }
        let ink = if on || resp.hovered() { theme.fg_primary } else { theme.fg_muted };
        let galley = p.layout_no_wrap(label.to_string(), FontId::proportional(12.5), ink);
        let icon_w = if icon.is_some() { 21.0 } else { 0.0 };
        let x = (rect.center().x - (galley.size().x + icon_w) * 0.5).round();
        if let Some(icon) = icon {
            let at = Rect::from_center_size(Pos2::new(x + 7.0, rect.center().y), Vec2::splat(14.0));
            atlas.paint_colored(p, icon, at, if on { theme.accent } else { ink });
        }
        p.galley(Pos2::new(x + icon_w, (rect.center().y - galley.size().y * 0.5).round()), galley, ink);
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
            picked = Some(value);
        }
    }
    picked
}

/// A secondary action that reads as text until it is pointed at.
fn quiet_button(ui: &mut Ui, label: &str, theme: &AppTheme) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.5), theme.accent);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 16.0, 32.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(rect, CornerRadius::same(9), theme.accent.gamma_multiply(0.12));
    }
    p.galley((rect.center() - galley.size() * 0.5).round(), galley, theme.accent);
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dialog {
        ctx: Context,
        atlas: PixelIconAtlas,
        ed: Option<SessionEditorState>,
        size: Vec2,
        lists: SessionEditorLists,
        actions: Vec<AppAction>,
    }

    impl Dialog {
        fn new(ed: SessionEditorState, size: Vec2) -> Self {
            let ctx = Context::default();
            let mut atlas = PixelIconAtlas::default();
            atlas.ensure_loaded(&ctx);
            let lists = SessionEditorLists { folders: vec!["Production".into(), "Test".into()], jump_hosts: vec!["bastion".into()] };
            let mut d = Self { ctx, atlas, ed: Some(ed), size, lists, actions: Vec::new() };
            for _ in 0..3 {
                d.frame(Vec::new());
            }
            d
        }

        /// Runs a frame and returns the texts it painted.
        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), events, ..Default::default() };
            let theme = AppTheme::moba_graphite();
            let mut out = self.ctx.clone().run_ui(input, |ui| {
                render_session_editor_modal(ui.ctx(), &self.atlas, &mut self.ed, &[], &self.lists, &theme, &mut self.actions);
            });
            out.textures_delta.clear();
            let mut texts = Vec::new();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    texts.push((t.galley.job.text.clone(), t.visual_bounding_rect().intersect(s.clip_rect)));
                }
            }
            texts
        }

        fn shows(&mut self, text: &str) -> bool {
            self.frame(Vec::new()).iter().any(|(t, r)| t == text && r.is_positive())
        }

        fn click(&mut self, text: &str) {
            let texts = self.frame(Vec::new());
            let at = texts.iter().rev().find(|(t, _)| t == text).unwrap_or_else(|| panic!("no {text:?} in {texts:?}")).1.center();
            self.frame(vec![egui::Event::PointerMoved(at)]);
            for pressed in [true, false] {
                self.frame(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
            self.frame(Vec::new());
        }

        fn key(&mut self, key: egui::Key) {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        }

        fn ed(&self) -> &SessionEditorState {
            self.ed.as_ref().unwrap()
        }
    }

    const SCREEN: Vec2 = Vec2::new(1200.0, 860.0);

    #[test]
    fn folders_are_chosen_from_the_ones_there_are() {
        let mut d = Dialog::new(SessionEditorState::new_ssh(), SCREEN);
        d.click("No folder");
        d.click("Production");
        assert_eq!(d.ed().folder, "Production");

        // Escape closes the menu, not the dialog.
        d.click("Production");
        assert!(d.shows("Test"));
        d.key(egui::Key::Escape);
        assert!(!d.shows("Test"));
        assert!(d.actions.is_empty());

        d.click("Production");
        d.click("New folder…");
        d.frame(vec![egui::Event::Text("Lab".into())]);
        assert_eq!(d.ed().folder, "Lab");
        d.key(egui::Key::Escape);
        assert!(matches!(d.actions[..], [AppAction::CloseSessionEditor]));
    }

    #[test]
    fn only_the_fields_that_apply_are_shown() {
        let mut d = Dialog::new(SessionEditorState::new_ssh(), SCREEN);
        assert!(d.shows("Password (optional)") && !d.shows("Key file (optional)") && !d.shows("Forward SSH agent"));
        d.click("Private key");
        assert!(d.shows("Key file") && d.shows("Passphrase") && !d.shows("Password (optional)"));
        d.click("More options");
        assert!(d.shows("Forward SSH agent"));
        d.click("Local shell");
        assert!(d.shows("Git Bash") && d.shows("Save & Open") && !d.shows("Host") && !d.shows("Forward SSH agent"));

        // A key chosen before is used by every method, so it stays in view.
        let mut ed = SessionEditorState::new_ssh();
        (ed.key_path, ed.key_in_use) = ("~/.ssh/id_rsa".into(), true);
        ed.jump_host = "bastion".into();
        let mut d = Dialog::new(ed, SCREEN);
        assert!(d.shows("Key file (optional)") && d.shows("through bastion"));
    }

    #[test]
    fn a_new_session_starts_on_the_host_and_enter_connects() {
        let mut d = Dialog::new(SessionEditorState::new_ssh(), SCREEN);
        d.frame(vec![egui::Event::Text("deploy@web-01:2222".into())]);
        d.key(egui::Key::Enter);
        assert!(matches!(d.actions[..], [AppAction::SaveSessionEditor { and_connect: true }]));
        assert_eq!((d.ed().host.as_str(), d.ed().username.as_str(), d.ed().port_str.as_str()), ("web-01", "deploy", "2222"));
    }

    #[test]
    fn the_buttons_fit_in_a_small_window() {
        let mut ed = SessionEditorState::new_ssh();
        ed.show_more = true;
        ed.auth_method = AuthMethod::KeyFile;
        ed.error = Some("Username is required".into());
        let mut d = Dialog::new(ed, Vec2::new(900.0, 520.0));
        let texts = d.frame(Vec::new());
        for t in ["Save & Connect", "Username is required"] {
            let r = texts.iter().find(|(x, _)| x == t).unwrap().1;
            assert!(r.is_positive() && r.bottom() < 520.0, "{t}: {r:?}");
        }
    }
}
