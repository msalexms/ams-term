use std::collections::BTreeMap;
use std::sync::Arc;

use ams_core::{
    AgentPermissionMode, DetectedShell, SavedProtocol, SavedSession, SavedSnippet, SessionKind,
    SessionManager, SessionStatus, SessionSummary, ShellType,
};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::actions::{AppAction, SftpBrowserState, SidebarTab};
use crate::home::icon_for_shell_type;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas, icon_button};
use crate::split_pane::SplitDir;
use crate::theme::AppTheme;

const TREE_ROW_HEIGHT: f32 = 32.0;
const COMPACT_ROW_HEIGHT: f32 = 30.0;
const ROW_TRIGGER_SIZE: f32 = 20.0;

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
    sftp_editing_path: bool,
    sftp_focus_path: bool,
    selected_snippet_cat: String,
    ai_config_tab: usize,
}

impl SidebarState {
    pub fn is_sftp_editing_path(&self) -> bool {
        self.sftp_editing_path
    }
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
    let (header_icon, header_title, header_subtitle) = match state.active_tab {
        SidebarTab::Sessions => (PixelIcon::SshServer, "Sessions", "Local shells & SSH hosts"),
        SidebarTab::Sftp => (PixelIcon::Sftp, "Files", "Remote SFTP browser"),
        SidebarTab::Snippets => (PixelIcon::Snippets, "Snippets", "Saved commands & macros"),
        SidebarTab::Tunnels => (PixelIcon::Tunnel, "Tunnels", "SSH port forwarding"),
        SidebarTab::AiHub => (PixelIcon::AiRobot, "AI Hub", "MCP server & agent activity"),
    };

    ui.horizontal(|ui| {
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
        atlas.paint_colored(ui.painter(), header_icon, icon_rect, theme.accent);
        ui.add_space(2.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(
                RichText::new(header_title)
                    .size(15.0)
                    .color(theme.fg_primary),
            );
            ui.label(
                RichText::new(header_subtitle)
                    .size(10.5)
                    .color(theme.fg_muted),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(
                ui,
                atlas,
                PixelIcon::SidebarDock,
                13.0,
                "Collapse sidebar (Ctrl+B)",
            )
            .clicked()
            {
                actions.push(AppAction::ToggleSidebar);
            }
        });
    });
    ui.add_space(10.0);

    match state.active_tab {
        SidebarTab::Sessions => {
            render_sessions_tab(
                ui,
                atlas,
                state,
                manager,
                shells,
                active_session_id,
                theme,
                actions,
            );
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
            render_ai_hub_tab(ui, atlas, state, manager, agent_port, theme, actions);
        }
    }
}

/// Files island: the SFTP browser as its own screen next to the terminal.
pub fn render_sftp_island(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    active_session_id: Option<&str>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.horizontal(|ui| {
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
        atlas.paint_colored(ui.painter(), PixelIcon::Sftp, icon_rect, theme.fg_muted);
        ui.add_space(2.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new("Files").size(15.0).color(theme.fg_primary));
            ui.label(
                RichText::new("Remote SFTP browser")
                    .size(10.5)
                    .color(theme.fg_muted),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, atlas, PixelIcon::Close, 12.0, "Close files").clicked() {
                actions.push(AppAction::ToggleSftpPanel);
            }
        });
    });
    ui.add_space(10.0);
    render_sftp_tab(ui, atlas, state, manager, active_session_id, theme, actions);
}

/// A two-line menu entry: what it does, then what to expect.
fn menu_row(ui: &mut Ui, title: &str, desc: &str, theme: &AppTheme) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(270.0), 44.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(8), theme.bg_hover);
    }
    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.top() + 15.0),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::proportional(12.5),
        theme.fg_primary,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.top() + 32.0),
        egui::Align2::LEFT_CENTER,
        desc,
        FontId::proportional(10.5),
        theme.fg_muted,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Icon and colour for a remote file, by what it is: code, config, scripts, logs, archives,
/// images, binaries… Colours are tuned separately for dark and light themes.
fn file_style(name: &str, is_dir: bool, theme: &AppTheme) -> (PixelIcon, Color32) {
    let icon = PixelIconAtlas::file_icon_for_name(name, is_dir);
    let d = theme.is_dark_ui;
    let pick = |dark: (u8, u8, u8), light: (u8, u8, u8)| {
        let c = if d { dark } else { light };
        Color32::from_rgb(c.0, c.1, c.2)
    };
    if is_dir {
        return (icon, pick((0xE6, 0xB4, 0x50), (0xB0, 0x78, 0x00)));
    }
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map_or("", |(_, e)| e);
    let tint = match ext {
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "psm1" | "bat" | "cmd" => pick((0x98, 0xC3, 0x79), (0x2E, 0x7D, 0x32)),
        "json" | "jsonc" | "yaml" | "yml" | "toml" | "xml" | "ini" | "cfg" | "conf" | "env" | "properties" => {
            pick((0xD1, 0x9A, 0x66), (0xA3, 0x51, 0x0F))
        }
        "log" | "out" | "err" | "trace" | "history" => pick((0x56, 0xB6, 0xC2), (0x0E, 0x74, 0x90)),
        "zip" | "tar" | "gz" | "gzip" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "zst" | "lz4" | "jar" | "whl" | "deb" | "rpm" => {
            pick((0xC6, 0x78, 0xDD), (0x7E, 0x3F, 0xA8))
        }
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "bmp" | "ico" | "mp4" | "mkv" | "avi" | "mp3" | "wav" | "flac" => {
            pick((0xE0, 0x6C, 0x9F), (0xB0, 0x30, 0x6B))
        }
        "bin" | "exe" | "dll" | "so" | "dylib" | "o" | "a" | "class" | "pyc" | "wasm" | "dat" | "iso" | "img" => {
            pick((0xE0, 0x6C, 0x75), (0xB3, 0x26, 0x1E))
        }
        _ if icon == PixelIcon::FileCode => pick((0x61, 0xAF, 0xEF), (0x1F, 0x6F, 0xB5)),
        _ if lower.ends_with("_history") || lower.contains("history") || lower.contains(".log") => {
            pick((0x56, 0xB6, 0xC2), (0x0E, 0x74, 0x90))
        }
        _ => theme.fg_muted,
    };
    // Logs that rotated (`app.log.1`, `.log-2024…`) and shell histories read as logs too.
    let icon = if tint == pick((0x56, 0xB6, 0xC2), (0x0E, 0x74, 0x90)) { PixelIcon::FileText } else { icon };
    (icon, tint)
}

fn paint_text_left(
    painter: &egui::Painter,
    x: f32,
    center_y: f32,
    max_width: f32,
    text: &str,
    font: FontId,
    color: Color32,
) -> f32 {
    if text.is_empty() || max_width <= 2.0 {
        return 0.0;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width.max(1.0));
    let galley = painter.layout_job(job);
    let width = galley.size().x;
    painter.galley(
        Pos2::new(x, (center_y - galley.size().y * 0.5).round()),
        galley,
        color,
    );
    width
}

fn paint_text_right(
    painter: &egui::Painter,
    right: f32,
    center_y: f32,
    max_width: f32,
    text: &str,
    font: FontId,
    color: Color32,
) {
    if text.is_empty() || max_width <= 2.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width.max(1.0));
    let galley = painter.layout_job(job);
    painter.galley(
        Pos2::new(
            (right - galley.size().x).round(),
            (center_y - galley.size().y * 0.5).round(),
        ),
        galley,
        color,
    );
}

