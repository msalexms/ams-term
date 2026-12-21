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

use crate::sftp_view::SortKey;
use crate::actions::{
    AppAction, RemoteSearchMode, SftpBrowserState, SftpOp, SidebarTab,
};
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
    agent_filter: String,
    agent_issues_only: bool,
    /// The agent call open in the detail window, and its tab (0 request, 1 response).
    agent_open: Option<String>,
    agent_detail_tab: usize,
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
    let (header_icon, header_title) = match state.active_tab {
        SidebarTab::Sessions => (PixelIcon::SshServer, "Sessions"),
        SidebarTab::Sftp => (PixelIcon::Sftp, "Files"),
        SidebarTab::Snippets => (PixelIcon::Snippets, "Snippets"),
        SidebarTab::Tunnels => (PixelIcon::Tunnel, "Tunnels"),
        SidebarTab::AiHub => (PixelIcon::AiRobot, "AI Hub"),
    };

    ui.horizontal(|ui| {
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
        atlas.paint_colored(ui.painter(), header_icon, icon_rect, theme.accent);
        ui.add_space(4.0);
        ui.label(
            RichText::new(header_title)
                .size(14.0)
                .strong()
                .color(theme.fg_primary),
        );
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
    ui.add_space(6.0);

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
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
        atlas.paint_colored(ui.painter(), PixelIcon::Sftp, icon_rect, theme.fg_muted);
        ui.add_space(4.0);
        ui.label(
            RichText::new("Files")
                .size(14.0)
                .strong()
                .color(theme.fg_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, atlas, PixelIcon::Close, 12.0, "Close files").clicked() {
                actions.push(AppAction::ToggleSftpPanel);
            }
        });
    });
    ui.add_space(6.0);
    render_sftp_tab(ui, atlas, state, manager, active_session_id, theme, actions);
}

/// A two-line menu entry: what it does, then what to expect.
fn menu_row(ui: &mut Ui, title: &str, desc: &str, theme: &AppTheme) -> bool {
    ui.spacing_mut().item_spacing.y = 0.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(270.0), 38.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), theme.bg_hover);
    }
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.top() + 12.0),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::proportional(12.5),
        theme.fg_primary,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.top() + 27.0),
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

/// A group of saved sessions: click to fold or unfold it, `+` adds a session to it.
/// Returns (toggle clicked, add clicked, the header, a drop target for dragged sessions).
/// `can_fold` is false while searching, when every group shows its matches.
#[allow(clippy::too_many_arguments)]
fn folder_header(ui: &mut Ui, atlas: &PixelIconAtlas, title: &str, count: usize, open: bool, can_fold: bool, add_tip: &str, theme: &AppTheme) -> (bool, bool, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), if can_fold { Sense::click() } else { Sense::hover() });
    let plus_rect = Rect::from_center_size(Pos2::new(rect.right() - 13.0, rect.center().y), Vec2::splat(22.0));
    let plus = ui
        .interact(plus_rect, resp.id.with("add"), Sense::click())
        .on_hover_text(add_tip)
        .on_hover_cursor(CursorIcon::PointingHand);
    let resp = if can_fold {
        resp.on_hover_text(if open { "Fold this group" } else { "Show this group's sessions" })
            .on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    let painter = ui.painter();
    if resp.hovered() || plus.hovered() {
        painter.rect_filled(rect, CornerRadius::same(7), theme.bg_hover);
    }
    let y = rect.center().y;
    let ink = theme.fg_muted;
    let chevron = Pos2::new(rect.left() + 10.0, y);
    let st = Stroke::new(1.5, ink);
    if open {
        painter.line_segment([chevron + Vec2::new(-3.5, -1.5), chevron + Vec2::new(0.0, 2.0)], st);
        painter.line_segment([chevron + Vec2::new(0.0, 2.0), chevron + Vec2::new(3.5, -1.5)], st);
    } else {
        painter.line_segment([chevron + Vec2::new(-1.5, -3.5), chevron + Vec2::new(2.0, 0.0)], st);
        painter.line_segment([chevron + Vec2::new(2.0, 0.0), chevron + Vec2::new(-1.5, 3.5)], st);
    }
    let icon = if open { PixelIcon::FolderOpen } else { PixelIcon::FolderClosed };
    atlas.paint_tinted(painter, icon, Rect::from_center_size(Pos2::new(rect.left() + 26.0, y), Vec2::splat(14.0)), ink);
    let count_galley = painter.layout_no_wrap(count.to_string(), FontId::proportional(10.5), theme.fg_muted.gamma_multiply(0.75));
    let text_left = rect.left() + 38.0;
    let max_w = (plus_rect.left() - 8.0 - count_galley.size().x - 6.0 - text_left).max(20.0);
    let mut job = egui::text::LayoutJob::simple_singleline(title.to_string(), FontId::proportional(12.0), theme.fg_primary);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
    let title_galley = painter.layout_job(job);
    let title_w = title_galley.size().x;
    painter.galley(Pos2::new(text_left, y - title_galley.size().y / 2.0), title_galley, theme.fg_primary);
    painter.galley(Pos2::new(text_left + title_w + 6.0, y - count_galley.size().y / 2.0), count_galley, theme.fg_muted);
    if plus.hovered() {
        painter.rect_filled(plus_rect, CornerRadius::same(6), theme.bg_surface);
        painter.rect_stroke(plus_rect, CornerRadius::same(6), Stroke::new(1.0, theme.border), StrokeKind::Inside);
    }
    let c = plus_rect.center();
    let st = Stroke::new(1.6, if plus.hovered() { theme.fg_primary } else { ink });
    painter.line_segment([c + Vec2::new(-4.5, 0.0), c + Vec2::new(4.5, 0.0)], st);
    painter.line_segment([c + Vec2::new(0.0, -4.5), c + Vec2::new(0.0, 4.5)], st);
    (resp.clicked(), plus.clicked(), resp)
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
    // One field for both: it filters the sessions as you type, and a `user@host` (or
    // `ssh …`) typed in it connects on Enter.
    let saved_for_enter = manager.saved_sessions();
    let mut submit = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let field_w = (ui.available_width() - 24.0 * 2.0 - 6.0 * 2.0).max(110.0);
        let text_w = (field_w - 20.0 - 14.0 - 7.0 - 8.0).max(40.0);
        let field = egui::Frame::new()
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
                            .hint_text(if text_w >= 140.0 { "Search or user@host…" } else { "Search…" })
                            .desired_width(text_w),
                    )
                })
                .inner
            })
            .inner;
        submit = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if icon_button(ui, atlas, PixelIcon::NewSession, 15.0, "New session").clicked() {
            actions.push(AppAction::OpenSessionEditor(None));
        }
        // One clear entry point for moving sessions in and out.
        let io = icon_button(ui, atlas, PixelIcon::Download, 15.0, "Import / export sessions");
        egui::Popup::menu(&io).show(|ui| {
            ui.set_min_width(270.0);
            if menu_row(ui, "Import sessions from file…", "AMS Term JSON or MobaXterm SSH bookmarks", theme) {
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

    // What Enter would do, said under the field: connect to the typed host, or open the
    // only session that matches.
    let typed = state.filter.trim().to_string();
    let spec = (typed.contains('@') || typed.to_ascii_lowercase().starts_with("ssh "))
        .then(|| crate::home::normalize_quick_connect(&typed))
        .flatten();
    let low = typed.to_lowercase();
    let hits: Vec<&SavedSession> = if typed.is_empty() {
        Vec::new()
    } else {
        saved_for_enter
            .iter()
            .filter(|s| format!("{} {} {} {}", s.name, s.host, s.username, s.folder).to_lowercase().contains(&low))
            .collect()
    };
    if let Some(spec) = &spec {
        ui.add_space(4.0);
        let r = crate::menu::row(
            ui,
            &format!("Connect to {spec}"),
            crate::menu::Opts { icon: Some((atlas, PixelIcon::QuickConnect)), shortcut: Some("Enter"), ..Default::default() },
            theme,
        );
        if r.clicked() || submit {
            actions.push(AppAction::QuickConnectSsh(spec.clone()));
            state.filter.clear();
        }
    } else if submit && hits.len() == 1 {
        actions.push(AppAction::LaunchSavedSession(hits[0].id.clone()));
        state.filter.clear();
    }

    ui.add_space(10.0);

    let filter = state.filter.trim().to_lowercase();
    let saved = manager.saved_sessions();
    let favorites: Vec<SavedSession> = saved.iter().filter(|s| s.favorite).cloned().collect();
    let folder_names: Vec<String> = {
        let mut v: Vec<String> = saved
            .iter()
            .map(|s| s.folder.trim().to_string())
            .filter(|f| !f.is_empty())
            .collect();
        v.sort();
        v.dedup();
        v
    };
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
            let matches = |s: &SavedSession| {
                filter.is_empty()
                    || format!("{} {} {} {}", s.name, s.host, s.username, s.folder)
                        .to_lowercase()
                        .contains(&filter)
            };
            let visible_favorites: Vec<&SavedSession> = favorites.iter().filter(|fav| matches(fav)).collect();
            if !visible_favorites.is_empty() {
                section_title(ui, "Pinned", Some(visible_favorites.len()), theme);
                for fav in visible_favorites {
                    render_saved_session_row(ui, atlas, fav, &folder_names, None, theme, actions);
                }
                ui.add_space(10.0);
            }

            // Recent: the last few connections, when the list is long enough to need it.
            if filter.is_empty() && saved.len() > 6 {
                let mut recent: Vec<&SavedSession> =
                    saved.iter().filter(|s| !s.favorite && s.last_used.is_some()).collect();
                recent.sort_by_key(|s| std::cmp::Reverse(s.last_used));
                recent.truncate(3);
                if !recent.is_empty() {
                    section_title(ui, "Recent", None, theme);
                    for s in recent {
                        ui.push_id(("recent", &s.id), |ui| {
                            render_saved_session_row(ui, atlas, s, &folder_names, None, theme, actions);
                        });
                    }
                    ui.add_space(10.0);
                }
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

            // Saved sessions by folder, keyed by the folder itself: a folder named "Saved
            // sessions" stays apart from the ungrouped ones. Sorted as before, by label.
            let mut folders: BTreeMap<(String, String), Vec<SavedSession>> = BTreeMap::new();
            let saved_count = saved.len();
            for s in saved.iter().cloned() {
                // Pinned sessions are listed once, under Pinned.
                if s.favorite || !matches(&s) {
                    continue;
                }
                let folder = s.folder.trim().to_string();
                let label = if folder.is_empty() { "Saved sessions".to_string() } else { folder.clone() };
                folders.entry((label, folder)).or_default().push(s);
            }

            if saved_count == 0 {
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
                let collapsed = manager.settings().collapsed_session_folders.clone();
                for ((label, folder), items) in folders {
                    // A search shows every match, folded folders included.
                    let open = !filter.is_empty() || !collapsed.contains(&folder);
                    let can_fold = filter.is_empty();
                    let add_tip = if folder.is_empty() { "New saved session".to_string() } else { format!("New session in {label}") };
                    let (toggle, add, header) = ui.push_id(("folder", &folder), |ui| folder_header(ui, atlas, &label, items.len(), open, can_fold, &add_tip, theme)).inner;
                    session_drop_target(ui, &header, &folder, theme, actions);
                    if toggle && filter.is_empty() {
                        actions.push(AppAction::ToggleSessionFolder(folder.clone()));
                    }
                    if add {
                        actions.push(AppAction::NewSessionInFolder(folder.clone()));
                    }
                    if open {
                        for item in items {
                            render_saved_session_row(ui, atlas, &item, &folder_names, Some(&folder), theme, actions);
                        }
                    }
                    ui.add_space(if open { 8.0 } else { 2.0 });
                }
            }
            paint_session_drag(ui, theme);
        });
}

/// A saved session being dragged onto another folder.
struct SessionDrag {
    id: String,
    name: String,
    folder: String,
}

/// Dropping a dragged session on `target` (a folder's header or one of its sessions) moves it
/// into `folder`.
fn session_drop_target(ui: &Ui, target: &egui::Response, folder: &str, theme: &AppTheme, actions: &mut Vec<AppAction>) {
    // Taking a payload clears it whatever its type: leave the Files panel's drags alone.
    if !egui::DragAndDrop::has_payload_of_type::<SessionDrag>(ui.ctx()) {
        return;
    }
    if target.dnd_hover_payload::<SessionDrag>().is_some_and(|p| p.folder != folder) {
        ui.painter().rect_stroke(target.rect, CornerRadius::same(7), Stroke::new(1.5, theme.accent), StrokeKind::Inside);
    }
    if let Some(p) = target.dnd_release_payload::<SessionDrag>()
        && p.folder != folder
    {
        actions.push(AppAction::MoveSessionToFolder { id: p.id.clone(), folder: folder.to_string() });
    }
}

/// The name of the session being dragged, beside the pointer.
fn paint_session_drag(ui: &Ui, theme: &AppTheme) {
    let Some(p) = egui::DragAndDrop::payload::<SessionDrag>(ui.ctx()) else { return };
    let Some(pos) = ui.ctx().pointer_latest_pos() else { return };
    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::NULL.with("session_drag_ghost")));
    let galley = painter.layout_no_wrap(p.name.clone(), FontId::proportional(12.0), theme.fg_primary);
    let rect = Rect::from_min_size(pos + Vec2::new(14.0, 10.0), galley.size() + Vec2::new(16.0, 10.0));
    painter.rect_filled(rect, CornerRadius::same(7), theme.bg_surface);
    painter.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0, theme.accent), StrokeKind::Inside);
    painter.galley(rect.min + Vec2::new(8.0, 5.0), galley, theme.fg_primary);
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

/// Label colours for sessions (index 0 = none).
pub fn session_color(c: u8) -> Option<Color32> {
    match c {
        1 => Some(Color32::from_rgb(0xE5, 0x4B, 0x4B)),
        2 => Some(Color32::from_rgb(0xF0, 0x8A, 0x24)),
        3 => Some(Color32::from_rgb(0xE8, 0xC5, 0x3A)),
        4 => Some(Color32::from_rgb(0x4C, 0xB8, 0x5C)),
        5 => Some(Color32::from_rgb(0x4A, 0x90, 0xE2)),
        6 => Some(Color32::from_rgb(0x9B, 0x6B, 0xDF)),
        _ => None,
    }
}

pub fn session_color_name(c: u8) -> &'static str {
    match c {
        1 => "Red",
        2 => "Orange",
        3 => "Yellow",
        4 => "Green",
        5 => "Blue",
        6 => "Purple",
        _ => "No color",
    }
}

