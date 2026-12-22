use std::sync::Arc;

use ams_core::{
    DetectedShell, SavedProtocol, SavedSession, SessionManager, ShellType,
};
use chrono::{DateTime, Utc};
use egui::{
    Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::actions::{AppAction, SidebarTab};
use crate::fonts::label_font;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::theme::AppTheme;

const HOME_COL_MAX: f32 = 700.0;
const ROW_H: f32 = 36.0;

/// Home: a connection launcher. One field takes `user@host`, an `ssh …`
/// command or a search over saved hosts (↑/↓ + Enter); below it, recents and
/// local shells.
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
    let permission_mode = manager.permission_mode();
    let query = quick_connect.trim().to_lowercase();

    // Rows shown on the left: matches while typing, otherwise recents.
    let (left_title, left_rows): (&str, Vec<SavedSession>) = if !query.is_empty() {
        let mut m: Vec<SavedSession> = saved
            .iter()
            .filter(|s| session_matches(s, &query))
            .cloned()
            .collect();
        m.sort_by(|a, b| rank_key(b).cmp(&rank_key(a)));
        m.truncate(7);
        ("Matches", m)
    } else {
        let mut used: Vec<SavedSession> =
            saved.iter().filter(|s| s.last_used.is_some()).cloned().collect();
        used.sort_by(|a, b| b.last_used.cmp(&a.last_used));
        if used.is_empty() {
            let mut all = saved.clone();
            all.sort_by(|a, b| {
                b.favorite
                    .cmp(&a.favorite)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            all.truncate(7);
            ("Saved hosts", all)
        } else {
            used.truncate(7);
            ("Recent", used)
        }
    };

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full_w = ui.available_width();
            let col_w = (full_w - 64.0).clamp(320.0, HOME_COL_MAX);
            let side = ((full_w - col_w) * 0.5).max(24.0);
            ui.add_space((ui.available_height() * 0.10).clamp(18.0, 80.0));
            ui.horizontal(|ui| {
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(col_w);

                    // ── Wordmark ─────────────────────────────────────────
                    ui.horizontal(|ui| {
                        let (logo_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                        atlas.paint_colored(ui.painter(), PixelIcon::Logo, logo_rect, theme.accent);
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("ams")
                                .font(label_font(30.0))
                                .color(theme.fg_primary),
                        );
                        ui.add_space(-6.0);
                        ui.label(
                            RichText::new("·term")
                                .font(label_font(30.0))
                                .color(theme.fg_muted),
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Connect anywhere in two keystrokes.")
                            .size(13.0)
                            .color(theme.fg_muted),
                    );
                    ui.add_space(22.0);

                    // ── Connect field ───────────────────────────────────
                    let sel_id = ui.make_persistent_id("ams_home_sel");
                    let mut sel: usize = ui.data(|d| d.get_temp(sel_id)).unwrap_or(0);
                    if left_rows.is_empty() {
                        sel = 0;
                    } else {
                        sel = sel.min(left_rows.len() - 1);
                    }

                    let button_w = 118.0;
                    let mut submitted = false;
                    let mut field_resp = None;
                    egui::Frame::new()
                        .fill(theme.bg_panel)
                        .stroke(Stroke::new(1.0, theme.border))
                        .corner_radius(CornerRadius::same(15))
                        .inner_margin(egui::Margin {
                            left: 16,
                            right: 8,
                            top: 8,
                            bottom: 8,
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                let (icon_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                                paint_prompt_glyph(ui.painter(), icon_rect, theme.accent);
                                let text_w = (ui.available_width() - button_w - 10.0).max(120.0);
                                let resp = ui.add_sized(
                                    [text_w, 36.0],
                                    egui::TextEdit::singleline(quick_connect)
                                        .frame(egui::Frame::NONE)
                                        .margin(egui::Margin::symmetric(0, 9))
                                        .font(FontId::monospace(13.5))
                                        .text_color(theme.fg_primary)
                                        .hint_text("name, user@host or ssh user@host -p 2222"),
                                );
                                if resp.has_focus() {
                                    let (down, up, enter) = ui.input(|i| {
                                        (
                                            i.key_pressed(egui::Key::ArrowDown),
                                            i.key_pressed(egui::Key::ArrowUp),
                                            i.key_pressed(egui::Key::Enter),
                                        )
                                    });
                                    if down && !left_rows.is_empty() {
                                        sel = (sel + 1).min(left_rows.len() - 1);
                                    }
                                    if up {
                                        sel = sel.saturating_sub(1);
                                    }
                                    if enter {
                                        submitted = true;
                                    }
                                }
                                field_resp = Some(resp);
                                if primary_button(ui, "Connect  ↵", button_w, 36.0, theme) {
                                    submitted = true;
                                }
                            });
                        });
                    // Land on Home ready to type, unless something else has focus.
                    if let Some(r) = &field_resp
                        && !r.has_focus()
                        && ui.memory(|m| m.focused().is_none())
                    {
                        r.request_focus();
                    }
                    ui.data_mut(|d| d.insert_temp(sel_id, sel));

                    if submitted && !quick_connect.trim().is_empty() {
                        let raw = quick_connect.trim().to_string();
                        let looks_remote = raw.contains('@')
                            || raw.to_ascii_lowercase().starts_with("ssh ")
                            || raw.contains(':');
                        if looks_remote && let Some(spec) = normalize_quick_connect(&raw) {
                            quick_connect.clear();
                            actions.push(AppAction::QuickConnectSsh(spec));
                        } else if let Some(hit) = left_rows.get(sel) {
                            quick_connect.clear();
                            actions.push(AppAction::LaunchSavedSession(hit.id.clone()));
                        } else if let Some(spec) = normalize_quick_connect(&raw) {
                            quick_connect.clear();
                            actions.push(AppAction::QuickConnectSsh(spec));
                        }
                    }

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 18.0;
                        if link_action(ui, atlas, PixelIcon::NewSession, "New SSH session", theme) {
                            actions.push(AppAction::OpenSessionEditor(None));
                        }
                        if link_action(ui, atlas, PixelIcon::Download, "Import sessions", theme) {
                            actions.push(AppAction::ImportSessionsFile);
                        }
                        if link_action(ui, atlas, PixelIcon::Upload, "Export sessions", theme) {
                            actions.push(AppAction::ExportSessionsFile);
                        }
                        if link_action(ui, atlas, PixelIcon::Key, "Import ~/.ssh/config", theme) {
                            actions.push(AppAction::ImportSshConfig);
                        }
                        if link_action(ui, atlas, PixelIcon::Snippets, "Snippets", theme) {
                            actions.push(AppAction::SelectSidebarTab(SidebarTab::Snippets));
                        }
                    });

                    ui.add_space(26.0);

                    // ── Lists ───────────────────────────────────────────
                    let two_cols = col_w >= 560.0;
                    let gap = 36.0;
                    let list_w = if two_cols { (col_w - gap) * 0.5 } else { col_w };
                    let render_left = |ui: &mut Ui, actions: &mut Vec<AppAction>| {
                        ui.set_width(list_w);
                        list_header(ui, left_title, theme);
                        if left_rows.is_empty() {
                            let msg = if query.is_empty() {
                                "No saved hosts yet. Type user@host above and press Enter."
                            } else {
                                "No saved match. Press Enter to try it as a host."
                            };
                            ui.add_space(6.0);
                            ui.label(RichText::new(msg).size(12.0).color(theme.fg_muted));
                        }
                        for (i, s) in left_rows.iter().enumerate() {
                            let (icon, meta) = saved_row_info(s);
                            let selected = !query.is_empty() && i == sel;
                            let (resp, hit) = list_row_ex(
                                ui, atlas, icon, &s.name, &meta, selected, s.favorite, true,
                                theme,
                            );
                            match hit {
                                RowHit::Edit => {
                                    actions.push(AppAction::OpenSessionEditor(Some(s.clone())))
                                }
                                RowHit::Delete => actions
                                    .push(AppAction::RequestDeleteSavedSession(s.id.clone())),
                                RowHit::Open => {
                                    actions.push(AppAction::LaunchSavedSession(s.id.clone()))
                                }
                                RowHit::None => {}
                            }
                            resp.context_menu(|ui| {
                                if ui.button("Connect").clicked() {
                                    actions.push(AppAction::LaunchSavedSession(s.id.clone()));
                                    ui.close();
                                }
                                if ui.button("Edit…").clicked() {
                                    actions.push(AppAction::OpenSessionEditor(Some(s.clone())));
                                    ui.close();
                                }
                                if ui
                                    .button(if s.favorite { "Unpin" } else { "Pin to Favorites" })
                                    .clicked()
                                {
                                    actions.push(AppAction::ToggleFavorite(s.id.clone()));
                                    ui.close();
                                }
                                if ui.button("Duplicate").clicked() {
                                    actions.push(AppAction::DuplicateSavedSession(s.id.clone()));
                                    ui.close();
                                }
                                ui.separator();
                                if ui.button("Delete…").clicked() {
                                    actions
                                        .push(AppAction::RequestDeleteSavedSession(s.id.clone()));
                                    ui.close();
                                }
                            });
                        }
                    };
                    let render_right = |ui: &mut Ui, actions: &mut Vec<AppAction>| {
                        ui.set_width(list_w);
                        list_header(ui, "Local shells", theme);
                        for sh in shells {
                            let icon = icon_for_shell_type(&sh.shell_type);
                            let meta = match &sh.shell_type {
                                ShellType::Wsl(_) => "wsl",
                                ShellType::PowerShell => "powershell",
                                ShellType::Pwsh => "pwsh",
                                ShellType::Cmd => "cmd",
                                ShellType::Bash => "bash",
                                ShellType::PosixSsh => "ssh",
                            };
                            let resp =
                                list_row(ui, atlas, icon, &sh.label, meta, false, false, theme);
                            crate::sidebar::local_shell_menu(&resp, sh, theme, actions);
                            if resp.clicked() {
                                actions.push(AppAction::OpenLocalShell {
                                    shell: sh.id.clone(),
                                    title: Some(sh.label.clone()),
                                });
                            }
                        }
                    };
                    if two_cols {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            ui.vertical(|ui| render_left(ui, actions));
                            ui.vertical(|ui| render_right(ui, actions));
                        });
                    } else {
                        ui.vertical(|ui| render_left(ui, actions));
                        ui.add_space(18.0);
                        ui.vertical(|ui| render_right(ui, actions));
                    }

                    ui.add_space(30.0);

                    // ── Footer: agents + shortcuts ──────────────────────
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                        let dot = match permission_mode {
                            ams_core::AgentPermissionMode::FullAccess => theme.status_ok,
                            ams_core::AgentPermissionMode::ReadOnly => theme.status_warn,
                            ams_core::AgentPermissionMode::Paused => theme.status_err,
                        };
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 3.0, dot);
                        let label = if agent_port > 0 {
                            format!("Agents · MCP :{agent_port} · {}", permission_mode.label())
                        } else {
                            "Agents · MCP off".to_string()
                        };
                        if ui
                            .add(
                                egui::Label::new(
                                    RichText::new(label).size(11.5).color(theme.fg_muted),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            actions.push(AppAction::SelectSidebarTab(SidebarTab::AiHub));
                        }
                        ui.add_space(14.0);
                        for (k, d) in [
                            ("Ctrl K", "palette"),
                            ("Ctrl T", "new shell"),
                            ("Ctrl Shift D", "split"),
                            ("Ctrl F", "find"),
                        ] {
                            kbd_chip(ui, k, theme);
                            ui.label(RichText::new(d).size(11.0).color(theme.fg_muted));
                            ui.add_space(6.0);
                        }
                    });
                    ui.add_space(24.0);
                });
            });
        });
}