fn section_title(ui: &mut Ui, title: &str, count: Option<usize>, theme: &AppTheme) {
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(
            RichText::new(title.to_uppercase())
                .size(10.0)
                .color(theme.fg_muted),
        );
        if let Some(c) = count {
            ui.label(
                RichText::new(format!("{c}"))
                    .size(10.0)
                    .color(theme.fg_muted.gamma_multiply(0.65)),
            );
        }
    });
    ui.add_space(2.0);
}

fn paint_compact_trigger(
    ui: &Ui,
    atlas: &PixelIconAtlas,
    rect: Rect,
    icon: PixelIcon,
    icon_size: f32,
    hovered: bool,
    theme: &AppTheme,
) {
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, CornerRadius::same(7), theme.bg_surface);
        painter.rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(1.0, theme.border),
            StrokeKind::Inside,
        );
    }
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
    if hovered {
        atlas.paint_colored(painter, icon, icon_rect, theme.fg_primary);
    } else {
        atlas.paint(painter, icon, icon_rect, Color32::WHITE);
    }
}

fn pill_button(ui: &mut Ui, label: &str, selected: bool, theme: &AppTheme) -> bool {
    let font = FontId::proportional(10.0);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), theme.fg_primary)
        .size()
        .x;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(text_w + 14.0, 20.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = response.hovered();
    let painter = ui.painter();
    let (fill, stroke_color, text_color) = if selected {
        (theme.bg_surface, theme.accent, theme.fg_primary)
    } else if hovered {
        (theme.bg_hover, theme.accent, theme.fg_primary)
    } else {
        (Color32::TRANSPARENT, theme.border, theme.fg_muted)
    };
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(7), fill);
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0, stroke_color),
        StrokeKind::Inside,
    );
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, text_color);
    response.clicked()
}

fn compact_copy_button(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    label: &str,
    theme: &AppTheme,
) -> bool {
    let font = FontId::proportional(10.0);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), theme.fg_primary)
        .size()
        .x;
    let icon_size = 10.0;
    let width = 7.0 + icon_size + 3.0 + text_w + 7.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 20.0), Sense::click());
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Copy to clipboard");
    let hovered = response.hovered();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(7),
        if hovered {
            theme.bg_hover
        } else {
            theme.bg_surface
        },
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0, if hovered { theme.accent } else { theme.border }),
        StrokeKind::Inside,
    );
    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 7.0, rect.center().y - icon_size * 0.5),
        Vec2::splat(icon_size),
    );
    atlas.paint(painter, PixelIcon::Copy, icon_rect, Color32::WHITE);
    painter.text(
        Pos2::new(icon_rect.right() + 3.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        if hovered {
            theme.fg_primary
        } else {
            theme.fg_muted
        },
    );
    response.clicked()
}

fn snippet_category(sn: &SavedSnippet) -> String {
    let category = sn.category.trim();
    if category.is_empty() {
        "General".to_string()
    } else {
        category.to_string()
    }
}

fn path_crumbs(path: &str) -> Vec<(String, String)> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed == "." {
        return vec![(".".to_string(), ".".to_string())];
    }
    if trimmed == ".." {
        return vec![("..".to_string(), "..".to_string())];
    }
    if let Some(rest) = trimmed.strip_prefix('/') {
        let mut crumbs = vec![("/".to_string(), "/".to_string())];
        let mut acc = String::new();
        for part in rest.split('/').filter(|p| !p.is_empty()) {
            acc.push('/');
            acc.push_str(part);
            crumbs.push((part.to_string(), acc.clone()));
        }
        return crumbs;
    }
    let mut crumbs = Vec::new();
    let mut acc = String::new();
    for part in trimmed.split('/').filter(|p| !p.is_empty()) {
        if acc.is_empty() {
            acc = part.to_string();
        } else {
            acc.push('/');
            acc.push_str(part);
        }
        crumbs.push((part.to_string(), acc.clone()));
    }
    if crumbs.is_empty() {
        crumbs.push((trimmed.to_string(), trimmed.to_string()));
    }
    crumbs
}