/// `drop_folder`: the folder group the row is listed in, which a session dropped on it joins.
fn render_saved_session_row(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    item: &SavedSession,
    folders: &[String],
    drop_folder: Option<&str>,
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
        Sense::click_and_drag(),
    );
    let row_id = response.id;
    if response.drag_started_by(egui::PointerButton::Primary) {
        response.dnd_set_drag_payload(SessionDrag { id: item.id.clone(), name: item.name.clone(), folder: item.folder.trim().to_string() });
    }
    if let Some(folder) = drop_folder {
        session_drop_target(ui, &response, folder, theme, actions);
    }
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
        .on_hover_text(if item.favorite { "Unpin" } else { "Pin to the top" });
    let edit_response = ui
        .interact(edit_rect, row_id.with("edit"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Edit session");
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
    if let Some(col) = session_color(item.color) {
        ui.painter().rect_filled(
            Rect::from_min_size(
                Pos2::new(rect.left() + 1.0, rect.top() + 6.0),
                Vec2::new(3.0, rect.height() - 12.0),
            ),
            CornerRadius::same(2),
            col,
        );
    }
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
    } else if response.double_clicked()
        || (response.clicked() && ui.input(|i| i.modifiers.command))
    {
        // Double-click / Ctrl+click: always a fresh connection.
        actions.push(AppAction::LaunchSavedNew(item.id.clone()));
    } else if response.clicked() {
        actions.push(AppAction::LaunchSavedSession(item.id.clone()));
    }

    let response = response.on_hover_text(
        "Click: connect (or go to it if already open; click again for another connection)\nCtrl+click / double-click: new connection",
    );
    response.context_menu(|ui| {
        use crate::menu;
        ui.set_min_width(210.0);
        if menu::item(ui, "Connect in new tab", Some("Double-click"), theme) {
            actions.push(AppAction::LaunchSavedNew(item.id.clone()));
            ui.close();
        }
        if menu::item(ui, "Open split right", None, theme) {
            actions.push(AppAction::LaunchSavedInSplit {
                saved_id: item.id.clone(),
                dir: SplitDir::Horizontal,
            });
            ui.close();
        }
        if menu::item(ui, "Open split down", None, theme) {
            actions.push(AppAction::LaunchSavedInSplit {
                saved_id: item.id.clone(),
                dir: SplitDir::Vertical,
            });
            ui.close();
        }
        menu::divider(ui, theme);
        if menu::item(ui, if item.favorite { "Unpin" } else { "Pin to the top" }, None, theme) {
            actions.push(AppAction::ToggleFavorite(item.id.clone()));
            ui.close();
        }
        if menu::item(ui, "Edit session…", None, theme) {
            actions.push(AppAction::OpenSessionEditor(Some(item.clone())));
            ui.close();
        }
        if menu::item(ui, "Duplicate", None, theme) {
            actions.push(AppAction::DuplicateSavedSession(item.id.clone()));
            ui.close();
        }
        menu::submenu(ui, "Color label", theme, |ui| {
            for c in 0u8..=6 {
                let resp = menu::row(ui, session_color_name(c), menu::Opts { checked: item.color == c, indent: true, ..Default::default() }, theme);
                // colour swatch in the indent column
                let dot = Pos2::new(resp.rect.left() + 16.0, resp.rect.center().y);
                match session_color(c) {
                    Some(col) => ui.painter().circle_filled(dot, 4.5, col),
                    None => ui.painter().circle_stroke(dot, 4.0, Stroke::new(1.0, theme.fg_muted)),
                };
                if resp.clicked() {
                    actions.push(AppAction::SetSessionColor { id: item.id.clone(), color: c });
                    ui.close();
                }
            }
        });
        menu::submenu(ui, "Move to folder", theme, |ui| {
            if !item.folder.trim().is_empty() && menu::item(ui, "No folder", None, theme) {
                actions.push(AppAction::MoveSessionToFolder { id: item.id.clone(), folder: String::new() });
                ui.close();
            }
            for f in folders.iter().filter(|f| **f != item.folder) {
                if menu::item(ui, f, None, theme) {
                    actions.push(AppAction::MoveSessionToFolder { id: item.id.clone(), folder: f.clone() });
                    ui.close();
                }
            }
            if folders.iter().all(|f| *f == item.folder) && item.folder.trim().is_empty() {
                ui.label(RichText::new("No folders yet — set one when editing the session").size(11.0).color(theme.fg_muted));
            }
        });
        menu::divider(ui, theme);
        if menu::danger(ui, "Delete…", None, theme) {
            actions.push(AppAction::RequestDeleteSavedSession(item.id.clone()));
            ui.close();
        }
    });
}


// ───────────────────────── Files panel look: neutral accent, drawn controls ─────────────────────────

/// Highlight colour of the Files panel: the theme's text colour (light on dark themes, dark on light).
fn neutral(theme: &AppTheme) -> Color32 {
    theme.fg_primary
}

/// Text colour to use on top of a [`neutral`] fill.
fn on_neutral(theme: &AppTheme) -> Color32 {
    theme.bg_panel
}

/// A check box that stays visible when empty (outlined) and shows a tick when on.
fn paint_check(painter: &egui::Painter, rect: Rect, on: bool, theme: &AppTheme) {
    let r = CornerRadius::same(5);
    if on {
        painter.rect_filled(rect, r, neutral(theme));
        let c = rect.center();
        let k = rect.width() / 16.0;
        let st = Stroke::new(1.8, on_neutral(theme));
        painter.line_segment([c + Vec2::new(-3.5 * k, 0.2 * k), c + Vec2::new(-1.0 * k, 3.0 * k)], st);
        painter.line_segment([c + Vec2::new(-1.0 * k, 3.0 * k), c + Vec2::new(4.0 * k, -3.0 * k)], st);
    } else {
        // Empty boxes stay clearly visible on dark panels.
        painter.rect_filled(rect, r, alpha_c(theme.fg_primary, 10));
        painter.rect_stroke(rect, r, Stroke::new(1.5, mix(theme.fg_muted, theme.fg_primary, 0.35)), StrokeKind::Inside);
    }
}

fn check_box(ui: &mut Ui, on: bool, theme: &AppTheme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect.expand(2.0), CornerRadius::same(7), theme.bg_hover);
    }
    paint_check(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(16.0)), on, theme);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

#[derive(Clone, Copy)]
enum Glyph {
    None,
    Icon(PixelIcon),
    Back,
    Fwd,
    Plus,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnKind {
    Normal,
    Primary,
    Danger,
}

/// Toolbar button: an icon, a label, or both; bordered, 28 px tall.
#[allow(clippy::too_many_arguments)]
fn tool_button(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    glyph: Glyph,
    label: Option<&str>,
    dropdown: bool,
    kind: BtnKind,
    enabled: bool,
    tip: &str,
    theme: &AppTheme,
) -> egui::Response {
    let font = FontId::proportional(11.5);
    let galley = label.map(|l| ui.painter().layout_no_wrap(l.to_string(), font.clone(), Color32::WHITE));
    let has_glyph = !matches!(glyph, Glyph::None);
    let mut w = 0.0;
    if has_glyph {
        w += if galley.is_some() { 8.0 + 14.0 } else { 28.0 };
    }
    if let Some(g) = &galley {
        w += g.size().x + if has_glyph { 6.0 + 10.0 } else { 20.0 };
    }
    if dropdown {
        w += 14.0;
    }
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w.max(28.0), 28.0), if enabled { Sense::click() } else { Sense::hover() });
    let hovered = resp.hovered() && enabled;
    let (fill, stroke, ink) = match kind {
        BtnKind::Primary => (
            if hovered { mix(neutral(theme), theme.bg_panel, 0.12) } else { neutral(theme) },
            neutral(theme),
            on_neutral(theme),
        ),
        BtnKind::Danger => (
            if hovered { alpha_c(theme.status_err, 40) } else { theme.bg_surface },
            if hovered { theme.status_err } else { theme.border },
            theme.status_err,
        ),
        BtnKind::Normal => (
            if hovered { theme.bg_hover } else { theme.bg_surface },
            theme.border,
            if enabled { theme.fg_primary } else { alpha_c(theme.fg_muted, 110) },
        ),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(8), fill);
    painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, stroke), StrokeKind::Inside);
    let gc = if galley.is_some() {
        Pos2::new(rect.left() + 15.0, rect.center().y)
    } else {
        rect.center()
    };
    let st = Stroke::new(1.7, ink);
    match glyph {
        Glyph::None => {}
        Glyph::Icon(i) => atlas.paint_tinted(painter, i, Rect::from_center_size(gc, Vec2::splat(14.0)), ink),
        Glyph::Back => {
            painter.line_segment([gc + Vec2::new(1.5, -4.5), gc + Vec2::new(-2.5, 0.0)], st);
            painter.line_segment([gc + Vec2::new(-2.5, 0.0), gc + Vec2::new(1.5, 4.5)], st);
        }
        Glyph::Fwd => {
            painter.line_segment([gc + Vec2::new(-1.5, -4.5), gc + Vec2::new(2.5, 0.0)], st);
            painter.line_segment([gc + Vec2::new(2.5, 0.0), gc + Vec2::new(-1.5, 4.5)], st);
        }
        Glyph::Plus => {
            painter.line_segment([gc + Vec2::new(-5.0, 0.0), gc + Vec2::new(5.0, 0.0)], st);
            painter.line_segment([gc + Vec2::new(0.0, -5.0), gc + Vec2::new(0.0, 5.0)], st);
        }
    }
    if let Some(l) = label {
        let x = if has_glyph { rect.left() + 8.0 + 14.0 + 6.0 } else { rect.left() + 10.0 };
        painter.text(Pos2::new(x, rect.center().y), Align2::LEFT_CENTER, l, font, ink);
    }
    if dropdown {
        let c = Pos2::new(rect.right() - 11.0, rect.center().y);
        painter.line_segment([c + Vec2::new(-3.0, -1.5), c + Vec2::new(0.0, 1.5)], Stroke::new(1.5, ink));
        painter.line_segment([c + Vec2::new(0.0, 1.5), c + Vec2::new(3.0, -1.5)], Stroke::new(1.5, ink));
    }
    let resp = resp.on_hover_text(tip);
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// A row of icon buttons that share one frame (back / forward / up). Returns the clicked one.
fn nav_segments(ui: &mut Ui, atlas: &PixelIconAtlas, segs: &[(Glyph, bool, &str)], theme: &AppTheme) -> Option<usize> {
    const SEG_W: f32 = 25.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(SEG_W * segs.len() as f32, 28.0), Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(rect, CornerRadius::same(8), theme.bg_surface);
    let mut clicked = None;
    for (i, (glyph, enabled, tip)) in segs.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(rect.left() + SEG_W * i as f32, rect.top()), Vec2::new(SEG_W, 28.0));
        let resp = ui.interact(
            r,
            ui.scope_id().with(("ams_nav_seg", i)),
            if *enabled { Sense::click() } else { Sense::hover() },
        );
        let hovered = resp.hovered() && *enabled;
        if hovered {
            let cr = CornerRadius {
                nw: if i == 0 { 8 } else { 0 },
                sw: if i == 0 { 8 } else { 0 },
                ne: if i + 1 == segs.len() { 8 } else { 0 },
                se: if i + 1 == segs.len() { 8 } else { 0 },
            };
            painter.rect_filled(r, cr, theme.bg_hover);
        }
        if i > 0 {
            painter.line_segment(
                [Pos2::new(r.left(), r.top() + 7.0), Pos2::new(r.left(), r.bottom() - 7.0)],
                Stroke::new(1.0, alpha_c(theme.border, 160)),
            );
        }
        let ink = if *enabled { theme.fg_primary } else { alpha_c(theme.fg_muted, 90) };
        let gc = r.center();
        let st = Stroke::new(1.7, ink);
        match glyph {
            Glyph::Back => {
                painter.line_segment([gc + Vec2::new(1.5, -4.5), gc + Vec2::new(-2.5, 0.0)], st);
                painter.line_segment([gc + Vec2::new(-2.5, 0.0), gc + Vec2::new(1.5, 4.5)], st);
            }
            Glyph::Fwd => {
                painter.line_segment([gc + Vec2::new(-1.5, -4.5), gc + Vec2::new(2.5, 0.0)], st);
                painter.line_segment([gc + Vec2::new(2.5, 0.0), gc + Vec2::new(-1.5, 4.5)], st);
            }
            Glyph::Icon(icon) => atlas.paint_tinted(&painter, *icon, Rect::from_center_size(gc, Vec2::splat(14.0)), ink),
            _ => {}
        }
        let resp = resp.on_hover_text(*tip);
        if *enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, theme.border), StrokeKind::Inside);
    clicked
}

/// Framed strip for the selection / clipboard / confirmation messages above the list.
fn bar(ui: &mut Ui, tint: Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(alpha_c(tint, 20))
        .stroke(Stroke::new(1.0, alpha_c(tint, 70)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui);
        });
    ui.add_space(4.0);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Body,
    Footer,
}

fn dlg_button(ui: &mut Ui, label: &str, primary: bool, theme: &AppTheme) -> egui::Response {
    let font = FontId::proportional(12.0);
    let g = ui.painter().layout_no_wrap(label.to_string(), font.clone(), Color32::WHITE);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new((g.size().x + 26.0).max(76.0), 30.0), Sense::click());
    let h = resp.hovered();
    let (fill, stroke, ink) = if primary {
        (if h { mix(neutral(theme), theme.bg_panel, 0.12) } else { neutral(theme) }, neutral(theme), on_neutral(theme))
    } else {
        (if h { theme.bg_hover } else { theme.bg_surface }, theme.border, theme.fg_primary)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    ui.painter().rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, stroke), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font, ink);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A centred dialog over a dimmed window: title + subtitle, body, buttons on the right. `content`
/// is called once for the body and once for the footer. Returns true when the user dismissed it
/// (Esc, the X, or a click outside).
fn dialog_shell(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    subtitle: &str,
    width: f32,
    theme: &AppTheme,
    mut content: impl FnMut(&mut Ui, Part),
) -> bool {
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::NULL.with((id, "dim")))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(150));
            if resp.clicked() {
                close = true;
            }
        });
    egui::Window::new(id)
        .id(egui::Id::NULL.with((id, "win")))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(width, 0.0))
        .frame(
            egui::Frame::new()
                .fill(theme.bg_surface)
                .stroke(Stroke::new(1.0, theme.border))
                .corner_radius(CornerRadius::same(16))
                .shadow(egui::Shadow { offset: [0, 16], blur: 42, spread: 0, color: Color32::from_black_alpha(if theme.is_dark_ui { 160 } else { 54 }) }),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let content_w = (width - 34.0).max(80.0);
            egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(content_w);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width((content_w - 32.0).max(80.0));
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new(title).size(14.5).strong().color(theme.fg_primary));
                        ui.add(egui::Label::new(RichText::new(subtitle).monospace().size(11.0).color(theme.fg_muted)).truncate());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                        let c = r.center();
                        let col = if resp.hovered() { theme.fg_primary } else { theme.fg_muted };
                        let st = Stroke::new(1.6, col);
                        ui.painter().line_segment([c + Vec2::new(-4.5, -4.5), c + Vec2::new(4.5, 4.5)], st);
                        ui.painter().line_segment([c + Vec2::new(-4.5, 4.5), c + Vec2::new(4.5, -4.5)], st);
                        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            close = true;
                        }
                    });
                });
            });
            let (line, _) = ui.allocate_exact_size(Vec2::new((width - 2.0).max(40.0), 1.0), Sense::hover());
            ui.painter().rect_filled(line, CornerRadius::ZERO, theme.border);
            egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.set_width(content_w);
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                content(ui, Part::Body);
            });
            egui::Frame::new()
                .fill(alpha_c(theme.fg_primary, 8))
                .stroke(Stroke::new(1.0, theme.border))
                .corner_radius(CornerRadius { nw: 0, ne: 0, sw: 15, se: 15 })
                .inner_margin(egui::Margin::symmetric(16, 10))
                .show(ui, |ui| {
                    ui.set_width(content_w);
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        content(ui, Part::Footer);
                    });
                });
        });
    close
}

