//! The "What's new" note shown once after an update. The guided tour is in `tour.rs`.

use egui::{Align2, Color32, Context, CornerRadius, FontId, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::actions::AppAction;
use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::theme::AppTheme;
use crate::tour::{alpha, button_right, ease, glow, paint_stage};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GuideKind {
    Tour,
    WhatsNew,
}

/// Highlights of the current version, shown once after an update: icon, title and what it does.
const WHATS_NEW: [(PixelIcon, &str, &str); 6] = [
    (PixelIcon::Play, "A guided tour", "Ten short scenes with everything the app can do. It stays in Settings → About."),
    (PixelIcon::Settings, "Bars at your size", "Bigger, clearer icons. Set the size of the dock and of the top bar in Settings → Appearance."),
    (PixelIcon::StarOutline, "New light themes", "All six redone, now light in the terminal too, with colours that read well."),
    (PixelIcon::SshServer, "Simpler session dialog", "Only what a session needs. Paste user@host:port and the fields fill in."),
    (PixelIcon::ShellPowerShell, "It remembers your commands", "Start typing one you used before and the rest shows in grey: Tab writes it."),
    (PixelIcon::AiRobot, "Agents under control", "The AI Hub shows each request and its answer, and you choose which tools they get."),
];

/// Draws the note. Talks to the app through `actions`.
pub fn render_whats_new(ctx: &Context, open: &mut bool, atlas: &PixelIconAtlas, theme: &AppTheme, win_btn: Vec2, actions: &mut Vec<AppAction>) {
    if !*open {
        return;
    }
    let mut finish = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter));
    let mut tour = false;

    // It comes in once and then stays still, so it costs nothing while it is read.
    let now = ctx.input(|i| i.time);
    let since_id = Id::unique("ams_whats_new_since");
    let since = ctx.data_mut(|d| *d.get_temp_mut_or(since_id, now));
    let t = (now - since) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }

    let screen = ctx.content_rect();
    egui::Area::new(Id::unique("ams_whats_new")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        // Takes the clicks meant for the app behind.
        ui.allocate_rect(screen, Sense::click_and_drag());
        ui.painter().rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(if theme.is_dark_ui { 150 } else { 90 }));
        crate::app::overlay_title_bar(ui, theme, win_btn);

        let (pad, gap, tile) = (26.0, 10.0, 38.0);
        let w = (screen.width() - 48.0).clamp(520.0, 780.0);
        let cell_w = ((w - pad * 2.0 - gap) * 0.5).floor();
        let texts: Vec<_> = WHATS_NEW
            .iter()
            .map(|(_, _, body)| ui.painter().layout(body.to_string(), FontId::proportional(12.0), theme.fg_muted, cell_w - tile - 40.0))
            .collect();
        let cell_h = texts.iter().map(|g| g.size().y).fold(0.0, f32::max) + 46.0;
        let grid_h = cell_h * 3.0 + gap * 2.0;
        let head_h = (screen.height() - 32.0 - grid_h - 106.0).clamp(84.0, 156.0);
        let card = Rect::from_center_size(screen.center(), Vec2::new(w, head_h + grid_h + 106.0)).round();
        let radius = CornerRadius::same(18);
        let p = ui.painter().clone();
        p.add(egui::Shadow { offset: [0, 24], blur: 60, spread: 0, color: Color32::from_black_alpha(if theme.is_dark_ui { 150 } else { 70 }) }.as_shape(card, radius));
        p.rect_filled(card, radius, theme.bg_surface);

        // Header
        let head = Rect::from_min_size(card.min, Vec2::new(w, head_h));
        paint_stage(&p, head, 0.0, theme);
        let hp = p.with_clip_rect(head.intersect(p.clip_rect()));
        let side = (head_h * 0.5).min(68.0);
        let logo = Pos2::new(card.left() + pad + side * 0.5 + 6.0, head.center().y);
        glow(&hp, logo, side * 1.5, alpha(theme.accent, 0.22));
        for k in 0..3 {
            hp.circle_stroke(logo, side * (0.85 + k as f32 * 0.55), Stroke::new(1.0, alpha(theme.fg_primary, 0.16 - k as f32 * 0.045)));
        }
        crate::signal_icons::draw_app_logo(&hp, Rect::from_center_size(logo, Vec2::splat(side)));
        let x = logo.x + side * 0.5 + 24.0;
        hp.text(Pos2::new(x, logo.y - 13.0), Align2::LEFT_CENTER, "What's new", FontId::proportional(25.0), theme.fg_primary);
        let ver = hp.layout_no_wrap(format!("AMS Term {}", env!("CARGO_PKG_VERSION")), FontId::proportional(11.5), theme.accent);
        let pill = Rect::from_min_size(Pos2::new(x, logo.y + 8.0), ver.size() + Vec2::new(18.0, 7.0));
        hp.rect_filled(pill, CornerRadius::same(11), alpha(theme.accent, 0.13));
        hp.rect_stroke(pill, CornerRadius::same(11), Stroke::new(1.0, alpha(theme.accent, 0.4)), StrokeKind::Inside);
        hp.galley(pill.center() - ver.size() * 0.5, ver, theme.accent);
        p.line_segment([head.left_bottom(), head.right_bottom()], Stroke::new(1.0, theme.border));
        p.rect_stroke(card, radius, Stroke::new(1.0, theme.border), StrokeKind::Inside);

        // One card for each novelty
        let top = head.bottom() + 20.0;
        for (i, ((icon, title, _), text)) in WHATS_NEW.iter().zip(texts).enumerate() {
            let a = ease(t, 0.05 + i as f32 * 0.07, 0.4 + i as f32 * 0.07);
            let mut cp = p.clone();
            cp.set_opacity(a);
            let at = Pos2::new(card.left() + pad + (i % 2) as f32 * (cell_w + gap), top + (i / 2) as f32 * (cell_h + gap) + (1.0 - a) * 14.0);
            let r = Rect::from_min_size(at, Vec2::new(cell_w, cell_h));
            let col = theme.ansi[[4, 5, 3, 2, 6, 1][i]];
            cp.rect_filled(r, CornerRadius::same(12), theme.bg_panel);
            cp.rect_stroke(r, CornerRadius::same(12), Stroke::new(1.0, theme.border), StrokeKind::Inside);
            let tr = Rect::from_min_size(r.min + Vec2::splat(13.0), Vec2::splat(tile));
            cp.rect_filled(tr, CornerRadius::same(10), alpha(col, 0.14));
            cp.rect_stroke(tr, CornerRadius::same(10), Stroke::new(1.0, alpha(col, 0.45)), StrokeKind::Inside);
            atlas.paint_colored(&cp, *icon, Rect::from_center_size(tr.center(), Vec2::splat(22.0)), col);
            let x = tr.right() + 13.0;
            cp.text(Pos2::new(x, r.top() + 13.0), Align2::LEFT_TOP, *title, FontId::proportional(14.0), theme.fg_primary);
            cp.galley(Pos2::new(x, r.top() + 34.0), text, theme.fg_muted);
        }

        let foot = Pos2::new(card.right() - pad, card.bottom() - 47.0);
        let (ok, clicked) = button_right(ui, foot, "Got it", true, theme);
        finish |= clicked;
        tour = button_right(ui, Pos2::new(ok.left() - 8.0, foot.y), "Take the tour", false, theme).1;
    });

    if finish || tour {
        ctx.data_mut(|d| d.remove::<f64>(since_id));
        actions.push(AppAction::GuideDone);
        if tour {
            actions.push(AppAction::OpenGuide(GuideKind::Tour));
        }
        *open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_stays_until_it_is_closed() {
        let theme = AppTheme::from_name(ams_core::ThemeName::MonoIce);
        let ctx = egui::Context::default();
        let atlas = PixelIconAtlas::default();
        let mut actions = Vec::new();
        let mut open = true;
        let frame = |events, open: &mut bool, actions: &mut Vec<AppAction>| {
            let input = egui::RawInput { events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| render_whats_new(ui.ctx(), open, &atlas, &theme, Vec2::new(46.0, 36.0), actions));
            out.textures_delta.clear();
        };
        frame(Vec::new(), &mut open, &mut actions);
        assert!(open && actions.is_empty());
        let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(vec![esc], &mut open, &mut actions);
        assert!(!open && matches!(actions[..], [AppAction::GuideDone]));
    }
}