#[allow(clippy::too_many_arguments)]
fn render_breadcrumbs(
    ui: &mut Ui,
    content_rect: Rect,
    path: &str,
    sid: &str,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let crumbs = path_crumbs(path);
    let font = FontId::proportional(11.0);
    let sep_font = FontId::proportional(11.0);
    let height = content_rect.height().max(16.0);
    let max_width = content_rect.width().max(20.0);

    let (sep_w, ellipsis_w, display, widths) = {
        let btn_w = |label: &str| {
            ui.painter()
                .layout_no_wrap(label.to_string(), font.clone(), theme.fg_primary)
                .size()
                .x
                + 10.0
        };
        let sep_w = ui
            .painter()
            .layout_no_wrap("›".to_string(), sep_font.clone(), theme.fg_muted)
            .size()
            .x
            + 6.0;
        let ellipsis_w = ui
            .painter()
            .layout_no_wrap("…".to_string(), font.clone(), theme.fg_muted)
            .size()
            .x
            + 8.0;
        let width_of = |entries: &[(String, Option<String>)]| -> f32 {
            let mut total = 0.0;
            for (i, (label, _)) in entries.iter().enumerate() {
                if i > 0 {
                    total += sep_w;
                }
                total += if label == "…" {
                    ellipsis_w
                } else {
                    btn_w(label)
                };
            }
            total
        };

        let full: Vec<(String, Option<String>)> = crumbs
            .iter()
            .map(|(label, p)| (label.clone(), Some(p.clone())))
            .collect();
        let mut display = Vec::new();
        if width_of(&full) <= max_width {
            display = full;
        } else if crumbs.len() > 1 {
            let root = if crumbs[0].0 == "/" {
                Some((crumbs[0].0.clone(), Some(crumbs[0].1.clone())))
            } else {
                None
            };
            let tail = if root.is_some() {
                &crumbs[1..]
            } else {
                &crumbs[..]
            };
            for k in (0..=tail.len()).rev() {
                let mut candidate: Vec<(String, Option<String>)> = Vec::new();
                if let Some(root_crumb) = &root {
                    candidate.push(root_crumb.clone());
                }
                candidate.push(("…".to_string(), None));
                for (label, p) in &tail[tail.len() - k..] {
                    candidate.push((label.clone(), Some(p.clone())));
                }
                if width_of(&candidate) <= max_width || k == 0 {
                    display = candidate;
                    break;
                }
            }
        } else if let Some((label, p)) = crumbs.first() {
            display.push((label.clone(), Some(p.clone())));
        }
        let widths: Vec<f32> = display
            .iter()
            .map(|(label, target)| {
                if target.is_none() && label == "…" {
                    ellipsis_w
                } else {
                    btn_w(label)
                }
            })
            .collect();
        (sep_w, ellipsis_w, display, widths)
    };
    let _ = ellipsis_w;

    let mut x = content_rect.left();
    for (i, ((label, target), width)) in display.iter().zip(widths.iter()).enumerate() {
        if i > 0 {
            let sep_rect = Rect::from_min_size(
                Pos2::new(x, content_rect.top()),
                Vec2::new(sep_w, height),
            );
            ui.painter().text(
                sep_rect.center(),
                Align2::CENTER_CENTER,
                "›",
                sep_font.clone(),
                theme.fg_muted,
            );
            x += sep_w;
        }
        let rect = Rect::from_min_size(Pos2::new(x, content_rect.top()), Vec2::new(*width, height));
        if let Some(target_path) = target {
            let response = ui
                .interact(
                    rect,
                    ui.scope_id().with(("sftp_crumb", sid, target_path.as_str())),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            let hovered = response.hovered();
            if hovered {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(7), theme.bg_hover);
            }
            let is_current = target_path == path;
            let color = if hovered {
                theme.accent
            } else if is_current {
                theme.fg_primary
            } else {
                theme.fg_muted
            };
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                font.clone(),
                color,
            );
            if response.clicked() {
                actions.push(AppAction::SftpNavigate {
                    session_id: sid.to_string(),
                    path: target_path.clone(),
                });
            }
        } else {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "…",
                font.clone(),
                theme.fg_muted,
            );
        }
        x += width;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_sessions_tab(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    shells: &[DetectedShell],
    active_session_id: Option<&str>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    // Quick SSH connect
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let button_w = 24.0;
        let field_w = (ui.available_width() - button_w - 6.0).max(120.0);
        let text_w = (field_w - 20.0 - 14.0 - 7.0 - 8.0).max(60.0);
        let quick = egui::Frame::new()
            .fill(theme.bg_surface)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(egui::Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.set_min_width(field_w - 20.0);
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    crate::home::paint_prompt_glyph(ui.painter(), icon_rect, theme.accent);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.quick_connect)
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::ZERO)
                            .font(FontId::proportional(12.5))
                            .text_color(theme.fg_primary)
                            .hint_text("Quick SSH · user@host[:22]")
                            .desired_width(text_w),
                    )
                })
                .inner
            })
            .inner;
        let enter_pressed = (quick.lost_focus() || quick.has_focus())
            && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let connect_clicked =
            icon_button(ui, atlas, PixelIcon::QuickConnect, 15.0, "Connect with SSH").clicked();
        if (connect_clicked || enter_pressed) && !state.quick_connect.trim().is_empty() {
            actions.push(AppAction::QuickConnectSsh(
                state.quick_connect.trim().to_string(),
            ));
        }
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let field_w = (ui.available_width() - 24.0 * 2.0 - 6.0 * 2.0).max(110.0);
        let text_w = (field_w - 20.0 - 14.0 - 7.0 - 8.0).max(40.0);
        egui::Frame::new()
            .fill(theme.bg_surface)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(egui::Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.set_min_width(field_w - 20.0);
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    atlas.paint_colored(
                        ui.painter(),
                        PixelIcon::Search,
                        icon_rect,
                        theme.fg_muted,
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut state.filter)
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::ZERO)
                            .font(FontId::proportional(12.5))
                            .text_color(theme.fg_primary)
                            .hint_text("Search sessions…")
                            .desired_width(text_w),
                    )
                });
            });
        if icon_button(ui, atlas, PixelIcon::NewSession, 15.0, "New session").clicked() {
            actions.push(AppAction::OpenSessionEditor(None));
        }
        // One clear entry point for moving sessions in and out.
        let io = icon_button(ui, atlas, PixelIcon::Download, 15.0, "Import / export sessions");
        egui::Popup::menu(&io).show(|ui| {
            ui.set_min_width(270.0);
            if menu_row(ui, "Import sessions from file…", "Load a .json exported from AMS Term", theme) {
                actions.push(AppAction::ImportSessionsFile);
                ui.close();
            }
            if menu_row(ui, "Import from ~/.ssh/config", "Add the hosts of your OpenSSH config", theme) {
                actions.push(AppAction::ImportSshConfig);
                ui.close();
            }
            ui.separator();
            if menu_row(ui, "Export all sessions…", "Save them to a .json (passwords are not included)", theme) {
                actions.push(AppAction::ExportSessionsFile);
                ui.close();
            }
        });
    });

    ui.add_space(10.0);

    let filter = state.filter.trim().to_lowercase();
    let saved = manager.saved_sessions();
    let favorites: Vec<SavedSession> = saved.iter().filter(|s| s.favorite).cloned().collect();
    let sessions = manager.list_sessions();

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;

            // Active sessions (live)
            if !sessions.is_empty() {
                section_title(ui, "Active", Some(sessions.len()), theme);
                for sess in &sessions {
                    let is_active = active_session_id == Some(sess.id.as_str());
                    render_active_session_row(ui, atlas, sess, is_active, theme, actions);
                }
                ui.add_space(10.0);
            }

            // Favorites
            let visible_favorites: Vec<&SavedSession> = favorites
                .iter()
                .filter(|fav| {
                    filter.is_empty()
                        || fav.name.to_lowercase().contains(&filter)
                        || fav.host.to_lowercase().contains(&filter)
                })
                .collect();
            if !visible_favorites.is_empty() {
                section_title(ui, "Pinned", Some(visible_favorites.len()), theme);
                for fav in visible_favorites {
                    render_saved_session_row(ui, atlas, fav, theme, actions);
                }
                ui.add_space(10.0);
            }

            // Local shells
            let visible_shells: Vec<&DetectedShell> = shells
                .iter()
                .filter(|sh| filter.is_empty() || sh.label.to_lowercase().contains(&filter))
                .collect();
            if !visible_shells.is_empty() {
                section_title(ui, "Local shells", None, theme);
                for sh in visible_shells {
                    let (rect, response) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), COMPACT_ROW_HEIGHT),
                        Sense::click(),
                    );
                    let response = response
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(sh.id.as_str());
                    let hovered = response.hovered();
                    if hovered {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(8), theme.bg_hover);
                    }
                    let icon = icon_for_shell_type(&sh.shell_type);
                    let icon_rect = Rect::from_min_size(
                        Pos2::new(rect.left() + 8.0, rect.center().y - 8.0),
                        Vec2::splat(16.0),
                    );
                    atlas.paint(ui.painter(), icon, icon_rect, Color32::WHITE);
                    let text_x = icon_rect.right() + 9.0;
                    paint_text_left(
                        ui.painter(),
                        text_x,
                        rect.center().y,
                        (rect.right() - 8.0 - text_x).max(20.0),
                        &sh.label,
                        FontId::proportional(12.5),
                        if hovered {
                            theme.fg_primary
                        } else {
                            theme.fg_primary.gamma_multiply(0.92)
                        },
                    );
                    if response.clicked() {
                        actions.push(AppAction::OpenLocalShell {
                            shell: sh.id.clone(),
                            title: Some(sh.label.clone()),
                        });
                    }
                }
                ui.add_space(10.0);
            }

            // Saved sessions by folder
            let mut folders: BTreeMap<String, Vec<SavedSession>> = BTreeMap::new();
            for s in saved {
                let hay =
                    format!("{} {} {} {}", s.name, s.host, s.username, s.folder).to_lowercase();
                if !filter.is_empty() && !hay.contains(&filter) {
                    continue;
                }
                let folder_name = if s.folder.trim().is_empty() {
                    "Saved sessions".to_string()
                } else {
                    s.folder.clone()
                };
                folders.entry(folder_name).or_default().push(s);
            }

            if folders.is_empty() {
                ui.add_space(2.0);
                egui::Frame::new()
                    .fill(theme.bg_surface.gamma_multiply(0.55))
                    .stroke(Stroke::new(1.0, theme.border.gamma_multiply(0.8)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(12, 11))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new("No saved SSH sessions yet.")
                                .size(12.0)
                                .color(theme.fg_primary),
                        );
                        ui.label(
                            RichText::new("Create one with + or import ~/.ssh/config.")
                                .size(11.0)
                                .color(theme.fg_muted),
                        );
                    });
            } else {
                for (folder, items) in folders {
                    section_title(ui, &folder, Some(items.len()), theme);
                    for item in items {
                        render_saved_session_row(ui, atlas, &item, theme, actions);
                    }
                    ui.add_space(8.0);
                }
            }
        });
}