/// What the Files panel shows when there is no server to browse: an icon, a line saying
/// why, and the way to get one.
fn files_empty_state(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    theme: &AppTheme,
    title: &str,
    sub: &str,
    actions: &mut Vec<AppAction>,
) {
    ui.add_space((ui.available_height() * 0.28).clamp(16.0, 120.0));
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
        atlas.paint_colored(ui.painter(), PixelIcon::Sftp, r, alpha_c(theme.fg_muted, 170));
        ui.add_space(10.0);
        ui.label(RichText::new(title).size(13.0).color(theme.fg_primary));
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(RichText::new(sub).size(11.5).color(theme.fg_muted))
                .wrap_mode(egui::TextWrapMode::Wrap),
        );
        ui.add_space(12.0);
        if tool_button(ui, atlas, Glyph::Plus, Some("New SSH session\u{2026}"), false, BtnKind::Primary, true, "Add a server and connect to it", theme).clicked() {
            actions.push(AppAction::OpenSessionEditor(None));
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
        files_empty_state(ui, atlas, theme, "No session open", "Files shows the folders of the focused terminal.", actions);
        return;
    };

    let Some(session) = manager.get_session(sid) else {
        return;
    };

    // SSH sessions and local terminals (Windows drives, or the WSL distro) bring their files.
    if session.sftp().is_none() {
        let (title, sub) = if matches!(session.kind, SessionKind::Ssh { .. }) && matches!(session.status(), SessionStatus::Error(_) | SessionStatus::Exited(_)) {
            ("Disconnected", "Reconnect in the terminal to browse this server's files.")
        } else if matches!(session.kind, SessionKind::Ssh { .. }) {
            ("Connecting to the server\u{2026}", "Its folders appear here as soon as the connection is ready.")
        } else {
            if matches!(session.shell_type, ams_core::ShellType::Wsl(_)) {
                ("WSL files aren't available", "Windows couldn't find this distro's files. Check that WSL is installed and the distro has started.")
            } else {
                ("Files aren't available here", "This terminal reaches another machine through ssh.exe. Open it as an SSH session to browse its files.")
            }
        };
        files_empty_state(ui, atlas, theme, title, sub, actions);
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

    render_files_contents(ui, atlas, state, manager, &session, theme, actions);
}

