//! One look for every context / dropdown menu: compact rows, optional icon,
//! sentence-case label, shortcut right-aligned and muted, destructive items in
//! red, checks on the right and submenus with an arrow.

use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, Sense, Ui, Vec2};

use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::theme::AppTheme;

/// Row height of every menu item.
pub const ROW_H: f32 = 26.0;

#[derive(Default, Clone, Copy)]
pub struct Opts<'a> {
    pub shortcut: Option<&'a str>,
    pub icon: Option<(&'a PixelIconAtlas, PixelIcon)>,
    pub danger: bool,
    pub checked: bool,
    pub disabled: bool,
    pub submenu: bool,
    /// Leave room for an icon column even without an icon (aligns mixed menus).
    pub indent: bool,
}

/// Draws one row; the response is clickable unless disabled.
pub fn row(ui: &mut Ui, label: &str, o: Opts<'_>, theme: &AppTheme) -> Response {
    ui.spacing_mut().item_spacing.y = 0.0;
    let font = FontId::proportional(12.5);
    let sc_font = FontId::proportional(11.0);
    let label_w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), Color32::WHITE).size().x;
    let sc_w = o
        .shortcut
        .map(|s| ui.painter().layout_no_wrap(s.to_string(), sc_font.clone(), Color32::WHITE).size().x + 24.0)
        .unwrap_or(0.0);
    let lead = if o.icon.is_some() || o.indent { 32.0 } else { 10.0 };
    let tail = if o.checked || o.submenu { 22.0 } else { 0.0 };
    let need = lead + label_w + sc_w + tail + 12.0;
    let width = menu_width(ui, need);
    let sense = if o.disabled { Sense::hover() } else { Sense::click() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, ROW_H), sense);
    let hovered = resp.hovered() && !o.disabled;
    let p = ui.painter();
    if hovered {
        let fill = if o.danger { theme.status_err.gamma_multiply(0.14) } else { theme.bg_hover };
        p.rect_filled(rect, CornerRadius::same(6), fill);
    }
    let fg = if o.disabled {
        theme.fg_muted.gamma_multiply(0.6)
    } else if o.danger {
        theme.status_err
    } else {
        theme.fg_primary
    };
    if let Some((atlas, icon)) = o.icon {
        let col = if o.disabled {
            fg
        } else if o.danger {
            theme.status_err
        } else if o.checked {
            theme.accent
        } else if hovered {
            theme.fg_primary
        } else {
            theme.fg_muted
        };
        atlas.paint_colored(
            p,
            icon,
            Rect::from_center_size(Pos2::new(rect.left() + 16.0, rect.center().y), Vec2::splat(14.0)),
            col,
        );
    }
    p.text(Pos2::new(rect.left() + lead, rect.center().y), Align2::LEFT_CENTER, label, font, fg);
    let mut right = rect.right() - 10.0;
    if o.submenu {
        p.text(Pos2::new(right, rect.center().y), Align2::RIGHT_CENTER, "›", FontId::proportional(14.0), theme.fg_muted);
        right -= 18.0;
    } else if o.checked {
        p.text(Pos2::new(right, rect.center().y), Align2::RIGHT_CENTER, "✓", FontId::proportional(12.0), theme.accent);
        right -= 20.0;
    }
    if let Some(sc) = o.shortcut {
        p.text(
            Pos2::new(right, rect.center().y),
            Align2::RIGHT_CENTER,
            sc,
            sc_font,
            theme.fg_muted.gamma_multiply(if o.disabled { 0.6 } else { 0.9 }),
        );
    }
    if o.disabled { resp } else { resp.on_hover_cursor(CursorIcon::PointingHand) }
}

/// Every row of a menu gets the width of its widest row (remembered from the
/// previous frame), never the whole width the popup could grow to.
fn menu_width(ui: &mut Ui, need: f32) -> f32 {
    let key = ui.scope_id().with("ams_menu_w");
    let prev = ui.ctx().data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
    let w = need.max(ui.min_rect().width()).max(prev);
    ui.ctx().data_mut(|d| d.insert_temp(key, w));
    // Popups cap their width; let the menu grow to its widest row instead of clipping it.
    if ui.max_rect().width() < w {
        ui.set_max_width(w);
    }
    w
}

/// A plain item; true when clicked.
pub fn item(ui: &mut Ui, label: &str, shortcut: Option<&str>, theme: &AppTheme) -> bool {
    row(ui, label, Opts { shortcut, ..Default::default() }, theme).clicked()
}

/// A destructive item (red).
pub fn danger(ui: &mut Ui, label: &str, shortcut: Option<&str>, theme: &AppTheme) -> bool {
    row(ui, label, Opts { shortcut, danger: true, ..Default::default() }, theme).clicked()
}

/// An item that can be greyed out.
pub fn item_enabled(ui: &mut Ui, enabled: bool, label: &str, shortcut: Option<&str>, theme: &AppTheme) -> bool {
    row(ui, label, Opts { shortcut, disabled: !enabled, ..Default::default() }, theme).clicked()
}

/// An item with a check mark when `on`.
pub fn check(ui: &mut Ui, label: &str, on: bool, theme: &AppTheme) -> bool {
    row(ui, label, Opts { checked: on, ..Default::default() }, theme).clicked()
}

/// A row that opens `content` as a submenu on hover.
pub fn submenu(ui: &mut Ui, label: &str, theme: &AppTheme, content: impl FnOnce(&mut Ui)) {
    let resp = row(ui, label, Opts { submenu: true, ..Default::default() }, theme);
    egui::containers::menu::SubMenu::new().show(ui, &resp, |ui| {
        ui.set_min_width(170.0);
        content(ui);
    });
}

/// Thin separator between groups.
pub fn divider(ui: &mut Ui, theme: &AppTheme) {
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(3.0);
    let w = menu_width(ui, 120.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(r.left() + 6.0, r.top()), Pos2::new(r.right() - 6.0, r.bottom())),
        CornerRadius::ZERO,
        theme.border.gamma_multiply(0.75),
    );
    ui.add_space(3.0);
}

/// Small muted heading inside a menu.
pub fn section(ui: &mut Ui, text: &str, theme: &AppTheme) {
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(2.0);
    let w = menu_width(ui, 120.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
    ui.painter().text(
        Pos2::new(r.left() + 10.0, r.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(10.5),
        theme.fg_muted,
    );
}