fn render_active_session_row(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    sess: &SessionSummary,
    is_active: bool,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), COMPACT_ROW_HEIGHT),
        Sense::click(),
    );
    let row_id = response.id;
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    // `contains_pointer`, not `hovered`: the row's own buttons sit on top and would steal hover,
    // making them vanish as soon as the pointer reaches them.
    let row_hovered = response.contains_pointer();
    let painter = ui.painter();

    let fill = if is_active {
        Color32::from_rgba_unmultiplied(theme.accent.r(), theme.accent.g(), theme.accent.b(), 36)
    } else if row_hovered {
        theme.bg_hover
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(8), fill);
    }
    if is_active {
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(
                    theme.accent.r(),
                    theme.accent.g(),
                    theme.accent.b(),
                    80,
                ),
            ),
            StrokeKind::Inside,
        );
    }

    let dot_color = match sess.status {
        SessionStatus::Connected => theme.status_ok,
        SessionStatus::Connecting => theme.status_warn,
        SessionStatus::Exited(_) | SessionStatus::Error(_) => theme.status_err,
    };
    let dot_center = Pos2::new(rect.left() + 11.0, rect.center().y);
    painter.circle_filled(dot_center, 3.0, dot_color);

    let icon = match &sess.kind {
        SessionKind::Ssh { .. } => PixelIcon::SshServer,
        SessionKind::Local { .. } => icon_for_shell_type(&sess.shell_type),
    };
    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 19.0, rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    if is_active {
        atlas.paint_colored(painter, icon, icon_rect, theme.accent);
    } else {
        atlas.paint(painter, icon, icon_rect, Color32::WHITE);
    }

    let close_rect = Rect::from_center_size(
        Pos2::new(
            rect.right() - 2.0 - ROW_TRIGGER_SIZE * 0.5,
            rect.center().y,
        ),
        Vec2::splat(ROW_TRIGGER_SIZE),
    );
    let close_response = ui
        .interact(close_rect, row_id.with("close"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Close session");
    let close_hovered = close_response.hovered();
    let close_clicked = close_response.clicked();

    let spark_rect = if sess.ai_active_recently {
        Some(Rect::from_min_size(
            Pos2::new(close_rect.left() - 4.0 - 12.0, rect.center().y - 6.0),
            Vec2::splat(12.0),
        ))
    } else {
        None
    };
    let text_right = spark_rect
        .map(|r| r.left() - 4.0)
        .unwrap_or(close_rect.left() - 4.0);
    let active_title =
        crate::app::shorten_windows_title(&sess.title, &sess.shell_type.display_name());
    let text_x = icon_rect.right() + 7.0;
    paint_text_left(
        painter,
        text_x,
        rect.center().y,
        (text_right - text_x).max(20.0),
        &active_title,
        FontId::proportional(12.5),
        theme.fg_primary,
    );
    if let Some(spark) = spark_rect {
        atlas.paint_colored(painter, PixelIcon::AiSpark, spark, theme.accent);
    }
    if row_hovered || close_hovered {
        paint_compact_trigger(
            ui,
            atlas,
            close_rect,
            PixelIcon::Close,
            11.0,
            close_hovered,
            theme,
        );
    }

    if close_clicked {
        actions.push(AppAction::CloseSession(sess.id.clone()));
    } else if response.clicked() {
        actions.push(AppAction::FocusSession(sess.id.clone()));
    }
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

    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), TREE_ROW_HEIGHT),
        Sense::click(),
    );
    let row_id = response.id;
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hover.as_str());
    // `contains_pointer`, not `hovered`: the row's own buttons sit on top and would steal hover,
    // making them vanish as soon as the pointer reaches them.
    let row_hovered = response.contains_pointer();

    if row_hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), theme.bg_hover);
    }

    let trash_rect = Rect::from_center_size(
        Pos2::new(
            rect.right() - 2.0 - ROW_TRIGGER_SIZE * 0.5,
            rect.center().y,
        ),
        Vec2::splat(ROW_TRIGGER_SIZE),
    );
    let edit_rect = Rect::from_center_size(
        Pos2::new(
            trash_rect.left() - 2.0 - ROW_TRIGGER_SIZE * 0.5,
            rect.center().y,
        ),
        Vec2::splat(ROW_TRIGGER_SIZE),
    );
    let star_rect = Rect::from_center_size(
        Pos2::new(
            edit_rect.left() - 2.0 - ROW_TRIGGER_SIZE * 0.5,
            rect.center().y,
        ),
        Vec2::splat(ROW_TRIGGER_SIZE),
    );

    let star_response = ui
        .interact(star_rect, row_id.with("star"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if item.favorite {
            "Unstar Favorite"
        } else {
            "Pin to Favorites"
        });
    let edit_response = ui
        .interact(edit_rect, row_id.with("edit"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Edit Session");
    let trash_response = ui
        .interact(trash_rect, row_id.with("trash"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Delete");
    let star_clicked = star_response.clicked();
    let edit_clicked = edit_response.clicked();
    let trash_clicked = trash_response.clicked();

    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    atlas.paint(ui.painter(), icon, icon_rect, Color32::WHITE);
    let text_x = icon_rect.right() + 9.0;
    let text_max_w = (star_rect.left() - 6.0 - text_x).max(20.0);
    let subtitle = if item.protocol == SavedProtocol::Ssh && !item.host.trim().is_empty() {
        let host = item.host.trim();
        let user = item.username.trim();
        Some(if user.is_empty() {
            host.to_string()
        } else {
            format!("{user}@{host}")
        })
    } else {
        None
    };
    if let Some(subtitle) = subtitle.as_deref().filter(|_| text_max_w >= 84.0) {
        paint_text_left(
            ui.painter(),
            text_x,
            rect.center().y - 5.0,
            text_max_w,
            &item.name,
            FontId::proportional(12.5),
            theme.fg_primary,
        );
        paint_text_left(
            ui.painter(),
            text_x,
            rect.center().y + 6.5,
            text_max_w,
            subtitle,
            FontId::proportional(10.0),
            theme.fg_muted,
        );
    } else {
        paint_text_left(
            ui.painter(),
            text_x,
            rect.center().y,
            text_max_w,
            &item.name,
            FontId::proportional(12.5),
            theme.fg_primary,
        );
    }

    let star_icon = if item.favorite {
        PixelIcon::StarFilled
    } else {
        PixelIcon::StarOutline
    };
    if item.favorite || row_hovered {
        paint_compact_trigger(
            ui,
            atlas,
            star_rect,
            star_icon,
            12.0,
            star_response.hovered(),
            theme,
        );
    }
    if row_hovered {
        paint_compact_trigger(
            ui,
            atlas,
            edit_rect,
            PixelIcon::Edit,
            12.0,
            edit_response.hovered(),
            theme,
        );
        paint_compact_trigger(
            ui,
            atlas,
            trash_rect,
            PixelIcon::Trash,
            12.0,
            trash_response.hovered(),
            theme,
        );
    }

    if star_clicked {
        actions.push(AppAction::ToggleFavorite(item.id.clone()));
    } else if edit_clicked {
        actions.push(AppAction::OpenSessionEditor(Some(item.clone())));
    } else if trash_clicked {
        actions.push(AppAction::RequestDeleteSavedSession(item.id.clone()));
    } else if response.clicked() || response.double_clicked() {
        actions.push(AppAction::LaunchSavedSession(item.id.clone()));
    }

    response.context_menu(|ui| {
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
            actions.push(AppAction::RequestDeleteSavedSession(item.id.clone()));
            ui.close();
        }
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
        state.sftp.home_dir = None;
        state.sftp.last_followed_cwd = None;
        state.sftp.pending_follow_path = None;
        state.sftp.last_follow_at = None;
        state.sftp.entries.clear();
        state.sftp.error = None;
        state.sftp_editing_path = false;
        state.sftp_focus_path = false;
        actions.push(AppAction::SftpNavigate {
            session_id: sid.to_string(),
            path: ".".to_string(),
        });
    }

    // Path bar
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if icon_button(ui, atlas, PixelIcon::FileParent, 14.0, "Parent directory (..)").clicked() {
            let parent = parent_posix_path(&state.sftp.current_path);
            actions.push(AppAction::SftpNavigate {
                session_id: sid.to_string(),
                path: parent,
            });
        }

        let trailing_w = 24.0 + ui.spacing().item_spacing.x;
        let bar_w = (ui.available_width() - trailing_w).max(80.0);
        let (bar_rect, bar_response) =
            ui.allocate_exact_size(Vec2::new(bar_w, 24.0), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(bar_rect, CornerRadius::same(7), theme.bg_surface);
        painter.rect_stroke(
            bar_rect,
            CornerRadius::same(7),
            Stroke::new(1.0, theme.border),
            StrokeKind::Inside,
        );

        let action_rect = Rect::from_center_size(
            Pos2::new(
                bar_rect.right() - 3.0 - ROW_TRIGGER_SIZE * 0.5,
                bar_rect.center().y,
            ),
            Vec2::splat(ROW_TRIGGER_SIZE),
        );
        let action_response = ui
            .interact(
                action_rect,
                bar_response.id.with("path_toggle"),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        let content_rect = Rect::from_min_max(
            Pos2::new(bar_rect.left() + 4.0, bar_rect.top() + 2.0),
            Pos2::new(action_rect.left() - 2.0, bar_rect.bottom() - 2.0),
        );

        if state.sftp_editing_path {
            let action_hovered = action_response.hovered();
            let action_clicked = action_response.clicked();
            let _ = action_response.on_hover_text("Cancel path edit (Esc)");
            paint_compact_trigger(
                ui,
                atlas,
                action_rect,
                PixelIcon::Close,
                12.0,
                action_hovered,
                theme,
            );

            let focus_now = std::mem::take(&mut state.sftp_focus_path);
            let mut edit_submit = false;
            let mut edit_cancel = action_clicked;
            let mut child_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("sftp_path_editor", sid))
                    .max_rect(content_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            let edit_response = child_ui.add(
                egui::TextEdit::singleline(&mut state.sftp.path_input)
                    .id(egui::Id::unique(("sftp_path_input", sid)))
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::symmetric(1, 0))
                    .font(FontId::monospace(11.0))
                    .desired_width(content_rect.width().max(40.0))
                    .hint_text("/remote/path"),
            );
            if focus_now {
                edit_response.request_focus();
            }
            let has_focus = edit_response.has_focus();
            let lost_focus = edit_response.lost_focus();
            let enter_pressed = child_ui.input(|i| i.key_pressed(egui::Key::Enter));
            let escape_pressed = child_ui.input(|i| i.key_pressed(egui::Key::Escape));
            if escape_pressed {
                edit_cancel = true;
            } else if enter_pressed && (has_focus || lost_focus) {
                edit_submit = true;
            }

            if edit_submit {
                let path = state.sftp.path_input.trim().to_string();
                if !path.is_empty() {
                    actions.push(AppAction::SftpNavigate {
                        session_id: sid.to_string(),
                        path,
                    });
                }
                state.sftp_editing_path = false;
            } else if edit_cancel {
                state.sftp_editing_path = false;
                state.sftp.path_input = state.sftp.current_path.clone();
            }
        } else {
            let edit_hovered = action_response.hovered();
            let edit_clicked = action_response.clicked();
            let _ = action_response.on_hover_text("Edit path");
            paint_compact_trigger(
                ui,
                atlas,
                action_rect,
                PixelIcon::Edit,
                12.0,
                edit_hovered,
                theme,
            );
            if edit_clicked {
                state.sftp.path_input = state.sftp.current_path.clone();
                state.sftp_editing_path = true;
                state.sftp_focus_path = true;
            }
            let current_path = state.sftp.current_path.clone();
            render_breadcrumbs(ui, content_rect, &current_path, sid, theme, actions);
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

    ui.horizontal(|ui| {
        let mut follow = manager.settings().sftp_follow_terminal;
        if ui
            .checkbox(
                &mut follow,
                RichText::new("Follow terminal folder")
                    .size(11.0)
                    .color(theme.fg_primary),
            )
            .changed()
        {
            actions.push(AppAction::SetSftpFollowTerminal(follow));
        }
        if let Some(cwd) = session.detected_cwd() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let tip = format!("Sync SFTP to terminal ({cwd})");
                if icon_button(ui, atlas, PixelIcon::FolderOpen, 13.0, &tip).clicked() {
                    actions.push(AppAction::SftpSyncToTerminal(sid.to_string()));
                }
            });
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

    // Rename: an inline field under the toolbar.
    if state.sftp.renaming.is_some() {
        let mut outcome: Option<bool> = None;
        if let Some((_, buf)) = state.sftp.renaming.as_mut() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Rename").size(11.0).color(theme.accent));
                let r = ui.add(egui::TextEdit::singleline(buf).desired_width((ui.available_width() - 96.0).max(60.0)));
                if !r.has_focus() && !r.lost_focus() {
                    r.request_focus();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.small_button("OK").clicked() || enter {
                    outcome = Some(true);
                } else if ui.small_button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    outcome = Some(false);
                }
            });
        }
        if let Some(ok) = outcome {
            if let Some((path, name)) = state.sftp.renaming.take()
                && ok
            {
                let name = name.trim().to_string();
                let (parent, old) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
                if !name.is_empty() && name != old && !name.contains('/') {
                    actions.push(AppAction::SftpRename {
                        session_id: sid.to_string(),
                        to: format!("{parent}/{name}"),
                        from: path,
                    });
                }
            }
        }
    }

    // Several entries selected (Ctrl/Shift-click): quick actions.
    let sel_n = state.sftp.selected.len();
    if let Some(items) = state.sftp.pending_delete_many.clone() {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                theme.status_warn,
                RichText::new(format!("Delete {} items?", items.len())).size(11.0),
            );
            if ui.small_button("Confirm").clicked() {
                actions.push(AppAction::SftpDeleteMany { session_id: sid.to_string(), items });
                state.sftp.selected.clear();
                state.sftp.pending_delete_many = None;
            } else if ui.small_button("Cancel").clicked() {
                state.sftp.pending_delete_many = None;
            }
        });
    } else if sel_n > 0 {
        let picked: Vec<_> = state.sftp.entries.iter().filter(|e| state.sftp.selected.contains(&e.path)).cloned().collect();
        let files: Vec<(String, String)> = picked.iter().filter(|e| !e.is_dir).map(|e| (e.path.clone(), e.name.clone())).collect();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{sel_n} selected")).size(11.0).color(theme.accent));
            if !files.is_empty()
                && ui
                    .small_button(if files.len() == sel_n { "Download".to_string() } else { format!("Download {} files", files.len()) })
                    .on_hover_text("Download the selected files into a folder you choose")
                    .clicked()
            {
                actions.push(AppAction::SftpDownloadMany { session_id: sid.to_string(), items: files });
            }
            if ui.small_button("Delete").on_hover_text("Delete everything selected").clicked() {
                state.sftp.pending_delete_many = Some(picked.iter().map(|e| (e.path.clone(), e.is_dir)).collect());
            }
            if ui.small_button("Clear").on_hover_text("Clear the selection (Esc)").clicked() {
                state.sftp.selected.clear();
            }
        });
    }

    ui.separator();

    // Table sub-header
    let (header_rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    let header_painter = ui.painter();
    header_painter.text(
        Pos2::new(header_rect.left() + 22.0, header_rect.center().y),
        Align2::LEFT_CENTER,
        "Name",
        FontId::proportional(10.0),
        theme.fg_muted,
    );
    header_painter.text(
        Pos2::new(header_rect.right() - 6.0, header_rect.center().y),
        Align2::RIGHT_CENTER,
        "Size",
        FontId::proportional(10.0),
        theme.fg_muted,
    );
    header_painter.line_segment(
        [
            Pos2::new(header_rect.left(), header_rect.bottom() - 0.5),
            Pos2::new(header_rect.right(), header_rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, theme.border),
    );

    let file_filter = state.sftp.filter.trim().to_lowercase();
    let entries = state.sftp.entries.clone();
    state.sftp.selected.retain(|p| entries.iter().any(|e| &e.path == p));
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("sftp_file_list")
        .show(ui, |ui| {
            let visible: Vec<_> = entries
                .iter()
                .filter(|entry| {
                    entry.name == ".."
                        || file_filter.is_empty()
                        || entry.name.to_lowercase().contains(&file_filter)
                })
                .collect();
            if visible.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("No files match this filter.")
                        .size(11.5)
                        .color(theme.fg_muted),
                );
                return;
            }

            let order: Vec<String> = visible.iter().filter(|e| e.name != "..").map(|e| e.path.clone()).collect();
            if ui.rect_contains_pointer(ui.max_rect()) {
                let (all, esc) = ui.input(|i| (i.modifiers.command && i.key_pressed(egui::Key::A), i.key_pressed(egui::Key::Escape)));
                if all {
                    state.sftp.selected = order.iter().cloned().collect();
                } else if esc {
                    state.sftp.selected.clear();
                }
            }
            for entry in visible {
                let (rect, response) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), COMPACT_ROW_HEIGHT),
                    Sense::click(),
                );
                let row_id = response.id;
                let response = response
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(entry_tooltip(entry));
                // `contains_pointer`, not `hovered`: the row's own buttons sit on top and would steal hover,
    // making them vanish as soon as the pointer reaches them.
    let row_hovered = response.contains_pointer();

                let is_selected = state.sftp.selected.contains(&entry.path);
                if is_selected {
                    ui.painter().rect_filled(
                        rect,
                        CornerRadius::same(8),
                        Color32::from_rgba_unmultiplied(theme.accent.r(), theme.accent.g(), theme.accent.b(), 48),
                    );
                } else if row_hovered {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(8), theme.bg_hover);
                }
                let (icon, tint) = file_style(&entry.name, entry.is_dir, theme);
                let icon_rect = Rect::from_min_size(
                    Pos2::new(rect.left() + 4.0, rect.center().y - 7.5),
                    Vec2::splat(15.0),
                );
                atlas.paint_tinted(ui.painter(), icon, icon_rect, tint);

                let del_rect = Rect::from_center_size(
                    Pos2::new(
                        rect.right() - 2.0 - ROW_TRIGGER_SIZE * 0.5,
                        rect.center().y,
                    ),
                    Vec2::splat(ROW_TRIGGER_SIZE),
                );
                let dl_rect = if entry.is_dir {
                    None
                } else {
                    Some(Rect::from_center_size(
                        Pos2::new(
                            del_rect.left() - 2.0 - ROW_TRIGGER_SIZE * 0.5,
                            rect.center().y,
                        ),
                        Vec2::splat(ROW_TRIGGER_SIZE),
                    ))
                };
                let del_response = ui
                    .interact(del_rect, row_id.with("delete"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Delete");
                let del_hovered = del_response.hovered();
                let del_clicked = del_response.clicked();
                let dl_response = dl_rect.map(|r| {
                    ui.interact(r, row_id.with("download"), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Download")
                });
                let dl_hovered = dl_response.as_ref().is_some_and(|r| r.hovered());
                let dl_clicked = dl_response.as_ref().is_some_and(|r| r.clicked());

                let reserved_right = if entry.is_dir {
                    ROW_TRIGGER_SIZE + 4.0
                } else {
                    ROW_TRIGGER_SIZE * 2.0 + 6.0
                };
                let size_right = rect.right() - reserved_right;
                if !entry.is_dir {
                    paint_text_right(
                        ui.painter(),
                        size_right,
                        rect.center().y,
                        52.0,
                        &format_bytes(entry.size),
                        FontId::monospace(10.0),
                        theme.fg_muted,
                    );
                }
                let name_right = if entry.is_dir {
                    size_right
                } else {
                    size_right - 56.0
                };
                let name_x = icon_rect.right() + 5.0;
                let name_color = if entry.is_dir {
                    theme.accent
                } else {
                    let hidden = entry.name.starts_with('.');
                    let base = mix(theme.fg_primary, tint, 0.3);
                    if hidden { base.gamma_multiply(0.8) } else { base }
                };
                paint_text_left(
                    ui.painter(),
                    name_x,
                    rect.center().y,
                    (name_right - name_x).max(20.0),
                    &entry.name,
                    FontId::proportional(12.0),
                    name_color,
                );

                if row_hovered {
                    if let (Some(dl_rect), Some(_)) = (dl_rect, dl_response.as_ref()) {
                        paint_compact_trigger(
                            ui,
                            atlas,
                            dl_rect,
                            PixelIcon::Download,
                            12.0,
                            dl_hovered,
                            theme,
                        );
                    }
                    paint_compact_trigger(
                        ui,
                        atlas,
                        del_rect,
                        PixelIcon::Trash,
                        12.0,
                        del_hovered,
                        theme,
                    );
                }

                if del_clicked {
                    state.sftp.pending_delete = Some((entry.path.clone(), entry.is_dir));
                } else if dl_clicked {
                    actions.push(AppAction::SftpDownload {
                        session_id: sid.to_string(),
                        remote_path: entry.path.clone(),
                        file_name: entry.name.clone(),
                    });
                } else if response.clicked()
                    && entry.name != ".."
                    && let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift))
                    && (ctrl || shift)
                {
                    select_click(&mut state.sftp.selected, &mut state.sftp.sel_anchor, &order, &entry.path, ctrl, shift);
                } else if response.clicked() || response.double_clicked() {
                    state.sftp.selected.clear();
                    state.sftp.sel_anchor = None;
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

                // Right-click: like a file manager, acts on the selection if the row is in it,
                // otherwise on this row alone.
                if entry.name != ".." {
                    if response.secondary_clicked() && !state.sftp.selected.contains(&entry.path) {
                        state.sftp.selected.clear();
                        state.sftp.selected.insert(entry.path.clone());
                        state.sftp.sel_anchor = Some(entry.path.clone());
                    }
                    response.context_menu(|ui| {
                        sftp_context_menu(ui, state, entry, &entries, sid, actions);
                    });
                }
            }
        });
}