fn render_files_contents(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    state: &mut SidebarState,
    manager: &Arc<SessionManager>,
    session: &ams_core::SessionHandle,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let sid = session.id.as_str();
    // Path bar
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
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

    // Toolbar: history and navigation, bookmarks, New, upload, filter, view options.
    let host_key = match &session.kind {
        SessionKind::Ssh { host, port, username, .. } => format!("{username}@{host}:{port}"),
        _ => match &session.shell_type {
            ams_core::ShellType::Wsl(distro) => format!("wsl:{distro}"),
            ams_core::ShellType::PosixSsh => String::new(),
            _ => "local".to_string(),
        },
    };
    ui.add_space(8.0);
    let toolbar_width = ui.available_width();
    let split_toolbar = toolbar_width < 360.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let normal = BtnKind::Normal;
        // Back / forward / up as one segmented control: one unit, less border noise.
        let nav = nav_segments(
            ui,
            atlas,
            &[
                (Glyph::Back, state.sftp.history.can_back(), "Back"),
                (Glyph::Fwd, state.sftp.history.can_forward(), "Forward"),
                (Glyph::Icon(PixelIcon::FileParent), state.sftp.current_path != "/", "Parent folder"),
            ],
            theme,
        );
        let target = match nav {
            Some(0) => state.sftp.history.back(),
            Some(1) => state.sftp.history.forward(),
            Some(_) => Some(parent_posix_path(&state.sftp.current_path)),
            None => None,
        };
        if let Some(p) = target {
            actions.push(AppAction::SftpNavigate { session_id: sid.to_string(), path: p });
        }
        // Places: bookmarks of this server and the folders visited lately.
        let bookmarked = manager.settings().sftp_bookmarks.get(&host_key).is_some_and(|v| v.contains(&state.sftp.current_path));
        let places = tool_button(
            ui,
            atlas,
            Glyph::Icon(if bookmarked { PixelIcon::StarFilled } else { PixelIcon::StarOutline }),
            None,
            false,
            normal,
            true,
            "Bookmarks and recent folders",
            theme,
        );
        egui::Popup::menu(&places).show(|ui| {
            ui.set_min_width(240.0);
            let cur = state.sftp.current_path.clone();
            if menu_row(
                ui,
                if bookmarked { "Remove this folder from bookmarks" } else { "Bookmark this folder" },
                &cur,
                theme,
            ) {
                actions.push(AppAction::SftpToggleBookmark { host: host_key.clone(), path: cur });
                ui.close();
            }
            let marks = manager.settings().sftp_bookmarks.get(&host_key).cloned().unwrap_or_default();
            if !marks.is_empty() {
                crate::menu::divider(ui, theme);
                crate::menu::section(ui, "Bookmarks", theme);
                for m in marks {
                    let row = crate::menu::row(ui, &m, crate::menu::Opts { icon: Some((atlas, PixelIcon::StarFilled)), ..Default::default() }, theme)
                        .on_hover_text("Ctrl+click: the terminal goes there too");
                    if row.clicked() {
                        if ui.input(|i| i.modifiers.command) {
                            actions.push(AppAction::SftpCdTerminal { session_id: sid.to_string(), path: m.clone() });
                        }
                        actions.push(AppAction::SftpNavigate { session_id: sid.to_string(), path: m });
                        ui.close();
                    }
                }
            }
            let recent = state.sftp.history.recent(8);
            if !recent.is_empty() {
                crate::menu::divider(ui, theme);
                crate::menu::section(ui, "Recent", theme);
                for r in recent {
                    let row = crate::menu::row(ui, &r, crate::menu::Opts { indent: true, ..Default::default() }, theme)
                        .on_hover_text("Ctrl+click: the terminal goes there too");
                    if row.clicked() {
                        if ui.input(|i| i.modifiers.command) {
                            actions.push(AppAction::SftpCdTerminal { session_id: sid.to_string(), path: r.clone() });
                        }
                        actions.push(AppAction::SftpNavigate { session_id: sid.to_string(), path: r });
                        ui.close();
                    }
                }
            }
        });
        // New: folder, file, or upload (subtle bordered button).
        let compact = toolbar_width < 205.0;
        let new_btn = tool_button(ui, atlas, Glyph::Plus, (!compact).then_some("New"), !compact, BtnKind::Normal, true, "New folder or file, or upload here", theme);
        egui::Popup::menu(&new_btn).show(|ui| {
            use crate::menu;
            ui.set_min_width(200.0);
            if menu::item(ui, "New folder…", None, theme) {
                state.sftp.new_entry = Some((true, String::new()));
                ui.close();
            }
            if menu::item(ui, "New empty file…", None, theme) {
                state.sftp.new_entry = Some((false, String::new()));
                ui.close();
            }
            menu::divider(ui, theme);
            if menu::item(ui, "Upload files…", None, theme) {
                actions.push(AppAction::SftpOp {
                    session_id: sid.to_string(),
                    op: SftpOp::Upload { remote_dir: state.sftp.current_path.clone(), folder: false },
                });
                ui.close();
            }
            if menu::item(ui, "Upload folder…", None, theme) {
                actions.push(AppAction::SftpOp {
                    session_id: sid.to_string(),
                    op: SftpOp::Upload { remote_dir: state.sftp.current_path.clone(), folder: true },
                });
                ui.close();
            }
            ui.add_space(2.0);
            ui.label(RichText::new("  Or drop files here from Explorer").size(10.5).color(theme.fg_muted));
        });
        // Filter + remote folder search toggle + view options.
        if split_toolbar { ui.end_row(); }
        let busy = state.sftp.loading || state.sftp.remote_search.searching;
        let reserve = 2.0 * (28.0 + 8.0) + if busy { 26.0 } else { 0.0 };
        let w = (ui.available_size_before_wrap().x - reserve - 18.0).max(40.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.sftp.filter)
                .hint_text("Filter…")
                .desired_width(w)
                .min_size(Vec2::new(w, 28.0))
                .align(egui::Align2::LEFT_CENTER)
                .margin(egui::Margin::symmetric(8, 0)),
        );
        let search_kind = if state.sftp.remote_search.open { BtnKind::Primary } else { BtnKind::Normal };
        if tool_button(ui, atlas, Glyph::Icon(PixelIcon::Search), None, false, search_kind, true, "Search files & content inside folder (grep / find)", theme).clicked() {
            state.sftp.remote_search.open = !state.sftp.remote_search.open;
            if state.sftp.remote_search.open {
                state.sftp.remote_search.focus_input = true;
            }
        }
        let gear = tool_button(ui, atlas, Glyph::Icon(PixelIcon::Settings), None, false, normal, true, "View options", theme);
        let cur_settings = manager.settings();
        egui::Popup::menu(&gear)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                use crate::menu;
                ui.set_min_width(245.0);
                if menu::check(ui, "Follow the terminal's folder", cur_settings.sftp_follow_terminal, theme) {
                    actions.push(AppAction::SetSftpFollowTerminal(!cur_settings.sftp_follow_terminal));
                }
                if menu::row(ui, "Show hidden files", menu::Opts { checked: !state.sftp.hide_hidden, ..Default::default() }, theme)
                    .on_hover_text("Names that start with a dot")
                    .clicked()
                {
                    state.sftp.hide_hidden = !state.sftp.hide_hidden;
                }
                let select_mode = state.sftp.select_mode || !state.sftp.selected.is_empty();
                if menu::row(ui, "Select multiple", menu::Opts { checked: select_mode, ..Default::default() }, theme)
                    .on_hover_text("Show checkboxes to pick several files")
                    .clicked()
                {
                    state.sftp.select_mode = !select_mode;
                    if select_mode {
                        state.sftp.selected.clear();
                        state.sftp.sel_anchor = None;
                    }
                }
                menu::divider(ui, theme);
                menu::section(ui, "Appearance", theme);
                for d in [ams_core::ExplorerDensity::Compact, ams_core::ExplorerDensity::Comfortable] {
                    if menu::check(ui, &format!("{} rows", d.label()), cur_settings.explorer_density == d, theme) {
                        actions.push(AppAction::SetExplorerDensity(d));
                    }
                }
                if menu::check(ui, "Monospace filenames", cur_settings.explorer_mono_names, theme) {
                    actions.push(AppAction::SetExplorerMonoNames(!cur_settings.explorer_mono_names));
                }
                {
                    let r = menu::row(ui, "Font size", menu::Opts::default(), theme);
                    let rr = r.rect;
                    let minus = Rect::from_center_size(Pos2::new(rr.right() - 74.0, rr.center().y), Vec2::splat(20.0));
                    let plus = Rect::from_center_size(Pos2::new(rr.right() - 16.0, rr.center().y), Vec2::splat(20.0));
                    ui.painter().text(
                        Pos2::new(rr.right() - 45.0, rr.center().y),
                        Align2::CENTER_CENTER,
                        format!("{:.1}", cur_settings.explorer_font_size),
                        FontId::monospace(11.0),
                        theme.fg_primary,
                    );
                    for (rect, txt, d) in [(minus, "−", -0.5f32), (plus, "+", 0.5)] {
                        let b = ui.interact(rect, r.id.with(txt), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                        if b.hovered() {
                            ui.painter().rect_filled(rect, CornerRadius::same(5), theme.bg_surface);
                        }
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, txt, FontId::proportional(13.0), theme.fg_primary);
                        if b.clicked() {
                            actions.push(AppAction::AdjustExplorerFontSize(d));
                        }
                    }
                }
                if let Some(cwd) = session.detected_cwd() {
                    menu::divider(ui, theme);
                    if menu::row(ui, "Go to the terminal's folder now", menu::Opts::default(), theme)
                        .on_hover_text(cwd)
                        .clicked()
                    {
                        actions.push(AppAction::SftpSyncToTerminal(sid.to_string()));
                        ui.close();
                    }
                }
            });
        if busy {
            ui.add(egui::Spinner::new().size(16.0));
        }
    });
    ui.add_space(8.0);

    // Remote folder search strip (grep / find inside current_path).
    if state.sftp.remote_search.open {
        let mut run_search = false;
        let mut close_search = false;
        bar(ui, neutral(theme), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 8.0);
                for (mode, lbl) in [
                    (RemoteSearchMode::Content, "Content"),
                    (RemoteSearchMode::Files, "Files"),
                ] {
                    if ui.selectable_label(state.sftp.remote_search.mode == mode, lbl).clicked()
                        && state.sftp.remote_search.mode != mode
                    {
                        state.sftp.remote_search.mode = mode;
                        if !state.sftp.remote_search.query.trim().is_empty() {
                            run_search = true;
                        }
                    }
                }
                if ui.available_size_before_wrap().x < 136.0 { ui.end_row(); }
                let rs_w = (ui.available_size_before_wrap().x - 90.0).max(40.0);
                let hint = match state.sftp.remote_search.mode {
                    RemoteSearchMode::Content => "grep text in folder…",
                    RemoteSearchMode::Files => "find filename (*glob*)…",
                };
                let r = ui.add(
                    egui::TextEdit::singleline(&mut state.sftp.remote_search.query)
                        .hint_text(hint)
                        .desired_width(rs_w)
                        .min_size(Vec2::new(rs_w, 26.0))
                        .align(egui::Align2::LEFT_CENTER),
                );
                if state.sftp.remote_search.focus_input {
                    r.request_focus();
                    state.sftp.remote_search.focus_input = false;
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    run_search = true;
                }
                if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close_search = true;
                }
                if tool_button(
                    ui,
                    atlas,
                    Glyph::None,
                    Some("Go"),
                    false,
                    BtnKind::Normal,
                    !state.sftp.remote_search.query.trim().is_empty(),
                    "Run search (Enter)",
                    theme,
                )
                .clicked()
                {
                    run_search = true;
                }
                if tool_button(ui, atlas, Glyph::Icon(PixelIcon::Close), None, false, BtnKind::Normal, true, "Close search", theme).clicked() {
                    close_search = true;
                }
            });
            if let Some(ref err) = state.sftp.remote_search.error {
                ui.colored_label(theme.status_err, RichText::new(err).size(11.0));
            }
        });
        if close_search {
            state.sftp.remote_search.open = false;
        } else if run_search && !state.sftp.remote_search.query.trim().is_empty() {
            actions.push(AppAction::SftpRemoteSearch {
                session_id: sid.to_string(),
                dir: state.sftp.current_path.clone(),
                query: state.sftp.remote_search.query.trim().to_string(),
                mode: state.sftp.remote_search.mode,
            });
        }
    }

    // New file / folder: name it right here.
    if let Some((is_folder, name)) = state.sftp.new_entry.as_mut() {
        let mut outcome: Option<bool> = None;
        let folder = *is_folder;
        bar(ui, neutral(theme), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let narrow = ui.available_width() < 245.0;
                if !narrow { ui.label(RichText::new(if folder { "New folder" } else { "New file" }).size(11.5).color(theme.fg_muted)); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tool_button(ui, atlas, Glyph::None, Some(if narrow { "×" } else { "Cancel" }), false, BtnKind::Normal, true, "Cancel (Esc)", theme).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        outcome = Some(false);
                    }
                    let create = tool_button(ui, atlas, Glyph::None, Some(if narrow { "✓" } else { "Create" }), false, BtnKind::Primary, true, "Create (Enter)", theme).clicked();
                    let r = ui.add(
                        egui::TextEdit::singleline(name)
                            .hint_text(if folder { "folder name" } else { "file name" })
                            .desired_width(ui.available_width())
                            .min_size(Vec2::new(40.0, 28.0))
                            .align(egui::Align2::LEFT_CENTER),
                    );
                    if !r.has_focus() && !r.lost_focus() {
                        r.request_focus();
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if create || enter {
                        outcome = Some(true);
                    }
                });
            });
        });
        if let Some(ok) = outcome {
            if let Some((folder, name)) = state.sftp.new_entry.take()
                && ok
            {
                let name = name.trim().to_string();
                if !name.is_empty() && !name.contains('/') {
                    let path = join_posix_path(&state.sftp.current_path, &name);
                    actions.push(if folder {
                        AppAction::SftpMkdir { session_id: sid.to_string(), path }
                    } else {
                        AppAction::SftpOp { session_id: sid.to_string(), op: SftpOp::NewFile { path } }
                    });
                }
            }
        }
    }

    if let Some(ref err) = state.sftp.error
        && !err.is_empty()
    {
        ui.colored_label(theme.status_err, RichText::new(err).size(11.5));
    }

    // Rename: an inline field under the toolbar.
    if state.sftp.renaming.is_some() {
        let mut outcome: Option<bool> = None;
        if let Some((_, buf)) = state.sftp.renaming.as_mut() {
            bar(ui, neutral(theme), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let narrow = ui.available_width() < 245.0;
                    if !narrow { ui.label(RichText::new("Rename").size(11.5).color(theme.fg_muted)); }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if tool_button(ui, atlas, Glyph::None, Some(if narrow { "×" } else { "Cancel" }), false, BtnKind::Normal, true, "Cancel (Esc)", theme).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            outcome = Some(false);
                        }
                        let ok = tool_button(ui, atlas, Glyph::None, Some(if narrow { "✓" } else { "Rename" }), false, BtnKind::Primary, true, "Rename (Enter)", theme).clicked();
                        let r = ui.add(
                            egui::TextEdit::singleline(buf)
                                .desired_width(ui.available_width())
                                .min_size(Vec2::new(40.0, 28.0))
                                .align(egui::Align2::LEFT_CENTER),
                        );
                        if !r.has_focus() && !r.lost_focus() {
                            r.request_focus();
                        }
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ok || enter {
                            outcome = Some(true);
                        }
                    });
                });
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

    ui.separator();

    // Esc leaves selection mode when no inline input or dialog is open.
    if (state.sftp.select_mode || !state.sftp.selected.is_empty())
        && state.sftp.new_entry.is_none()
        && state.sftp.renaming.is_none()
        && state.sftp.chmod.is_none()
        && state.sftp.props.is_none()
        && ui.input(|i| i.key_pressed(egui::Key::Escape))
    {
        state.sftp.select_mode = false;
        state.sftp.selected.clear();
        state.sftp.sel_anchor = None;
    }

    let show_search_results = state.sftp.remote_search.open
        && (state.sftp.remote_search.searching
            || !state.sftp.remote_search.results.is_empty());
    if show_search_results {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if state.sftp.remote_search.searching {
                    "Searching folder…".to_string()
                } else {
                    format!("{} result(s)", state.sftp.remote_search.results.len())
                })
                .size(11.0)
                .color(theme.fg_muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Folder view").clicked() {
                    state.sftp.remote_search.results.clear();
                    state.sftp.remote_search.open = false;
                }
            });
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt("sftp_remote_search_results")
            .show(ui, |ui| {
                if state.sftp.remote_search.results.is_empty() && state.sftp.remote_search.searching {
                    ui.add_space(6.0);
                    ui.label(RichText::new("Running search on remote host…").size(11.5).color(theme.fg_muted));
                }
                for hit in &state.sftp.remote_search.results {
                    let fname = hit.path.rsplit('/').next().unwrap_or(&hit.path).to_string();
                    let row_h = if hit.preview.is_empty() { 26.0 } else { 38.0 };
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, CornerRadius::same(7), theme.bg_hover);
                    }
                    let top_y = if hit.preview.is_empty() { rect.center().y } else { rect.top() + 11.0 };
                    let title = if let Some(ln) = hit.line {
                        format!("{} :{}", hit.rel_path, ln)
                    } else {
                        hit.rel_path.clone()
                    };
                    paint_text_left(
                        ui.painter(),
                        rect.left() + 8.0,
                        top_y,
                        (rect.width() - 16.0).max(40.0),
                        &title,
                        FontId::proportional(12.0),
                        theme.fg_primary,
                    );
                    if !hit.preview.is_empty() {
                        paint_text_left(
                            ui.painter(),
                            rect.left() + 12.0,
                            rect.top() + 26.0,
                            (rect.width() - 20.0).max(40.0),
                            &hit.preview,
                            FontId::monospace(10.5),
                            theme.fg_muted,
                        );
                    }
                    if resp.clicked() {
                        if let Some(line) = hit.line {
                            actions.push(AppAction::SftpOpenAtLine {
                                session_id: sid.to_string(),
                                remote_path: hit.path.clone(),
                                file_name: fname,
                                line,
                            });
                        } else {
                            actions.push(AppAction::SftpOpenPreview {
                                session_id: sid.to_string(),
                                remote_path: hit.path.clone(),
                                file_name: fname,
                            });
                        }
                    }
                }
            });
        sftp_dialogs(ui.ctx(), state, sid, theme, actions);
        return;
    }

    // Borrowed out of the state for the frame (put back below) instead of cloned every frame.
    let mut entries = std::mem::take(&mut state.sftp.entries);
    state.sftp.selected.retain(|p| entries.iter().any(|e| &e.path == p));
    let in_select_mode = state.sftp.select_mode || !state.sftp.selected.is_empty();
    let cur_settings = manager.settings();
    let row_height = cur_settings.explorer_density.row_height();
    let name_font_size = cur_settings.explorer_font_size.clamp(10.5, 16.0);
    let name_font = if cur_settings.explorer_mono_names {
        FontId::monospace(name_font_size)
    } else {
        FontId::proportional(name_font_size)
    };

    // Table sub-header: click a column to sort by it.
    let (header_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    let show_date = header_rect.width() > 380.0;
    let show_size = header_rect.width() >= 244.0;
    {
        let reserved = ROW_TRIGGER_SIZE * 2.0 + 6.0;
        let size_right = header_rect.right() - reserved;
        let mut head = |ui: &mut Ui, key: SortKey, label: &str, rect: Rect, align: Align2, anchor: Pos2| {
            let r = ui
                .interact(rect, ui.scope_id().with(("sftp_sort", label)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let active = state.sftp.sort == key;
            let text = if active {
                format!("{label} {}", if state.sftp.sort_desc { "▼" } else { "▲" })
            } else {
                label.to_string()
            };
            ui.painter().text(
                anchor,
                align,
                text,
                FontId::proportional(10.0),
                if active || r.hovered() { theme.fg_primary } else { theme.fg_muted },
            );
            if r.clicked() {
                if active {
                    state.sftp.sort_desc = !state.sftp.sort_desc;
                } else {
                    state.sftp.sort = key;
                    state.sftp.sort_desc = key != SortKey::Name;
                }
                crate::sftp_view::sort_entries(&mut entries, state.sftp.sort, state.sftp.sort_desc);
            }
        };
        let y = header_rect.center().y;
        let name_x = if in_select_mode { 44.0 } else { 28.0 };
        let name_r = Rect::from_min_size(Pos2::new(header_rect.left() + name_x - 4.0, header_rect.top()), Vec2::new(60.0, 18.0));
        head(ui, SortKey::Name, "Name", name_r, Align2::LEFT_CENTER, Pos2::new(header_rect.left() + name_x, y));
        let size_r = Rect::from_min_max(Pos2::new(size_right - 56.0, header_rect.top()), Pos2::new(size_right + 6.0, header_rect.bottom()));
        if show_size {
            head(ui, SortKey::Size, "Size", size_r, Align2::RIGHT_CENTER, Pos2::new(size_right, y));
        }
        if show_date {
            let date_right = size_right - 66.0;
            let date_r = Rect::from_min_max(Pos2::new(date_right - 100.0, header_rect.top()), Pos2::new(date_right + 4.0, header_rect.bottom()));
            head(ui, SortKey::Modified, "Modified", date_r, Align2::RIGHT_CENTER, Pos2::new(date_right, y));
        }
    }
    ui.painter().line_segment(
        [Pos2::new(header_rect.left(), header_rect.bottom() - 0.5), Pos2::new(header_rect.right(), header_rect.bottom() - 0.5)],
        Stroke::new(1.0, theme.border),
    );

    let file_filter = state.sftp.filter.trim().to_lowercase();
    let hide_hidden = state.sftp.hide_hidden;
    let cur_dir = state.sftp.current_path.clone();
    let mut row_rects: Vec<(String, Rect)> = Vec::new();
    let mut ghost: Option<Pos2> = None;
    let mut hovered_entry: Option<ams_core::SftpEntry> = None;

    // Keyboard navigation when the Files panel holds focus (and no inline editor/modal is active).
    let modal_open = state.sftp.new_entry.is_some()
        || state.sftp.renaming.is_some()
        || state.sftp.chmod.is_some()
        || state.sftp.props.is_some()
        || state.sftp_editing_path
        || state.sftp.remote_search.open;
    let visible_indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry.name == ".."
                || ((file_filter.is_empty() || entry.name.to_lowercase().contains(&file_filter))
                    && !(hide_hidden && crate::sftp_view::is_hidden(entry)))
        })
        .map(|(i, _)| i)
        .collect();
    let nav_indices: Vec<usize> = visible_indices
        .iter()
        .copied()
        .filter(|&i| entries[i].name != "..")
        .collect();
    if state.sftp.has_focus && !modal_open && !ui.ctx().egui_wants_keyboard_input() {
        let cur_nav_pos = state
            .sftp
            .focused_entry
            .as_deref()
            .and_then(|name| nav_indices.iter().position(|&i| entries[i].name == name));
        let (down, up, enter, backspace, f2, del, ctrl_c, ctrl_x, ctrl_v, esc) =
            ui.input_mut(|i| {
                let m = i.modifiers;
                (
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::F2),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Delete),
                    m.command && i.consume_key(egui::Modifiers::COMMAND, egui::Key::C),
                    m.command && i.consume_key(egui::Modifiers::COMMAND, egui::Key::X),
                    m.command && i.consume_key(egui::Modifiers::COMMAND, egui::Key::V),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
                )
            });
        if down && !nav_indices.is_empty() {
            let next_pos = match cur_nav_pos {
                Some(p) => (p + 1).min(nav_indices.len() - 1),
                None => 0,
            };
            state.sftp.focused_entry = Some(entries[nav_indices[next_pos]].name.clone());
            state.sftp.scroll_to_focused = true;
        } else if up && !nav_indices.is_empty() {
            let next_pos = match cur_nav_pos {
                Some(p) => p.saturating_sub(1),
                None => nav_indices.len() - 1,
            };
            state.sftp.focused_entry = Some(entries[nav_indices[next_pos]].name.clone());
            state.sftp.scroll_to_focused = true;
        } else if enter && let Some(pos) = cur_nav_pos {
            let e = &entries[nav_indices[pos]];
            if e.is_dir {
                actions.push(AppAction::SftpNavigate {
                    session_id: sid.to_string(),
                    path: e.path.clone(),
                });
            } else {
                actions.push(AppAction::SftpOpenPreview {
                    session_id: sid.to_string(),
                    remote_path: e.path.clone(),
                    file_name: e.name.clone(),
                });
            }
        } else if backspace {
            actions.push(AppAction::SftpNavigate {
                session_id: sid.to_string(),
                path: parent_posix_path(&cur_dir),
            });
        } else if f2 && let Some(pos) = cur_nav_pos {
            let e = &entries[nav_indices[pos]];
            state.sftp.renaming = Some((e.path.clone(), e.name.clone()));
        } else if del {
            if !state.sftp.selected.is_empty() {
                let items: Vec<(String, bool)> = entries
                    .iter()
                    .filter(|e| state.sftp.selected.contains(&e.path))
                    .map(|e| (e.path.clone(), e.is_dir))
                    .collect();
                if !items.is_empty() {
                    state.sftp.pending_delete_many = Some(items);
                }
            } else if let Some(pos) = cur_nav_pos {
                let e = &entries[nav_indices[pos]];
                state.sftp.pending_delete = Some((e.path.clone(), e.is_dir));
            }
        } else if ctrl_c || ctrl_x {
            let items: Vec<(String, bool)> = if !state.sftp.selected.is_empty() {
                entries
                    .iter()
                    .filter(|e| state.sftp.selected.contains(&e.path))
                    .map(|e| (e.path.clone(), e.is_dir))
                    .collect()
            } else if let Some(pos) = cur_nav_pos {
                let e = &entries[nav_indices[pos]];
                vec![(e.path.clone(), e.is_dir)]
            } else {
                Vec::new()
            };
            if !items.is_empty() {
                state.sftp.clipboard = Some((items, ctrl_x));
            }
        } else if ctrl_v && let Some((items, cut)) = state.sftp.clipboard.take() {
            actions.push(AppAction::SftpOp {
                session_id: sid.to_string(),
                op: if cut {
                    SftpOp::Move {
                        items: items.into_iter().map(|(p, _)| p).collect(),
                        to_dir: cur_dir.clone(),
                    }
                } else {
                    SftpOp::Copy {
                        items,
                        to_dir: cur_dir.clone(),
                    }
                },
            });
        } else if esc {
            if in_select_mode {
                state.sftp.select_mode = false;
                state.sftp.selected.clear();
                state.sftp.sel_anchor = None;
            } else {
                state.sftp.has_focus = false;
            }
        }
    }

    // Reserve footer space synchronously via bottom-up layout so the file list never shifts.
    let area_rect = ui.available_rect_before_wrap();
    let focused_entry_fallback = state
        .sftp
        .focused_entry
        .as_deref()
        .and_then(|name| entries.iter().find(|e| e.name != ".." && e.name == name))
        .cloned();
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(area_rect)
            .layout(egui::Layout::bottom_up(egui::Align::LEFT)),
        |ui| {
            // Non-invasive 1-line details footer (will reflect the last frame's hovered entry or focused entry).
            let footer_target_id = egui::Id::NULL.with(("sftp_footer_hover", sid));
            let prev_hover: Option<ams_core::SftpEntry> =
                ui.data(|d| d.get_temp::<Option<ams_core::SftpEntry>>(footer_target_id)).flatten();
            let detail_entry = prev_hover.or(focused_entry_fallback);
            if detail_entry.is_some() || area_rect.height() >= 84.0 {
                // Nothing hovered: the keyboard hints only matter while the list has focus;
                // otherwise a short summary of the folder is more useful.
                let footer_text = detail_entry.as_ref().map(format_entry_footer).unwrap_or_else(|| {
                    if state.sftp.has_focus {
                        "↑↓ navigate · Enter open · F2 rename · Del delete".to_string()
                    } else {
                        let (dirs, files) = entries
                            .iter()
                            .filter(|e| e.name != "..")
                            .fold((0usize, 0usize), |(d, f), e| if e.is_dir { (d + 1, f) } else { (d, f + 1) });
                        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
                        match (dirs, files) {
                            (0, 0) => "Empty folder".to_string(),
                            (0, f) => plural(f, "file", "files"),
                            (d, 0) => plural(d, "folder", "folders"),
                            (d, f) => format!("{} · {}", plural(d, "folder", "folders"), plural(f, "file", "files")),
                        }
                    }
                });
                let (footer_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
                ui.painter().rect_filled(footer_rect, CornerRadius::same(6), theme.bg_panel);
                ui.painter().rect_stroke(footer_rect, CornerRadius::same(6), Stroke::new(1.0, theme.border), StrokeKind::Inside);
                paint_text_left(
                    ui.painter(),
                    footer_rect.left() + 8.0,
                    footer_rect.center().y,
                    (footer_rect.width() - 16.0).max(20.0),
                    &footer_text,
                    FontId::monospace(10.5),
                    theme.fg_muted,
                );
                ui.add_space(3.0);
            }
            if let Some((items, cut)) = state.sftp.clipboard.clone() {
                bar(ui, neutral(theme), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                        ui.label(
                            RichText::new(format!("{} {} item(s) here?", if cut { "Move" } else { "Copy" }, items.len()))
                                .size(12.0)
                                .strong()
                                .color(theme.fg_primary),
                        );
                        if tool_button(ui, atlas, Glyph::None, Some("Paste here"), false, BtnKind::Primary, true, "Into the folder that is open", theme).clicked() {
                            let to_dir = state.sftp.current_path.clone();
                            actions.push(AppAction::SftpOp {
                                session_id: sid.to_string(),
                                op: if cut {
                                    SftpOp::Move { items: items.iter().map(|(p, _)| p.clone()).collect(), to_dir }
                                } else {
                                    SftpOp::Copy { items: items.clone(), to_dir }
                                },
                            });
                            state.sftp.clipboard = None;
                        }
                        if tool_button(ui, atlas, Glyph::None, Some("Cancel"), false, BtnKind::Normal, true, "Forget what was cut or copied", theme).clicked() {
                            state.sftp.clipboard = None;
                        }
                    });
                });
            }

            if let Some((items, to_dir)) = state.sftp.pending_move.clone() {
                let name_of = |p: &str| p.trim_end_matches('/').rsplit(['/', '\\']).next().unwrap_or(p).to_string();
                let what = if items.len() == 1 {
                    format!("\"{}\"", name_of(&items[0]))
                } else {
                    format!("{} items", items.len())
                };
                bar(ui, neutral(theme), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        ui.label(
                            RichText::new(format!("Move {what} into \"{}\"?", name_of(&to_dir)))
                                .size(11.5)
                                .color(theme.fg_primary),
                        )
                        .on_hover_text(format!("{}\n→ {to_dir}", items.join("\n")));
                        let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        if tool_button(ui, atlas, Glyph::None, Some("Move"), false, BtnKind::Primary, true, "Move them there", theme).clicked() {
                            actions.push(AppAction::SftpOp {
                                session_id: sid.to_string(),
                                op: SftpOp::Move { items: items.clone(), to_dir: to_dir.clone() },
                            });
                            state.sftp.selected.clear();
                            state.sftp.select_mode = false;
                            state.sftp.pending_move = None;
                        } else if tool_button(ui, atlas, Glyph::None, Some("Cancel"), false, BtnKind::Normal, true, "Leave them where they are (Esc)", theme).clicked() || cancel {
                            state.sftp.pending_move = None;
                        }
                    });
                });
            } else if let Some((del_path, is_dir)) = state.sftp.pending_delete.clone() {
                bar(ui, theme.status_warn, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        ui.label(
                            RichText::new(if is_dir {
                                format!("Delete {del_path} and everything in it?")
                            } else {
                                format!("Delete {del_path}?")
                            })
                            .size(11.5)
                            .color(theme.fg_primary),
                        );
                        if tool_button(ui, atlas, Glyph::None, Some("Delete"), false, BtnKind::Danger, true, "Confirm", theme).clicked() {
                            actions.push(AppAction::SftpOp {
                                session_id: sid.to_string(),
                                op: SftpOp::Delete { items: vec![(del_path.clone(), is_dir)] },
                            });
                            state.sftp.pending_delete = None;
                        }
                        if tool_button(ui, atlas, Glyph::None, Some("Cancel"), false, BtnKind::Normal, true, "Keep it", theme).clicked() {
                            state.sftp.pending_delete = None;
                        }
                    });
                });
            } else if let Some(items) = state.sftp.pending_delete_many.clone() {
                bar(ui, theme.status_warn, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        ui.label(
                            RichText::new(format!("Delete {} items (folders with everything inside)?", items.len()))
                                .size(11.5)
                                .color(theme.fg_primary),
                        );
                        if tool_button(ui, atlas, Glyph::None, Some("Delete"), false, BtnKind::Danger, true, "Confirm", theme).clicked() {
                            actions.push(AppAction::SftpOp { session_id: sid.to_string(), op: SftpOp::Delete { items: items.clone() } });
                            state.sftp.selected.clear();
                            state.sftp.sel_anchor = None;
                            state.sftp.select_mode = false;
                            state.sftp.pending_delete_many = None;
                        } else if tool_button(ui, atlas, Glyph::None, Some("Cancel"), false, BtnKind::Normal, true, "Keep them", theme).clicked() {
                            state.sftp.pending_delete_many = None;
                        }
                    });
                });
            } else if in_select_mode {
                let sel_n = state.sftp.selected.len();
                let picked: Vec<_> = entries.iter().filter(|e| state.sftp.selected.contains(&e.path)).cloned().collect();
                bar(ui, neutral(theme), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        paint_check(ui.painter(), Rect::from_center_size(r.center(), Vec2::splat(16.0)), sel_n > 0, theme);
                        ui.label(
                            RichText::new(if sel_n > 0 { format!("{sel_n} selected") } else { "Select files".to_string() })
                                .size(12.0)
                                .strong()
                                .color(theme.fg_primary),
                        );
                        ui.add_space(4.0);
                        if sel_n > 0 {
                            if tool_button(ui, atlas, Glyph::Icon(PixelIcon::Download), Some("Download"), false, BtnKind::Normal, true, "Download the selection (folders too) into a folder you choose", theme).clicked() {
                                actions.push(AppAction::SftpOp {
                                    session_id: sid.to_string(),
                                    op: SftpOp::Download { items: picked.iter().map(|e| (e.path.clone(), e.name.clone(), e.is_dir)).collect() },
                                });
                            }
                            if tool_button(ui, atlas, Glyph::None, Some("Cut"), false, BtnKind::Normal, true, "Then open a folder and press Paste", theme).clicked() {
                                state.sftp.clipboard = Some((picked.iter().map(|e| (e.path.clone(), e.is_dir)).collect(), true));
                            }
                            if tool_button(ui, atlas, Glyph::Icon(PixelIcon::Copy), Some("Copy"), false, BtnKind::Normal, true, "Then open a folder and press Paste", theme).clicked() {
                                state.sftp.clipboard = Some((picked.iter().map(|e| (e.path.clone(), e.is_dir)).collect(), false));
                            }
                            if tool_button(ui, atlas, Glyph::Icon(PixelIcon::Trash), Some("Delete"), false, BtnKind::Danger, true, "Delete everything selected", theme).clicked() {
                                state.sftp.pending_delete_many = Some(picked.iter().map(|e| (e.path.clone(), e.is_dir)).collect());
                            }
                        }
                        if tool_button(ui, atlas, Glyph::Icon(PixelIcon::Close), None, false, BtnKind::Normal, true, "Exit selection mode (Esc)", theme).clicked() {
                            state.sftp.selected.clear();
                            state.sftp.sel_anchor = None;
                            state.sftp.select_mode = false;
                        }
                    });
                });
            }

            let list_rect = ui.available_rect_before_wrap();
            if list_rect.height() > 8.0 {
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(list_rect)
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    |ui| {
                        ui.set_clip_rect(list_rect);
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .id_salt("sftp_file_list")
                            .show(ui, |ui| {
                                let visible: Vec<_> = entries
                                    .iter()
                                    .filter(|entry| {
                                        entry.name == ".."
                                            || ((file_filter.is_empty() || entry.name.to_lowercase().contains(&file_filter))
                                                && !(hide_hidden && crate::sftp_view::is_hidden(entry)))
                                    })
                                    .collect();
                                let order: Vec<String> = visible.iter().filter(|e| e.name != "..").map(|e| e.path.clone()).collect();
                                if visible.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new("No files match this filter.").size(11.5).color(theme.fg_muted));
                                }
                                let mods = ui.input(|i| i.modifiers);
                                let scroll_to_focused = state.sftp.scroll_to_focused;
                                for entry in visible {
                                    let (row_id, rect) = ui.allocate_space(Vec2::new(ui.available_width(), row_height));
                                    if entry.name != ".." {
                                        row_rects.push((entry.path.clone(), rect));
                                    }
                                    let is_focused_row = state.sftp.has_focus
                                        && entry.name != ".."
                                        && state.sftp.focused_entry.as_deref() == Some(entry.name.as_str());
                                    if is_focused_row && scroll_to_focused {
                                        ui.scroll_to_rect(rect, Some(egui::Align::Center));
                                        state.sftp.scroll_to_focused = false;
                                    }
                                    // Rows scrolled out of view cost nothing: big folders stay smooth.
                                    if !ui.is_rect_visible(rect) {
                                        continue;
                                    }
                                    let response = ui.interact(rect, row_id, Sense::click_and_drag());
                                    let dragging_any = ui.input(|i| i.pointer.any_down());
                                    let response = response.on_hover_cursor(CursorIcon::PointingHand);
                                    // `contains_pointer`, not `hovered`: the row's own buttons sit on top and would steal
                                    // hover, making them vanish as soon as the pointer reaches them.
                                    let row_hovered = response.contains_pointer();
                                    if row_hovered && entry.name != ".." {
                                        hovered_entry = Some(entry.clone());
                                    }
                                    let is_selected = state.sftp.selected.contains(&entry.path);
                                    let rr = CornerRadius::same(8);
                                    let drop_target = entry.is_dir
                                        && response.dnd_hover_payload::<Vec<String>>().is_some_and(|p| !p.contains(&entry.path));
                                    if drop_target {
                                        ui.painter().rect_filled(rect, rr, alpha_c(neutral(theme), 36));
                                        ui.painter().rect_stroke(rect, rr, Stroke::new(1.5, neutral(theme)), StrokeKind::Inside);
                                    } else if is_selected {
                                        ui.painter().rect_filled(rect, rr, alpha_c(neutral(theme), 24));
                                        ui.painter().rect_filled(
                                            Rect::from_min_size(Pos2::new(rect.left(), rect.top() + 5.0), Vec2::new(2.5, rect.height() - 10.0)),
                                            CornerRadius::same(2),
                                            neutral(theme),
                                        );
                                    } else if row_hovered {
                                        ui.painter().rect_filled(rect, rr, theme.bg_hover);
                                    }
                                    if is_focused_row {
                                        ui.painter().rect_stroke(
                                            rect,
                                            rr,
                                            Stroke::new(1.0, theme.accent.gamma_multiply(0.65)),
                                            StrokeKind::Inside,
                                        );
                                    }
                                    let (icon, tint) = file_style(&entry.name, entry.is_dir, theme);
                                    let icon_left = if in_select_mode { 28.0 } else { 8.0 };
                                    let icon_rect = Rect::from_min_size(Pos2::new(rect.left() + icon_left, rect.center().y - 7.5), Vec2::splat(15.0));
                                    atlas.paint_tinted(ui.painter(), icon, icon_rect, tint);
                                    // Selection check box: shown only when selection mode is explicitly active.
                                    let cb_clicked = if in_select_mode && entry.name != ".." {
                                        let cb_rect = Rect::from_center_size(Pos2::new(rect.left() + 15.0, rect.center().y), Vec2::splat(16.0));
                                        let cb_response = ui
                                            .interact(cb_rect.expand(4.0), row_id.with("check"), Sense::click())
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        paint_check(ui.painter(), cb_rect, is_selected, theme);
                                        cb_response.clicked()
                                    } else {
                                        false
                                    };

                                    let del_rect = Rect::from_center_size(
                                        Pos2::new(rect.right() - 2.0 - ROW_TRIGGER_SIZE * 0.5, rect.center().y),
                                        Vec2::splat(ROW_TRIGGER_SIZE),
                                    );
                                    let dl_rect = Rect::from_center_size(
                                        Pos2::new(del_rect.left() - 2.0 - ROW_TRIGGER_SIZE * 0.5, rect.center().y),
                                        Vec2::splat(ROW_TRIGGER_SIZE),
                                    );
                                    let is_parent = entry.name == "..";
                                    let del_response = (!is_parent).then(|| {
                                        ui.interact(del_rect, row_id.with("delete"), Sense::click())
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text("Delete")
                                    });
                                    let dl_response = (!is_parent).then(|| {
                                        ui.interact(dl_rect, row_id.with("download"), Sense::click())
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text(if entry.is_dir { "Download folder" } else { "Download" })
                                    });
                                    let del_hovered = del_response.as_ref().is_some_and(|r| r.hovered());
                                    let del_clicked = del_response.as_ref().is_some_and(|r| r.clicked());
                                    let dl_hovered = dl_response.as_ref().is_some_and(|r| r.hovered());
                                    let dl_clicked = dl_response.as_ref().is_some_and(|r| r.clicked());

                                    let reserved_right = ROW_TRIGGER_SIZE * 2.0 + 6.0;
                                    let size_right = rect.right() - reserved_right;
                                    if show_size && !entry.is_dir {
                                        paint_text_right(ui.painter(), size_right, rect.center().y, 58.0, &format_bytes(entry.size), FontId::monospace(11.0), theme.fg_muted);
                                    }
                                    let mut name_right = if show_size { size_right - 60.0 } else { size_right };
                                    if show_date && let Some(m) = entry.modified_unix {
                                        paint_text_right(ui.painter(), size_right - 66.0, rect.center().y, 110.0, &fmt_modified(m), FontId::monospace(11.0), theme.fg_muted);
                                        name_right = size_right - 66.0 - 114.0;
                                    }
                                    let name_x = icon_rect.right() + 5.0;
                                    let name_color = if entry.is_dir {
                                        theme.fg_primary
                                    } else {
                                        let hidden = entry.name.starts_with('.');
                                        let base = mix(theme.fg_primary, tint, 0.3);
                                        if hidden { base.gamma_multiply(0.8) } else { base }
                                    };
                                    paint_text_left(ui.painter(), name_x, rect.center().y, (name_right - name_x).max(20.0), &entry.name, name_font.clone(), name_color);

                                    if row_hovered && !is_parent && !dragging_any {
                                        paint_compact_trigger(ui, atlas, dl_rect, PixelIcon::Download, 12.0, dl_hovered, theme);
                                        paint_compact_trigger(ui, atlas, del_rect, PixelIcon::Trash, 12.0, del_hovered, theme);
                                    }

                                    // Dragging: in normal mode (or from a selected row) moves the item(s) onto a folder;
                                    // in selection mode from an unselected row, sweeps selection across rows.
                                    if response.drag_started() && !is_parent {
                                        if in_select_mode && !is_selected {
                                            let base = if mods.command { state.sftp.selected.clone() } else { Default::default() };
                                            let mut now = base.clone();
                                            now.insert(entry.path.clone());
                                            state.sftp.selected = now;
                                            state.sftp.sweep = Some((base, entry.path.clone()));
                                            state.sftp.sel_anchor = Some(entry.path.clone());
                                        } else {
                                            let items: Vec<String> = if is_selected {
                                                state.sftp.selected.iter().cloned().collect()
                                            } else {
                                                vec![entry.path.clone()]
                                            };
                                            response.dnd_set_drag_payload(items);
                                        }
                                    }
                                    if entry.is_dir && let Some(payload) = response.dnd_release_payload::<Vec<String>>() {
                                        let items: Vec<String> = payload.iter().filter(|p| **p != entry.path).cloned().collect();
                                        if !items.is_empty() {
                                            // Confirmed in the bar above the list, like deleting.
                                            state.sftp.pending_move = Some((items, entry.path.clone()));
                                        }
                                    }

                                    if del_clicked {
                                        state.sftp.pending_delete = Some((entry.path.clone(), entry.is_dir));
                                    } else if dl_clicked {
                                        actions.push(AppAction::SftpOp {
                                            session_id: sid.to_string(),
                                            op: SftpOp::Download { items: vec![(entry.path.clone(), entry.name.clone(), entry.is_dir)] },
                                        });
                                    } else if cb_clicked {
                                        state.sftp.has_focus = true;
                                        state.sftp.focused_entry = Some(entry.name.clone());
                                        let shift = ui.input(|i| i.modifiers.shift);
                                        select_click(&mut state.sftp.selected, &mut state.sftp.sel_anchor, &order, &entry.path, !shift, shift);
                                    } else if response.double_clicked() {
                                        state.sftp.has_focus = true;
                                        state.sftp.focused_entry = Some(entry.name.clone());
                                        state.sftp.selected.clear();
                                        state.sftp.sel_anchor = None;
                                        state.sftp.select_mode = false;
                                        if entry.is_dir {
                                            actions.push(AppAction::SftpNavigate { session_id: sid.to_string(), path: entry.path.clone() });
                                        } else {
                                            actions.push(AppAction::SftpOpenPreview {
                                                session_id: sid.to_string(),
                                                remote_path: entry.path.clone(),
                                                file_name: entry.name.clone(),
                                            });
                                        }
                                    } else if response.clicked()
                                        && !is_parent
                                        && let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift))
                                        && (ctrl || shift || in_select_mode)
                                    {
                                        state.sftp.has_focus = true;
                                        state.sftp.focused_entry = Some(entry.name.clone());
                                        state.sftp.select_mode = true;
                                        select_click(&mut state.sftp.selected, &mut state.sftp.sel_anchor, &order, &entry.path, !shift, shift);
                                    } else if response.clicked() {
                                        state.sftp.has_focus = true;
                                        if !is_parent {
                                            state.sftp.focused_entry = Some(entry.name.clone());
                                        }
                                        state.sftp.selected.clear();
                                        state.sftp.sel_anchor = None;
                                        state.sftp.select_mode = false;
                                        if entry.is_dir {
                                            actions.push(AppAction::SftpNavigate { session_id: sid.to_string(), path: entry.path.clone() });
                                        } else {
                                            actions.push(AppAction::SftpOpenPreview {
                                                session_id: sid.to_string(),
                                                remote_path: entry.path.clone(),
                                                file_name: entry.name.clone(),
                                            });
                                        }
                                    }

                                    // Right-click opens the context menu directly without mutating selection.
                                    if !is_parent {
                                        response.context_menu(|ui| {
                                            sftp_context_menu(ui, state, entry, &entries, sid, &host_key, &cur_dir, theme, actions);
                                        });
                                    }
                                }

                                // Sweep-select: rows between where the drag began and the pointer.
                                if let Some((base, anchor)) = state.sftp.sweep.clone() {
                                    let (down, pos) = ui.input(|i| (i.pointer.primary_down(), i.pointer.interact_pos()));
                                    if !down {
                                        state.sftp.sweep = None;
                                    } else if let Some(p) = pos
                                        && let Some(ai) = row_rects.iter().position(|(path, _)| *path == anchor)
                                        && !row_rects.is_empty()
                                    {
                                        let bi = if p.y <= row_rects[0].1.top() {
                                            0
                                        } else if p.y >= row_rects[row_rects.len() - 1].1.bottom() {
                                            row_rects.len() - 1
                                        } else {
                                            row_rects.iter().position(|(_, r)| p.y >= r.top() && p.y < r.bottom()).unwrap_or(ai)
                                        };
                                        let mut sel = base;
                                        sel.extend(row_rects[ai.min(bi)..=ai.max(bi)].iter().map(|(path, _)| path.clone()));
                                        state.sftp.selected = sel;
                                        let clip = ui.clip_rect();
                                        if p.y < clip.top() + 14.0 {
                                            ui.scroll_with_delta(Vec2::new(0.0, 14.0));
                                        } else if p.y > clip.bottom() - 14.0 {
                                            ui.scroll_with_delta(Vec2::new(0.0, -14.0));
                                        }
                                        ui.ctx().request_repaint();
                                    }
                                }
                                if let Some(p) = ui.input(|i| i.pointer.interact_pos())
                                    && egui::DragAndDrop::has_payload_of_type::<Vec<String>>(ui.ctx())
                                {
                                    ghost = Some(p);
                                }

                                // Empty space under the rows: click to exit selection, right-click for folder actions.
                                let rest = ui.allocate_exact_size(Vec2::new(ui.available_width(), ui.available_height().max(24.0)), Sense::click());
                                if rest.1.clicked() {
                                    state.sftp.has_focus = true;
                                    state.sftp.selected.clear();
                                    state.sftp.sel_anchor = None;
                                    state.sftp.select_mode = false;
                                }
                                rest.1.context_menu(|ui| {
                                    sftp_background_menu(ui, state, &entries, sid, &cur_dir, theme, actions);
                                });
                            });
                    },
                );
            }
        },
    );

    ui.data_mut(|d| {
        let key = egui::Id::NULL.with(("sftp_footer_hover", sid));
        d.insert_temp(key, hovered_entry);
    });
    state.sftp.entries = entries;
    if let Some(p) = ghost {
        let n = egui::DragAndDrop::payload::<Vec<String>>(ui.ctx()).map(|v| v.len()).unwrap_or(0);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::NULL.with("sftp_drag_ghost")));
        let label = ui
            .ctx()
            .data(|d| d.get_temp::<String>(egui::Id::NULL.with("ams_files_drop_hint")))
            .unwrap_or_else(|| if n == 1 { "Move 1 item".to_string() } else { format!("Move {n} items") });
        let galley = painter.layout_no_wrap(label, FontId::proportional(11.5), theme.fg_primary);
        let r = Rect::from_min_size(p + Vec2::new(14.0, 12.0), galley.size() + Vec2::new(14.0, 8.0));
        painter.rect_filled(r, CornerRadius::same(7), theme.bg_surface);
        painter.rect_stroke(r, CornerRadius::same(7), Stroke::new(1.0, neutral(theme)), StrokeKind::Inside);
        painter.galley(r.min + Vec2::new(7.0, 4.0), galley, theme.fg_primary);
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }

    sftp_dialogs(ui.ctx(), state, sid, theme, actions);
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