fn rank_key(s: &SavedSession) -> (bool, u32, Option<DateTime<Utc>>) {
    (s.favorite, s.use_count, s.last_used)
}

fn session_matches(s: &SavedSession, q: &str) -> bool {
    let hay = format!(
        "{} {} {} {} {}",
        s.name,
        s.host,
        s.username,
        s.folder,
        s.tags.join(" ")
    )
    .to_lowercase();
    q.split_whitespace().all(|tok| hay.contains(tok))
}

fn saved_row_info(s: &SavedSession) -> (PixelIcon, String) {
    if s.protocol == SavedProtocol::Ssh {
        let meta = if s.username.trim().is_empty() {
            format!("{}:{}", s.host, s.port)
        } else {
            format!("{}@{}", s.username, s.host)
        };
        (PixelIcon::SshServer, meta)
    } else {
        let st = ShellType::from_shell_hint(s.shell.as_deref());
        (icon_for_shell_type(&st), "local".to_string())
    }
}

fn list_header(ui: &mut Ui, title: &str, theme: &AppTheme) {
    ui.label(
        RichText::new(title.to_uppercase())
            .font(label_font(10.5))
            .color(theme.fg_muted),
    );
    ui.add_space(6.0);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowHit {
    None,
    Open,
    Edit,
    Delete,
}

#[allow(clippy::too_many_arguments)]
fn list_row(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    title: &str,
    meta: &str,
    selected: bool,
    pinned: bool,
    theme: &AppTheme,
) -> egui::Response {
    list_row_ex(ui, atlas, icon, title, meta, selected, pinned, false, theme).0
}

/// A list row; with `with_actions` it shows edit/delete buttons while hovered.
#[allow(clippy::too_many_arguments)]
fn list_row_ex(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    title: &str,
    meta: &str,
    selected: bool,
    pinned: bool,
    with_actions: bool,
    theme: &AppTheme,
) -> (egui::Response, RowHit) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, ROW_H), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    if selected || hovered {
        painter.rect_filled(
            rect,
            CornerRadius::same(8),
            theme.fg_primary.gamma_multiply(if selected { 0.08 } else { 0.05 }),
        );
    } else {
        painter.line_segment(
            [
                Pos2::new(rect.left() + 4.0, rect.bottom() - 0.5),
                Pos2::new(rect.right() - 4.0, rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, theme.border.gamma_multiply(0.7)),
        );
    }
    if selected {
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.top() + 8.0),
                Pos2::new(rect.left() + 2.0, rect.bottom() - 8.0),
            ),
            CornerRadius::same(2),
            theme.accent,
        );
    }
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_center_size(
            Pos2::new(rect.left() + 20.0, rect.center().y),
            Vec2::splat(16.0),
        ),
        if selected || hovered {
            theme.fg_primary
        } else {
            theme.fg_muted
        },
    );
    let meta_galley = painter.layout_no_wrap(
        meta.to_string(),
        FontId::monospace(10.5),
        theme.fg_muted.gamma_multiply(0.9),
    );
    let show_actions = with_actions && hovered;
    let btn = 24.0;
    let edit_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 10.0 - btn * 1.5 - 4.0, rect.center().y),
        Vec2::splat(btn),
    );
    let del_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 10.0 - btn * 0.5, rect.center().y),
        Vec2::splat(btn),
    );
    let meta_w = if show_actions {
        btn * 2.0 + 4.0
    } else {
        meta_galley.size().x.min(w * 0.45)
    };
    let title_max = (w - 44.0 - meta_w - 22.0 - if pinned { 16.0 } else { 0.0 }).max(40.0);
    let title_txt = elide_text(ui, title, FontId::proportional(13.0), title_max);
    let painter = ui.painter();
    let tg = painter.layout_no_wrap(
        title_txt,
        FontId::proportional(13.0),
        theme.fg_primary,
    );
    let tw = tg.size().x;
    painter.galley(
        Pos2::new(rect.left() + 38.0, rect.center().y - tg.size().y * 0.5),
        tg,
        theme.fg_primary,
    );
    if pinned {
        atlas.paint_colored(
            painter,
            PixelIcon::StarFilled,
            Rect::from_center_size(
                Pos2::new(rect.left() + 38.0 + tw + 14.0, rect.center().y),
                Vec2::splat(11.0),
            ),
            theme.fg_muted,
        );
    }
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let over_edit = show_actions && pointer.is_some_and(|p| edit_rect.contains(p));
    let over_del = show_actions && pointer.is_some_and(|p| del_rect.contains(p));
    if show_actions {
        for (r, ic, over, tip) in [
            (edit_rect, PixelIcon::Edit, over_edit, "Edit session"),
            (del_rect, PixelIcon::Trash, over_del, "Delete session"),
        ] {
            if over {
                painter.rect_filled(r, CornerRadius::same(6), theme.fg_primary.gamma_multiply(0.12));
            }
            atlas.paint_colored(
                painter,
                ic,
                Rect::from_center_size(r.center(), Vec2::splat(13.0)),
                if over { theme.fg_primary } else { theme.fg_muted },
            );
            let _ = tip;
        }
    } else {
        painter
            .with_clip_rect(Rect::from_min_max(
                Pos2::new(rect.right() - 10.0 - meta_w, rect.top()),
                rect.right_bottom(),
            ))
            .galley(
                Pos2::new(
                    rect.right() - 10.0 - meta_galley.size().x.min(meta_w),
                    rect.center().y - meta_galley.size().y * 0.5,
                ),
                meta_galley,
                theme.fg_muted,
            );
    }
    let hit = if resp.clicked() {
        if over_edit {
            RowHit::Edit
        } else if over_del {
            RowHit::Delete
        } else {
            RowHit::Open
        }
    } else {
        RowHit::None
    };
    let resp = if over_edit {
        resp.on_hover_text("Edit session")
    } else if over_del {
        resp.on_hover_text("Delete session")
    } else {
        resp
    };
    (resp.on_hover_cursor(CursorIcon::PointingHand), hit)
}