/// Ctrl-click toggles one entry; Shift-click selects the range from the last clicked entry.
fn select_click(
    selected: &mut std::collections::HashSet<String>,
    anchor: &mut Option<String>,
    order: &[String],
    path: &str,
    ctrl: bool,
    shift: bool,
) {
    if shift && !ctrl {
        let a = anchor.as_deref().and_then(|a| order.iter().position(|p| p == a)).unwrap_or(0);
        let b = order.iter().position(|p| p == path).unwrap_or(a);
        *selected = order[a.min(b)..=a.max(b)].iter().cloned().collect();
    } else {
        if !selected.remove(path) {
            selected.insert(path.to_string());
        }
        *anchor = Some(path.to_string());
    }
}

#[cfg(test)]
mod select_tests {
    use super::select_click;
    use std::collections::HashSet;

    #[test]
    fn ctrl_toggles_and_shift_selects_a_range() {
        let order: Vec<String> = ["a", "b", "c", "d", "e"].iter().map(|s| s.to_string()).collect();
        let (mut sel, mut anchor): (HashSet<String>, Option<String>) = (HashSet::new(), None);
        select_click(&mut sel, &mut anchor, &order, "b", true, false);
        select_click(&mut sel, &mut anchor, &order, "d", true, false);
        assert_eq!(sel.len(), 2);
        select_click(&mut sel, &mut anchor, &order, "b", true, false);
        assert!(!sel.contains("b") && sel.contains("d"));
        // Shift from the anchor (b) to e, in either direction.
        select_click(&mut sel, &mut anchor, &order, "e", false, true);
        let mut got: Vec<_> = sel.iter().cloned().collect();
        got.sort();
        assert_eq!(got, ["b", "c", "d", "e"]);
        select_click(&mut sel, &mut anchor, &order, "a", false, true);
        let mut got: Vec<_> = sel.iter().cloned().collect();
        got.sort();
        assert_eq!(got, ["a", "b"]);
    }
}