/// Facts shown in the hover card and the properties window.
fn entry_facts(e: &ams_core::SftpEntry) -> Vec<(&'static str, String)> {
    let mut v = vec![(
        "Type",
        if e.is_symlink { "Link" } else if e.is_dir { "Folder" } else { "File" }.to_string(),
    )];
    if !e.is_dir {
        v.push(("Size", format!("{}  ({} bytes)", format_bytes(e.size), e.size)));
    }
    if let Some(m) = e.modified_unix {
        v.push(("Modified", fmt_modified_full(m)));
    }
    if let Some(p) = e.permissions {
        v.push(("Permissions", format!("{}  ({:04o})", perm_string(p, e.is_dir, e.is_symlink), p & 0o7777)));
    }
    if let Some(o) = &e.owner {
        v.push(("Owner", o.clone()));
    }
    v
}

fn fmt_modified(m: u64) -> String {
    chrono::DateTime::from_timestamp(m as i64, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn fmt_modified_full(m: u64) -> String {
    chrono::DateTime::from_timestamp(m as i64, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

fn alpha_c(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

fn format_entry_footer(e: &ams_core::SftpEntry) -> String {
    let mut parts = Vec::new();
    let kind = if e.is_symlink {
        "Link".to_string()
    } else if e.is_dir {
        "Folder".to_string()
    } else {
        format_bytes(e.size)
    };
    parts.push(kind);
    if let Some(p) = e.permissions {
        parts.push(format!("{} ({:04o})", perm_string(p, e.is_dir, e.is_symlink), p & 0o7777));
    }
    if let Some(m) = e.modified_unix {
        let s = fmt_modified(m);
        if !s.is_empty() {
            parts.push(s);
        }
    }
    parts.join("  ·  ")
}

/// `label | value` rows inside a rounded table; long values wrap cleanly inside their column.
fn facts_table(ui: &mut Ui, facts: &[(&'static str, String)], _row_h: f32, theme: &AppTheme) {
    let table_w = (ui.available_width() - 2.0).max(160.0);
    let pad_x = 12.0;
    let label_w = 88.0;
    let gap = 10.0;
    let row_inner_w = (table_w - pad_x * 2.0).max(80.0);
    let val_w = (row_inner_w - label_w - gap).max(80.0);
    egui::Frame::NONE
        .fill(alpha_c(theme.fg_primary, 6))
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(10))
        .show(ui, |ui| {
            ui.set_width(table_w);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for (i, (k, v)) in facts.iter().enumerate() {
                if i > 0 {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(table_w, 1.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::ZERO, theme.border.gamma_multiply(0.75));
                }
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(pad_x as i8, 7))
                    .show(ui, |ui| {
                        ui.set_width(row_inner_w);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                            let (kr, _) = ui.allocate_exact_size(Vec2::new(label_w, 18.0), Sense::hover());
                            ui.painter().text(
                                kr.left_center(),
                                Align2::LEFT_CENTER,
                                *k,
                                FontId::proportional(11.5),
                                theme.fg_muted,
                            );
                            ui.vertical(|ui| {
                                ui.set_width(val_w);
                                let mut text = RichText::new(v).size(12.0).color(theme.fg_primary);
                                if matches!(*k, "Path" | "Permissions") {
                                    text = text.monospace();
                                }
                                ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Wrap));
                            });
                        });
                    });
            }
        });
}

const SFTP_MENU_W: f32 = 228.0;

fn sftp_menu_item(
    ui: &mut Ui,
    label: &str,
    shortcut: Option<&str>,
    danger: bool,
    theme: &AppTheme,
) -> bool {
    crate::menu::row(ui, label, crate::menu::Opts { shortcut, danger, ..Default::default() }, theme).clicked()
}

fn sftp_menu_divider(ui: &mut Ui, theme: &AppTheme) {
    crate::menu::divider(ui, theme);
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

/// Right-click menu of one entry (or of the whole selection when it is part of it).
#[allow(clippy::too_many_arguments)]
fn sftp_context_menu(
    ui: &mut Ui,
    state: &mut SidebarState,
    entry: &ams_core::SftpEntry,
    entries: &[ams_core::SftpEntry],
    sid: &str,
    host_key: &str,
    cur_dir: &str,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.set_width(SFTP_MENU_W);
    ui.set_max_width(SFTP_MENU_W);
    let multi = state.sftp.selected.len() > 1 && state.sftp.selected.contains(&entry.path);
    let picked: Vec<&ams_core::SftpEntry> = if multi {
        entries.iter().filter(|e| state.sftp.selected.contains(&e.path)).collect()
    } else {
        vec![entry]
    };
    let op = |op: SftpOp| AppAction::SftpOp { session_id: sid.to_string(), op };
    let pairs = || picked.iter().map(|e| (e.path.clone(), e.is_dir)).collect::<Vec<_>>();
    if multi {
        ui.add_space(2.0);
        ui.label(
            RichText::new(format!("{} items selected", picked.len()))
                .size(11.0)
                .strong()
                .color(theme.fg_muted),
        );
        sftp_menu_divider(ui, theme);
    } else {
        if sftp_menu_item(
            ui,
            if entry.is_dir { "Open folder" } else { "Open in editor" },
            Some("Enter"),
            false,
            theme,
        ) {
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
        if !entry.is_dir && sftp_menu_item(ui, "Open with default app", None, false, theme) {
            actions.push(op(SftpOp::OpenLocal { path: entry.path.clone(), name: entry.name.clone() }));
            ui.close();
        }
        if entry.is_dir && sftp_menu_item(ui, "Bookmark folder", None, false, theme) {
            actions.push(AppAction::SftpToggleBookmark { host: host_key.to_string(), path: entry.path.clone() });
            ui.close();
        }
        sftp_menu_divider(ui, theme);
    }
    if sftp_menu_item(
        ui,
        if entry.is_dir && !multi { "Download folder…" } else { "Download…" },
        None,
        false,
        theme,
    ) {
        actions.push(op(SftpOp::Download {
            items: picked.iter().map(|e| (e.path.clone(), e.name.clone(), e.is_dir)).collect(),
        }));
        ui.close();
    }
    sftp_menu_divider(ui, theme);
    if sftp_menu_item(ui, "Cut", Some("Ctrl+X"), false, theme) {
        state.sftp.clipboard = Some((pairs(), true));
        ui.close();
    }
    if sftp_menu_item(ui, "Copy", Some("Ctrl+C"), false, theme) {
        state.sftp.clipboard = Some((pairs(), false));
        ui.close();
    }
    if entry.is_dir && !multi && state.sftp.clipboard.is_some()
        && sftp_menu_item(ui, "Paste into folder", Some("Ctrl+V"), false, theme)
    {
        if let Some((items, cut)) = state.sftp.clipboard.take() {
            let to_dir = entry.path.clone();
            actions.push(op(if cut {
                SftpOp::Move { items: items.into_iter().map(|(p, _)| p).collect(), to_dir }
            } else {
                SftpOp::Copy { items, to_dir }
            }));
        }
        ui.close();
    }
    if sftp_menu_item(ui, "Duplicate", None, false, theme) {
        actions.push(op(SftpOp::Copy { items: pairs(), to_dir: cur_dir.to_string() }));
        ui.close();
    }
    if sftp_menu_item(ui, if multi { "Copy paths" } else { "Copy path" }, None, false, theme) {
        let text = picked.iter().map(|e| e.path.as_str()).collect::<Vec<_>>().join("\n");
        ui.ctx().copy_text(text);
        ui.close();
    }
    if !multi {
        if sftp_menu_item(ui, "Rename…", Some("F2"), false, theme) {
            state.sftp.renaming = Some((entry.path.clone(), entry.name.clone()));
            ui.close();
        }
        if sftp_menu_item(ui, "Permissions…", None, false, theme) {
            state.sftp.chmod = Some((entry.clone(), entry.permissions.unwrap_or(0o644) & 0o777, false));
            ui.close();
        }
        if sftp_menu_item(ui, "Properties", None, false, theme) {
            state.sftp.props = Some(entry.clone());
            ui.close();
        }
    }
    sftp_menu_divider(ui, theme);
    if !multi {
        let is_sel = state.sftp.selected.contains(&entry.path);
        if sftp_menu_item(ui, if is_sel { "Deselect" } else { "Select multiple" }, None, false, theme) {
            if is_sel {
                state.sftp.selected.remove(&entry.path);
            } else {
                state.sftp.select_mode = true;
                state.sftp.selected.insert(entry.path.clone());
                state.sftp.sel_anchor = Some(entry.path.clone());
            }
            ui.close();
        }
        sftp_menu_divider(ui, theme);
    }
    let del_label = if multi { format!("Delete {} items…", picked.len()) } else { "Delete".to_string() };
    if sftp_menu_item(ui, &del_label, Some("Del"), true, theme) {
        if multi {
            state.sftp.pending_delete_many = Some(pairs());
        } else {
            state.sftp.pending_delete = Some((entry.path.clone(), entry.is_dir));
        }
        ui.close();
    }
    if multi && sftp_menu_item(ui, "Clear selection", Some("Esc"), false, theme) {
        state.sftp.selected.clear();
        state.sftp.sel_anchor = None;
        state.sftp.select_mode = false;
        ui.close();
    }
}

/// Right-click on the empty part of the list: things that act on the open folder.
fn sftp_background_menu(
    ui: &mut Ui,
    state: &mut SidebarState,
    entries: &[ams_core::SftpEntry],
    sid: &str,
    cur_dir: &str,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.set_width(SFTP_MENU_W);
    ui.set_max_width(SFTP_MENU_W);
    let op = |op: SftpOp| AppAction::SftpOp { session_id: sid.to_string(), op };
    if sftp_menu_item(ui, "New folder…", None, false, theme) {
        state.sftp.new_entry = Some((true, String::new()));
        ui.close();
    }
    if sftp_menu_item(ui, "New empty file…", None, false, theme) {
        state.sftp.new_entry = Some((false, String::new()));
        ui.close();
    }
    if let Some((items, cut)) = state.sftp.clipboard.clone()
        && sftp_menu_item(ui, &format!("Paste {} item(s) here", items.len()), Some("Ctrl+V"), false, theme)
    {
        let to_dir = cur_dir.to_string();
        actions.push(op(if cut {
            SftpOp::Move { items: items.into_iter().map(|(p, _)| p).collect(), to_dir }
        } else {
            SftpOp::Copy { items, to_dir }
        }));
        state.sftp.clipboard = None;
        ui.close();
    }
    sftp_menu_divider(ui, theme);
    if sftp_menu_item(ui, "Upload files…", None, false, theme) {
        actions.push(op(SftpOp::Upload { remote_dir: cur_dir.to_string(), folder: false }));
        ui.close();
    }
    if sftp_menu_item(ui, "Upload folder…", None, false, theme) {
        actions.push(op(SftpOp::Upload { remote_dir: cur_dir.to_string(), folder: true }));
        ui.close();
    }
    sftp_menu_divider(ui, theme);
    if sftp_menu_item(ui, "Select files", None, false, theme) {
        state.sftp.select_mode = true;
        ui.close();
    }
    if sftp_menu_item(ui, "Select all", None, false, theme) {
        state.sftp.select_mode = true;
        state.sftp.selected = entries.iter().filter(|e| e.name != "..").map(|e| e.path.clone()).collect();
        ui.close();
    }
    if sftp_menu_item(ui, "Refresh", None, false, theme) {
        actions.push(AppAction::SftpRefresh(sid.to_string()));
        ui.close();
    }
}

/// The permissions and properties windows.
fn sftp_dialogs(ctx: &egui::Context, state: &mut SidebarState, sid: &str, theme: &AppTheme, actions: &mut Vec<AppAction>) {
    let mut close_chmod = false;
    if let Some((entry, mode, recursive)) = state.sftp.chmod.as_mut() {
        let mut done = false;
        let dismissed = dialog_shell(ctx, "sftp_chmod", "Permissions", &entry.name.clone(), 340.0, theme, |ui, part| match part {
            Part::Body => {
                egui::Grid::new("sftp_chmod_grid").spacing([10.0, 8.0]).min_col_width(70.0).show(ui, |ui| {
                    ui.label("");
                    for h in ["Read", "Write", "Execute"] {
                        ui.vertical_centered(|ui| ui.label(RichText::new(h).size(11.0).color(theme.fg_muted)));
                    }
                    ui.end_row();
                    for (row, who) in ["Owner", "Group", "Others"].iter().enumerate() {
                        ui.label(RichText::new(*who).size(12.0).color(theme.fg_primary));
                        for col in 0..3u32 {
                            let bit = (2 - row as u32) * 3 + (2 - col);
                            let on = *mode & (1 << bit) != 0;
                            ui.vertical_centered(|ui| {
                                if check_box(ui, on, theme).clicked() {
                                    *mode = crate::sftp_view::toggle_bit(*mode, bit);
                                }
                            });
                        }
                        ui.end_row();
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Octal").size(11.5).color(theme.fg_muted));
                    let mut txt = format!("{:03o}", *mode & 0o777);
                    if ui
                        .add(egui::TextEdit::singleline(&mut txt).font(FontId::monospace(13.0)).desired_width(52.0))
                        .changed()
                        && let Some(m) = crate::sftp_view::parse_octal(&txt)
                    {
                        *mode = m & 0o777;
                    }
                    ui.label(RichText::new(perm_string(*mode, entry.is_dir, false)).monospace().color(theme.fg_muted));
                });
                if let Some(o) = &entry.owner {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Owner").size(11.5).color(theme.fg_muted));
                        ui.label(RichText::new(o).size(12.0).color(theme.fg_primary));
                    });
                }
                if entry.is_dir {
                    ui.add_space(2.0);
                    let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(line, CornerRadius::ZERO, theme.border);
                    ui.horizontal(|ui| {
                        if check_box(ui, *recursive, theme).clicked() {
                            *recursive = !*recursive;
                        }
                        let l = ui.add(
                            egui::Label::new(RichText::new("Apply to everything inside (recursive)").size(12.0).color(theme.fg_primary))
                                .sense(Sense::click()),
                        );
                        if l.on_hover_text("Files keep their own execute bits").clicked() {
                            *recursive = !*recursive;
                        }
                    });
                }
            }
            Part::Footer => {
                if dlg_button(ui, "Apply", true, theme).clicked() {
                    actions.push(AppAction::SftpOp {
                        session_id: sid.to_string(),
                        op: SftpOp::Chmod { path: entry.path.clone(), mode: *mode, recursive: *recursive, is_dir: entry.is_dir },
                    });
                    done = true;
                }
                if dlg_button(ui, "Cancel", false, theme).clicked() {
                    done = true;
                }
            }
        });
        close_chmod = done || dismissed;
    }
    if close_chmod {
        state.sftp.chmod = None;
    }

    let mut close_props = false;
    if let Some(entry) = state.sftp.props.as_ref() {
        let mut facts = vec![("Path", entry.path.clone())];
        facts.extend(entry_facts(entry));
        let mut done = false;
        let copy_id = egui::Id::NULL.with("sftp_props_copied");
        let copied_recently = ctx
            .data(|d| d.get_temp::<f64>(copy_id))
            .is_some_and(|t| ctx.input(|i| i.time) - t < 1.5);
        let dismissed = dialog_shell(ctx, "sftp_props", "Properties", &entry.name, 430.0, theme, |ui, part| match part {
            Part::Body => facts_table(ui, &facts, 20.0, theme),
            Part::Footer => {
                if dlg_button(ui, "Close", true, theme).clicked() {
                    done = true;
                }
                if dlg_button(ui, if copied_recently { "Copied!" } else { "Copy path" }, false, theme).clicked() {
                    ui.ctx().copy_text(entry.path.clone());
                    let now = ui.input(|i| i.time);
                    ui.ctx().data_mut(|d| d.insert_temp(copy_id, now));
                }
            }
        });
        close_props = done || dismissed;
    }
    if close_props {
        state.sftp.props = None;
    }
}

#[cfg(test)]
mod entry_info_tests {
    use super::{entry_facts, perm_string};

    #[test]
    fn permissions_read_like_ls() {
        assert_eq!(perm_string(0o755, false, false), "-rwxr-xr-x");
        assert_eq!(perm_string(0o640, false, false), "-rw-r-----");
        assert_eq!(perm_string(0o700, true, false), "drwx------");
    }

    #[test]
    fn facts_list_type_size_date_and_permissions() {
        let e = ams_core::SftpEntry {
            name: "a.log".into(),
            path: "/var/log/a.log".into(),
            is_dir: false,
            is_symlink: false,
            size: 2048,
            modified_unix: Some(1_700_000_000),
            permissions: Some(0o100644),
            owner: None,
        };
        let f = entry_facts(&e);
        let get = |k: &str| f.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone()).unwrap_or_default();
        assert_eq!(get("Type"), "File");
        assert!(get("Size").contains("2.0 KB") && get("Size").contains("2048 bytes"));
        assert!(get("Modified").starts_with("2023-11-1"), "{}", get("Modified"));
        assert!(get("Permissions").contains("-rw-r--r--") && get("Permissions").contains("0644"));
        let dir = ams_core::SftpEntry { is_dir: true, size: 0, ..e };
        assert!(entry_facts(&dir).iter().all(|(k, _)| *k != "Size"), "folders have no size row");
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
                .hint_text("Filter snippets…")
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
            if ui.button("Start tunnel").clicked() {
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
    render_agent_activity(ui, state, manager, theme);
}

/// A call's colour and word: blocked by the guard, ran with an error, or fine.
fn agent_call_status(ev: &ams_core::AgentEvent, theme: &AppTheme) -> (Color32, &'static str) {
    if !ev.allowed {
        (theme.status_err, "Blocked")
    } else if ev.failed {
        (theme.status_warn, "Error")
    } else {
        (theme.status_ok, "OK")
    }
}

fn format_call_duration(ms: u64) -> String {
    match ms {
        0..1000 => format!("{ms} ms"),
        1000..60_000 => format!("{:.1} s", ms as f64 / 1000.0),
        _ => format!("{}m {:02}s", ms / 60_000, ms / 1000 % 60),
    }
}

/// One line of text cut with `…` to `width`.
fn one_line(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(8.0));
    ui.painter().layout_job(job)
}

fn render_agent_activity(ui: &mut Ui, state: &mut SidebarState, manager: &Arc<SessionManager>, theme: &AppTheme) {
    let events = manager.recent_agent_events();
    ui.horizontal(|ui| {
        ui.label(RichText::new("AGENT ACTIVITY").size(10.5).strong().color(theme.fg_muted));
        if !events.is_empty() {
            ui.label(RichText::new(events.len().to_string()).size(10.0).color(theme.fg_muted.gamma_multiply(0.65)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let clear = ui.add(egui::Button::new(RichText::new("Clear").size(10.5).color(theme.fg_muted)).frame(false));
                if clear.on_hover_text("Forget the calls listed here").on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    manager.clear_agent_events();
                    state.agent_open = None;
                }
            });
        }
    });
    if events.is_empty() {
        ui.add_space(4.0);
        ui.label(
            RichText::new("No agent calls yet. Copy a client config above to connect OpenCode, Claude Code or Cursor; each call shows here, and a click opens its request and response.")
                .size(11.5)
                .color(theme.fg_muted),
        );
        return;
    }

    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let issues_w = 58.0;
        ui.add(
            egui::TextEdit::singleline(&mut state.agent_filter)
                .hint_text("Filter: tool, session, text")
                .desired_width((ui.available_width() - issues_w - 4.0).max(60.0))
                .font(FontId::proportional(11.5)),
        );
        let on = state.agent_issues_only;
        let btn = egui::Button::new(RichText::new("Issues").size(10.5).color(if on { theme.status_warn } else { theme.fg_muted }))
            .fill(if on { theme.status_warn.gamma_multiply(0.15) } else { theme.bg_panel })
            .stroke(Stroke::new(1.0, if on { theme.status_warn } else { theme.border }))
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(issues_w, 0.0));
        if ui.add(btn).on_hover_text("Only blocked calls and calls that failed").on_hover_cursor(CursorIcon::PointingHand).clicked() {
            state.agent_issues_only = !on;
        }
    });
    ui.add_space(4.0);

    let needle = state.agent_filter.trim().to_lowercase();
    let shown: Vec<&ams_core::AgentEvent> = events
        .iter()
        .map(|ev| &**ev)
        .rev()
        .filter(|ev| !state.agent_issues_only || !ev.allowed || ev.failed)
        .filter(|ev| {
            needle.is_empty()
                || ev.tool.to_lowercase().contains(&needle)
                || ev.summary.to_lowercase().contains(&needle)
                || ev.session_id.as_deref().is_some_and(|s| s.to_lowercase().contains(&needle))
        })
        .collect();
    egui::ScrollArea::vertical().id_salt("agent_activity").auto_shrink([false, false]).show(ui, |ui| {
        if shown.is_empty() {
            ui.label(RichText::new("No call matches the filter.").size(11.5).color(theme.fg_muted));
        }
        for ev in shown {
            if agent_call_row(ui, ev, state.agent_open.as_deref() == Some(ev.id.as_str()), theme).clicked() {
                state.agent_open = Some(ev.id.clone());
                state.agent_detail_tab = 0;
            }
            ui.add_space(3.0);
        }
    });

    if let Some(id) = state.agent_open.clone() {
        let open = events.iter().find(|e| e.id == id).is_some_and(|ev| agent_call_window(ui.ctx(), ev, &mut state.agent_detail_tab, theme));
        if !open {
            state.agent_open = None;
        }
    }
}