fn link_action(
    ui: &mut Ui,
    atlas: &PixelIconAtlas,
    icon: PixelIcon,
    label: &str,
    theme: &AppTheme,
) -> bool {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(12.0),
        theme.fg_muted,
    );
    let w = 20.0 + galley.size().x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
    let col = if resp.hovered() {
        theme.fg_primary
    } else {
        theme.fg_muted
    };
    let painter = ui.painter();
    atlas.paint_colored(
        painter,
        icon,
        Rect::from_center_size(
            Pos2::new(rect.left() + 7.0, rect.center().y),
            Vec2::splat(14.0),
        ),
        col,
    );
    painter.galley_with_override_text_color(
        Pos2::new(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
        galley,
        col,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn kbd_chip(ui: &mut Ui, text: &str, theme: &AppTheme) {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        FontId::monospace(10.0),
        theme.fg_muted,
    );
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(galley.size().x + 12.0, 20.0),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(6), theme.bg_panel);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, theme.border),
        StrokeKind::Inside,
    );
    painter.galley_with_override_text_color(
        Pos2::new(rect.left() + 6.0, rect.center().y - galley.size().y * 0.5),
        galley,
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

fn primary_button(ui: &mut Ui, label: &str, width: f32, height: f32, theme: &AppTheme) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let hovered = response.hovered();
    let pressed = response.is_pointer_button_down_on();
    let fill = if pressed {
        theme.accent.gamma_multiply(0.82)
    } else if hovered {
        theme.accent.gamma_multiply(0.92)
    } else {
        theme.accent
    };
    let radius = CornerRadius::same(10);
    let painter = ui.painter();
    painter.rect_filled(rect, radius, fill);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.0),
        theme.on_accent(),
    );
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

pub(crate) fn normalize_quick_connect(raw: &str) -> Option<String> {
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

/// The quick-connect marker: a shell prompt `›_`, drawn with two strokes so it stays crisp at any
/// size and in any icon pack.
pub fn paint_prompt_glyph(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width().min(rect.height());
    let c = rect.center();
    let s = Stroke::new((w * 0.11).max(1.4), color);
    let (h, x0) = (w * 0.26, c.x - w * 0.30);
    painter.line_segment([Pos2::new(x0, c.y - h), Pos2::new(x0 + h * 1.1, c.y)], s);
    painter.line_segment([Pos2::new(x0 + h * 1.1, c.y), Pos2::new(x0, c.y + h)], s);
    let ux = c.x + w * 0.02;
    painter.line_segment([Pos2::new(ux, c.y + h), Pos2::new(ux + w * 0.34, c.y + h)], s);
}