/// Hover card for a remote entry: path, kind, size, modified time and permissions.
fn entry_tooltip(e: &ams_core::SftpEntry) -> String {
    let kind = if e.is_symlink {
        "Link"
    } else if e.is_dir {
        "Folder"
    } else {
        "File"
    };
    let mut t = format!("{}\n{kind}", e.path);
    if !e.is_dir {
        t.push_str(&format!("  ·  {} ({} bytes)", format_bytes(e.size), e.size));
    }
    if let Some(m) = e.modified_unix
        && let Some(dt) = chrono::DateTime::from_timestamp(m as i64, 0)
    {
        t.push_str(&format!(
            "\nModified  {}",
            dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S")
        ));
    }
    if let Some(p) = e.permissions {
        t.push_str(&format!("\nPermissions  {}  ({:04o})", perm_string(p, e.is_dir, e.is_symlink), p & 0o7777));
    }
    t
}

/// `rwxr-xr-x` style permissions with a leading type letter.
fn perm_string(mode: u32, is_dir: bool, is_symlink: bool) -> String {
    let mut s = String::from(if is_symlink {
        'l'
    } else if is_dir {
        'd'
    } else {
        '-'
    });
    for (i, c) in "rwxrwxrwx".chars().enumerate() {
        s.push(if mode & (1 << (8 - i)) != 0 { c } else { '-' });
    }
    s
}