/// A call in the list: status, tool and time on top; session and summary below.
fn agent_call_row(ui: &mut Ui, ev: &ams_core::AgentEvent, selected: bool, theme: &AppTheme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Show the request and the response");
    let (tone, word) = agent_call_status(ev, theme);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(7), if resp.hovered() || selected { theme.bg_hover } else { theme.bg_surface });
    p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0, if selected { theme.accent } else { theme.border }), StrokeKind::Inside);
    p.rect_filled(Rect::from_min_size(rect.min + Vec2::new(0.0, 6.0), Vec2::new(3.0, rect.height() - 12.0)), CornerRadius::same(2), tone);

    let left = rect.left() + 10.0;
    let mut meta = ev.timestamp.with_timezone(&chrono::Local).format("%H:%M:%S").to_string();
    if let Some(ms) = ev.duration_ms {
        meta = format!("{}  ·  {meta}", format_call_duration(ms));
    }
    let meta_g = one_line(ui, &meta, FontId::monospace(10.0), theme.fg_muted, 140.0);
    let meta_pos = Pos2::new(rect.right() - 8.0 - meta_g.size().x, rect.top() + 6.0);
    let word_g = (word != "OK").then(|| one_line(ui, word, FontId::proportional(10.0), tone, 60.0));
    let word_w = word_g.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let tool_g = one_line(ui, &ev.tool, FontId::proportional(12.0), theme.fg_primary, meta_pos.x - left - word_w - 8.0);
    let tool_w = tool_g.size().x;
    let p = ui.painter();
    p.galley(Pos2::new(left, rect.top() + 4.0), tool_g, theme.fg_primary);
    if let Some(g) = word_g {
        p.galley(Pos2::new(left + tool_w + 6.0, rect.top() + 5.5), g, tone);
    }
    p.galley(meta_pos, meta_g, theme.fg_muted);

    let mut x = left;
    let y = rect.top() + 22.0;
    if let Some(sid) = &ev.session_id {
        let g = one_line(ui, sid, FontId::monospace(10.0), theme.accent, 90.0);
        let w = g.size().x;
        ui.painter().galley(Pos2::new(x, y + 1.0), g, theme.accent);
        x += w + 8.0;
    }
    if !ev.summary.is_empty() {
        let g = one_line(ui, &ev.summary, FontId::proportional(10.5), theme.fg_muted, rect.right() - 8.0 - x);
        ui.painter().galley(Pos2::new(x, y), g, theme.fg_muted);
    }
    resp
}