fn sftp_context_menu(
    ui: &mut Ui,
    state: &mut SidebarState,
    entry: &ams_core::SftpEntry,
    entries: &[ams_core::SftpEntry],
    sid: &str,
    actions: &mut Vec<AppAction>,
) {
    let multi = state.sftp.selected.len() > 1 && state.sftp.selected.contains(&entry.path);
    let picked: Vec<&ams_core::SftpEntry> = if multi {
        entries.iter().filter(|e| state.sftp.selected.contains(&e.path)).collect()
    } else {
        vec![entry]
    };
    if multi {
        ui.label(RichText::new(format!("{} selected", picked.len())).size(11.0).weak());
        ui.separator();
    } else if ui.button(if entry.is_dir { "Open folder" } else { "Open in editor" }).clicked() {
        actions.push(if entry.is_dir {
            AppAction::SftpNavigate { session_id: sid.to_string(), path: entry.path.clone() }
        } else {
            AppAction::SftpOpenPreview {
                session_id: sid.to_string(),
                remote_path: entry.path.clone(),
                file_name: entry.name.clone(),
            }
        });
        ui.close();
    }
    let files: Vec<(String, String)> = picked.iter().filter(|e| !e.is_dir).map(|e| (e.path.clone(), e.name.clone())).collect();
    if !files.is_empty() && ui.button(if files.len() > 1 { format!("Download {} files…", files.len()) } else { "Download…".to_string() }).clicked() {
        actions.push(if files.len() == 1 {
            AppAction::SftpDownload {
                session_id: sid.to_string(),
                remote_path: files[0].0.clone(),
                file_name: files[0].1.clone(),
            }
        } else {
            AppAction::SftpDownloadMany { session_id: sid.to_string(), items: files }
        });
        ui.close();
    }
    if ui.button(if multi { "Copy paths" } else { "Copy path" }).clicked() {
        let text = picked.iter().map(|e| e.path.as_str()).collect::<Vec<_>>().join("\n");
        ui.ctx().copy_text(text);
        ui.close();
    }
    if !multi && ui.button("Rename…").clicked() {
        state.sftp.renaming = Some((entry.path.clone(), entry.name.clone()));
        ui.close();
    }
    ui.separator();
    if ui.button(if multi { format!("Delete {} items…", picked.len()) } else { "Delete".to_string() }).clicked() {
        if multi {
            state.sftp.pending_delete_many = Some(picked.iter().map(|e| (e.path.clone(), e.is_dir)).collect());
        } else {
            state.sftp.pending_delete = Some((entry.path.clone(), entry.is_dir));
        }
        ui.close();
    }
    if multi && ui.button("Clear selection").clicked() {
        state.sftp.selected.clear();
        ui.close();
    }
}

#[cfg(test)]
mod entry_info_tests {
    use super::{entry_tooltip, perm_string};

    #[test]
    fn permissions_read_like_ls() {
        assert_eq!(perm_string(0o755, false, false), "-rwxr-xr-x");
        assert_eq!(perm_string(0o640, false, false), "-rw-r-----");
        assert_eq!(perm_string(0o700, true, false), "drwx------");
    }

    #[test]
    fn tooltip_lists_size_date_and_permissions() {
        let e = ams_core::SftpEntry {
            name: "a.log".into(),
            path: "/var/log/a.log".into(),
            is_dir: false,
            is_symlink: false,
            size: 2048,
            modified_unix: Some(1_700_000_000),
            permissions: Some(0o100644),
        };
        let t = entry_tooltip(&e);
        assert!(t.contains("/var/log/a.log") && t.contains("2.0 KB") && t.contains("2048 bytes"));
        assert!(t.contains("Modified  2023-11-1"), "{t}");
        assert!(t.contains("-rw-r--r--") && t.contains("0644"), "{t}");
    }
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

    let filter = state.snippet_filter.trim().to_lowercase();
    let snippets = manager.snippets();

    let mut categories: Vec<String> = Vec::new();
    for sn in &snippets {
        let cat = snippet_category(sn);
        if !categories.iter().any(|c| c.eq_ignore_ascii_case(&cat)) {
            categories.push(cat);
        }
    }
    categories.sort_by_key(|a| a.to_lowercase());