/// The request and response of one call. Returns false once closed.
fn agent_call_window(ctx: &egui::Context, ev: &ams_core::AgentEvent, tab: &mut usize, theme: &AppTheme) -> bool {
    let mut open = !ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let (tone, word) = agent_call_status(ev, theme);
    egui::Window::new("Agent call")
        .id(egui::Id::NULL.with("agent_call_detail"))
        .title_bar(false)
        .collapsible(false)
        .resizable(true)
        .default_size(Vec2::new(680.0, 520.0))
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .frame(crate::modals::editor_modal_frame(theme))
        .show(ctx, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(18, 14)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4.5, tone);
                    ui.label(RichText::new(&ev.tool).size(17.0).strong().color(theme.fg_primary));
                    egui::Frame::new()
                        .fill(tone.gamma_multiply(0.16))
                        .stroke(Stroke::new(1.0, tone.gamma_multiply(0.7)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(6, 1))
                        .show(ui, |ui| {
                            ui.label(RichText::new(word).size(10.5).strong().color(tone));
                        });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").on_hover_text("Esc").clicked() {
                            open = false;
                        }
                    });
                });
                let mut meta = vec![ev.timestamp.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()];
                if let Some(ms) = ev.duration_ms {
                    meta.push(format_call_duration(ms));
                }
                if let Some(sid) = &ev.session_id {
                    meta.push(format!("session {sid}"));
                }
                meta.push(format!("via {}", ev.source));
                ui.label(RichText::new(meta.join("  ·  ")).size(11.0).color(theme.fg_muted));
                if !ev.summary.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&ev.summary).size(12.0).color(theme.fg_primary));
                }
                ui.add_space(10.0);

                let request = ev.request.clone();
                // Tool output is often JSON on one line: indent it to read.
                let response = ev.response.as_ref().map(|r| {
                    serde_json::from_str::<serde_json::Value>(r)
                        .ok()
                        .filter(|v| v.is_object() || v.is_array())
                        .and_then(|v| serde_json::to_string_pretty(&v).ok())
                        .unwrap_or_else(|| r.clone())
                });
                let body = if *tab == 0 { request.clone() } else { response.clone() };
                ui.horizontal(|ui| {
                    for (i, label) in ["Request", "Response"].into_iter().enumerate() {
                        let active = *tab == i;
                        let b = egui::Button::new(RichText::new(label).size(12.0).color(if active { theme.fg_primary } else { theme.fg_muted }))
                            .fill(if active { theme.bg_surface } else { Color32::TRANSPARENT })
                            .stroke(Stroke::new(1.0, if active { theme.accent } else { theme.border }))
                            .corner_radius(CornerRadius::same(7));
                        if ui.add(b).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            *tab = i;
                        }
                    }
                    if let Some(text) = &body {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Copy").clicked() {
                                ui.ctx().copy_text(text.clone());
                            }
                            ui.label(RichText::new(format!("{} lines", text.lines().count())).size(10.5).color(theme.fg_muted));
                        });
                    }
                });
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(theme.bg_terminal)
                    .stroke(Stroke::new(1.0, theme.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(ui.available_width(), (ui.available_height() - 4.0).max(160.0)));
                        match body {
                            Some(text) => {
                                egui::ScrollArea::both().id_salt(("agent_call_body", *tab)).auto_shrink([false, false]).show(ui, |ui| {
                                    let mut view = text.as_str();
                                    ui.add(
                                        egui::TextEdit::multiline(&mut view)
                                            .font(FontId::monospace(11.5))
                                            .text_color(if theme.is_dark_term { theme.term_fg } else { theme.fg_primary })
                                            .frame(egui::Frame::NONE)
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                            }
                            None => {
                                ui.label(
                                    RichText::new("Not recorded for this call: only MCP tool calls keep their request and response.")
                                        .size(11.5)
                                        .color(theme.fg_muted),
                                );
                            }
                        }
                    });
            });
        });
    open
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

#[cfg(test)]
mod dialog_tests {
    use super::*;

    #[test]
    fn folded_session_groups_show_only_their_name_until_searched() {
        let theme = AppTheme::mono_ice();
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        atlas.ensure_loaded(&ctx);
        let mut store = ams_core::SessionStore::default();
        let mut prod = SavedSession::new_ssh("prod-db", "10.0.0.5", 22, "admin");
        prod.folder = "Production".into();
        store.upsert(prod);
        store.upsert(SavedSession::new_ssh("lab-box", "10.0.0.9", 22, "me"));
        let mut settings = ams_core::AppSettings::default();
        settings.collapsed_session_folders = vec!["Production".into()];
        let manager = Arc::new(SessionManager::new(store, settings));
        let texts = |state: &mut SidebarState| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(300.0);
                render_sessions_tab(ui, &atlas, state, &manager, &[], None, &theme, &mut Vec::new());
            });
            out.textures_delta.clear();
            out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            }).collect::<Vec<_>>()
        };
        let mut state = SidebarState::default();
        let shown = texts(&mut state);
        assert!(shown.iter().any(|t| t == "Production") && shown.iter().any(|t| t == "lab-box"), "{shown:?}");
        assert!(!shown.iter().any(|t| t.contains("prod-db")), "{shown:?}");
        state.filter = "prod".into();
        assert!(texts(&mut state).iter().any(|t| t.contains("prod-db")));
    }

    #[test]
    fn files_toolbar_fits_wide_and_compact_panels_with_space_between_rows() {
        let theme = AppTheme::mono_ice();
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        atlas.ensure_loaded(&ctx);
        let manager = SessionManager::new(Default::default(), Default::default());
        let session = ams_core::SessionHandle::new(
            "test".into(), "test".into(),
            SessionKind::Ssh { host: "example.org".into(), port: 22, username: "test".into(), saved_id: None },
            ShellType::PosixSsh, 80, 24, 100, None,
        );
        for width in [164.0, 320.0, 360.0, 540.0] {
            let mut state = SidebarState::default();
            state.sftp.current_path = "/home/test/cfg".into();
            state.sftp.loading = true;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(width);
                ui.set_height(500.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                render_files_contents(ui, &atlas, &mut state, &manager, &session, &theme, &mut Vec::new());
            });
            out.textures_delta.clear();
            let buttons: Vec<_> = out.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(r) if r.fill == theme.bg_surface && (r.rect.height() - 28.0).abs() < 0.5 => Some(r.rect),
                _ => None,
            }).collect();
            assert!(buttons.len() >= 5, "{width}: {buttons:?}");
            let nav = buttons[0];
            let gear = buttons[buttons.len() - 1];
            assert!(nav.top() >= 31.0 && gear.right() <= width + 0.5, "{width}: {buttons:?}");
            if width >= 360.0 {
                assert!((nav.top() - gear.top()).abs() < 0.5, "{width}: {buttons:?}");
            } else {
                assert!(gear.top() - nav.bottom() >= 7.5, "{width}: {buttons:?}");
            }
        }
    }

    fn entry(is_dir: bool) -> ams_core::SftpEntry {
        ams_core::SftpEntry {
            name: "prueba.txt".into(),
            path: "/var/log/vfr/prueba.txt".into(),
            is_dir,
            is_symlink: false,
            size: 0,
            modified_unix: Some(1_700_000_000),
            permissions: Some(0o100664),
            owner: None,
        }
    }

    fn frame(ctx: &egui::Context, st: &mut SidebarState, theme: &AppTheme, input: egui::RawInput) {
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(input, |ui| {
            sftp_dialogs(ui.ctx(), st, "sid", theme, &mut actions);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn permissions_and_properties_dialogs_render_for_files_and_folders() {
        let theme = AppTheme::from_name(ams_core::ThemeName::MonoIce);
        let ctx = egui::Context::default();
        for is_dir in [false, true] {
            let mut st = SidebarState::default();
            st.sftp.chmod = Some((entry(is_dir), 0o664, false));
            st.sftp.props = Some(entry(is_dir));
            frame(&ctx, &mut st, &theme, egui::RawInput::default());
            assert!(st.sftp.chmod.is_some() && st.sftp.props.is_some(), "stay open until dismissed");
        }
    }

    #[test]
    fn escape_dismisses_the_dialogs() {
        let theme = AppTheme::from_name(ams_core::ThemeName::MonoIce);
        let ctx = egui::Context::default();
        let mut st = SidebarState::default();
        st.sftp.chmod = Some((entry(false), 0o664, false));
        st.sftp.props = Some(entry(false));
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        frame(&ctx, &mut st, &theme, input);
        assert!(st.sftp.chmod.is_none() && st.sftp.props.is_none());
    }

    #[test]
    fn the_dialogs_are_centred_in_the_window() {
        let theme = AppTheme::from_name(ams_core::ThemeName::MonoIce);
        let ctx = egui::Context::default();
        let mut st = SidebarState::default();
        st.sftp.props = Some(entry(false));
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 700.0));
        let input = || egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        // Two frames: the first lays the window out, the second places it.
        frame(&ctx, &mut st, &theme, input());
        frame(&ctx, &mut st, &theme, input());
        let r = ctx.memory(|m| m.area_rect(egui::Id::NULL.with(("sftp_props", "win"))));
        let r = r.unwrap_or_else(|| panic!("no dialog area; layers: {:?}", ctx.memory(|m| m.layer_ids().collect::<Vec<_>>())));
        assert!((r.center().x - 500.0).abs() < 4.0 && (r.center().y - 350.0).abs() < 4.0, "centre was {:?}", r.center());
    }

    #[test]
    fn properties_dialog_wraps_long_path_inside_card() {
        let theme = AppTheme::from_name(ams_core::ThemeName::MonoIce);
        let ctx = egui::Context::default();
        let mut st = SidebarState::default();
        let mut e = entry(false);
        e.path = "/home/amstech/very-deep/directory/structure/with/long_segments/post_q35-08b-mix4p-eval-run-2026-12-17.log".into();
        st.sftp.props = Some(e);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 700.0));
        let input = || egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        frame(&ctx, &mut st, &theme, input());
        frame(&ctx, &mut st, &theme, input());
        let r = ctx
            .memory(|m| m.area_rect(egui::Id::NULL.with(("sftp_props", "win"))))
            .expect("properties dialog rect");
        assert!(r.width() <= 432.0, "dialog must stay bounded (got width {})", r.width());
    }
}