    if !state.selected_snippet_cat.is_empty()
        && !categories
            .iter()
            .any(|c| c.eq_ignore_ascii_case(&state.selected_snippet_cat))
    {
        state.selected_snippet_cat.clear();
    }

    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        if pill_button(ui, "All", state.selected_snippet_cat.is_empty(), theme) {
            state.selected_snippet_cat.clear();
        }
        for cat in &categories {
            let selected = state.selected_snippet_cat.eq_ignore_ascii_case(cat);
            if pill_button(ui, cat, selected, theme) {
                if selected {
                    state.selected_snippet_cat.clear();
                } else {
                    state.selected_snippet_cat = cat.clone();
                }
            }
        }
    });
    ui.separator();

    let mut grouped: BTreeMap<String, Vec<SavedSnippet>> = BTreeMap::new();
    for sn in snippets {
        let cat = snippet_category(&sn);
        if !state.selected_snippet_cat.is_empty()
            && !cat.eq_ignore_ascii_case(&state.selected_snippet_cat)
        {
            continue;
        }
        let hay = format!("{} {} {} {}", sn.name, sn.category, sn.command, sn.description)
            .to_lowercase();
        if !filter.is_empty() && !hay.contains(&filter) {
            continue;
        }
        grouped.entry(cat).or_default().push(sn);
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if grouped.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("No snippets match the active filter.")
                        .size(11.5)
                        .color(theme.fg_muted),
                );
                return;
            }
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
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&sn.name)
                                            .size(12.5)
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
                                                15.0,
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
                                                15.0,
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
                                                15.0,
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
                                                16.0,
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
                                let cmd_preview = if sn.command.chars().count() > 64 {
                                    let t: String = sn.command.chars().take(63).collect();
                                    format!("{t}…")
                                } else {
                                    sn.command.clone()
                                };
                                ui.label(
                                    RichText::new(cmd_preview)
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
        .corner_radius(CornerRadius::same(7))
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
                        .corner_radius(CornerRadius::same(7))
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
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    agent_port: u16,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let settings = manager.settings();
    let perm = manager.permission_mode();

    egui::Frame::new()
        .fill(theme.bg_panel)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let (dot_col, status_txt) = if agent_port > 0 && perm != AgentPermissionMode::Paused
            {
                (theme.status_ok, format!("MCP server ready · :{agent_port}"))
            } else if perm == AgentPermissionMode::Paused {
                (theme.status_warn, format!("MCP paused · :{agent_port}"))
            } else {
                (theme.status_err, "MCP offline".to_string())
            };
            ui.horizontal(|ui| {
                let (icon_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                atlas.paint_colored(ui.painter(), PixelIcon::AiRobot, icon_rect, theme.accent);
                ui.add_space(2.0);
                let (dot_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 3.5, dot_col);
                ui.label(
                    RichText::new(status_txt)
                        .size(12.5)
                        .color(theme.fg_primary),
                );
            });
            if agent_port > 0 {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("http://127.0.0.1:{agent_port}/mcp"))
                        .size(11.5)
                        .monospace()
                        .color(theme.accent_secondary),
                );
            }
        });

    ui.add_space(6.0);
    ui.label(
        RichText::new("PERMISSION GUARD")
            .size(10.5)
            .strong()
            .color(theme.fg_muted),
    );
    ui.add_space(3.0);

    // 3-segment framed guard selector
    egui::Frame::new()
        .fill(theme.bg_rail)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(egui::Margin::same(2))
        .show(ui, |ui| {
            let modes = [
                (AgentPermissionMode::FullAccess, "Full", theme.status_ok),
                (AgentPermissionMode::ReadOnly, "Read", theme.status_warn),
                (AgentPermissionMode::Paused, "Paused", theme.status_err),
            ];
            let seg_w = ((ui.available_width() - 4.0) / 3.0).max(48.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (mode, short_lbl, tone) in modes {
                    let selected = perm == mode;
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(seg_w, 22.0), Sense::click());
                    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                    let fill = if selected {
                        theme.bg_surface
                    } else if resp.hovered() {
                        theme.bg_hover
                    } else {
                        Color32::TRANSPARENT
                    };
                    if fill != Color32::TRANSPARENT {
                        ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
                    }
                    if selected {
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(7),
                            Stroke::new(1.0, tone),
                            StrokeKind::Inside,
                        );
                    }
                    let txt_col = if selected { tone } else { theme.fg_muted };
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        short_lbl,
                        FontId::proportional(11.0),
                        txt_col,
                    );
                    if resp.clicked() {
                        actions.push(AppAction::SetPermissionMode(mode));
                    }
                }
            });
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
        RichText::new("CLIENT MCP CONFIG")
            .size(10.5)
            .strong()
            .color(theme.fg_muted),
    );
    ui.add_space(3.0);

    let token_opt = if settings.agent_require_token {
        Some(settings.agent_token.as_str())
    } else {
        None
    };
    let snippets = ams_agent::mcp_config_snippets(agent_port, token_opt);
    let tabs = [
        ("OpenCode", snippets.opencode.as_str(), "Copied OpenCode MCP config"),
        ("Claude", snippets.claude_code.as_str(), "Copied Claude Code MCP config"),
        ("Cursor", snippets.cursor.as_str(), "Copied Cursor MCP config"),
        ("HTTP", snippets.http_url.as_str(), "Copied MCP HTTP endpoint"),
    ];
    state.ai_config_tab = state.ai_config_tab.min(tabs.len() - 1);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        for (idx, (lbl, _, _)) in tabs.iter().enumerate() {
            let active = state.ai_config_tab == idx;
            let btn = egui::Button::new(
                RichText::new(*lbl)
                    .size(10.5)
                    .color(if active { theme.fg_primary } else { theme.fg_muted }),
            )
            .fill(if active { theme.bg_surface } else { theme.bg_panel })
            .stroke(Stroke::new(1.0, if active { theme.accent } else { theme.border }))
            .corner_radius(CornerRadius::same(7));
            if ui.add(btn).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                state.ai_config_tab = idx;
            }
        }
    });

    let (client_lbl, cfg_text, copy_toast) = tabs[state.ai_config_tab];
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(theme.bg_terminal)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(client_lbl)
                        .size(10.5)
                        .color(theme.fg_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if compact_copy_button(ui, atlas, "Copy", theme) {
                        actions.push(AppAction::CopyText {
                            text: cfg_text.to_string(),
                            toast: copy_toast.to_string(),
                        });
                    }
                });
            });
            ui.add_space(2.0);
            egui::ScrollArea::vertical()
                .id_salt("ams_ai_cfg_preview")
                .max_height(108.0)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(cfg_text)
                            .size(10.5)
                            .monospace()
                            .color(if theme.is_dark_term {
                                theme.term_fg
                            } else {
                                theme.fg_primary
                            }),
                    );
                });
        });

    ui.add_space(6.0);
    ui.separator();
    ui.label(
        RichText::new("RECENT AGENT ACTIVITY")
            .size(10.5)
            .strong()
            .color(theme.fg_muted),
    );
    ui.add_space(3.0);

    let events = manager.recent_agent_events();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if events.is_empty() {
                ui.label(
                    RichText::new(
                        "No agent calls yet. Copy a client config above to connect OpenCode, Claude Code, or Cursor.",
                    )
                    .size(11.5)
                    .color(theme.fg_muted),
                );
            } else {
                for ev in events.iter().rev() {
                    let (badge_txt, badge_col) = if ev.allowed {
                        ("OK", theme.status_ok)
                    } else {
                        ("BLOCK", theme.status_err)
                    };
                    let ts = ev.timestamp.format("%H:%M:%S");
                    egui::Frame::new()
                        .fill(theme.bg_surface)
                        .stroke(Stroke::new(1.0, theme.border))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(6, 4))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                egui::Frame::new()
                                    .fill(badge_col.gamma_multiply(0.18))
                                    .stroke(Stroke::new(1.0, badge_col.gamma_multiply(0.7)))
                                    .corner_radius(CornerRadius::same(7))
                                    .inner_margin(egui::Margin::symmetric(4, 1))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(badge_txt)
                                                .size(9.5)
                                                .strong()
                                                .color(badge_col),
                                        );
                                    });
                                ui.label(
                                    RichText::new(&ev.tool)
                                        .size(11.0)
                                        .strong()
                                        .color(theme.fg_primary),
                                );
                                if let Some(ref sid) = ev.session_id {
                                    ui.label(
                                        RichText::new(sid)
                                            .size(10.0)
                                            .monospace()
                                            .color(theme.accent),
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format!("{ts}"))
                                                .size(10.0)
                                                .monospace()
                                                .color(theme.fg_muted),
                                        );
                                    },
                                );
                            });
                            if !ev.summary.is_empty() {
                                ui.label(
                                    RichText::new(&ev.summary)
                                        .size(10.5)
                                        .color(theme.fg_muted),
                                );
                            }
                        });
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
