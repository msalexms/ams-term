//! The guided tour: one animated scene per part of the app, drawn with the user's own theme,
//! and the real shortcuts to try. While it is open the keys go to the tour, not to the app.
//!
//! Everybody sees it once, until they accept it on the last page; `TOUR_VERSION` goes up when
//! it changes enough to be worth showing again.

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use ams_core::ThemeName;
use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Key, Painter, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::actions::AppAction;
use crate::keymap::{Combo, shortcut_text};
use crate::pixel_icons::{PixelIcon, PixelIconAtlas};
use crate::theme::AppTheme;

pub const TOUR_VERSION: u32 = 1;

pub struct TourState {
    page: usize,
    /// Which way the last step went, for the slide.
    dir: f32,
    /// When the page came in; `None` until its first frame.
    since: Option<f64>,
    /// When the page's shortcut was pressed.
    tried: [Option<f64>; PAGES.len()],
    /// Opened by itself: it has to be accepted, so skipping leads to the last page.
    first_time: bool,
}

impl TourState {
    pub fn new(first_time: bool) -> Self {
        Self { page: 0, dir: 1.0, since: None, tried: [None; PAGES.len()], first_time }
    }

    fn go(&mut self, page: usize) {
        let page = page.min(PAGES.len() - 1);
        if page != self.page {
            self.dir = if page > self.page { 1.0 } else { -1.0 };
            self.page = page;
            self.since = None;
        }
    }
}

struct Page {
    title: &'static str,
    lead: &'static str,
    points: &'static [&'static str],
    /// A command to try, and what its shortcut does.
    key: Option<(&'static str, &'static str)>,
    /// Seconds the scene takes before starting over.
    period: f32,
    scene: fn(&Scene),
}

const PAGES: [Page; 10] = [
    Page {
        title: "Welcome to AMS Term",
        lead: "Terminals, servers, files and AI agents, all in one window.",
        points: &["This tour takes a minute. Move with Next or the arrow keys.", "Try the shortcuts as they come up: here they are only practice."],
        key: None,
        period: 3600.0,
        scene: scene_welcome,
    },
    Page {
        title: "Split it your way",
        lead: "PowerShell, Command Prompt, Git Bash, WSL and SSH, side by side.",
        points: &[
            "Press + for a new tab. Right-click a shell to open it as administrator.",
            "Drag a pane by its header to move it, or drop a tab on another to join them.",
            "Close whenever you like: your tabs come back in the same folders.",
        ],
        key: Some(("pane.split_h", "splits the terminal")),
        period: 8.0,
        scene: scene_panes,
    },
    Page {
        title: "Your servers, one click away",
        lead: "Save a server once and connect with a click.",
        points: &[
            "Paste user@host:port and the fields fill themselves in.",
            "Folders and colors tell servers apart. Red for production is a good habit.",
            "Passwords go to the Windows Credential Manager, never to a file.",
        ],
        key: Some(("panel.sessions", "shows your sessions")),
        period: 7.0,
        scene: scene_servers,
    },
    Page {
        title: "Files that follow you",
        lead: "The Files panel goes to the folder your terminal is in.",
        points: &[
            "Drop files from Windows to upload them, whole folders too.",
            "Ctrl+click a path in the terminal to open that file.",
            "Right-click for the rest: rename, permissions, download…",
        ],
        key: Some(("sftp.toggle", "shows the files")),
        period: 6.5,
        scene: scene_files,
    },
    Page {
        title: "An editor for everything",
        lead: "Code, Markdown, PDFs, images and video open in a tab, even from a server.",
        points: &[
            "Saving a remote file writes it straight back to the server.",
            "Huge logs stay fast: follow them live, or keep only the errors.",
            "Ctrl+G goes to a line or, in a log, to a time.",
        ],
        key: Some(("file.open", "opens a file")),
        period: 10.0,
        scene: scene_editor,
    },
    Page {
        title: "Type once, run everywhere",
        lead: "Broadcast sends what you type to every terminal in the tab.",
        points: &[
            "Handy to run the same check on several servers.",
            "Start typing a command you used before and press Tab: it writes the rest.",
            "Keep the ones you repeat most as snippets, with blanks to fill in.",
        ],
        key: Some(("broadcast", "turns broadcast on")),
        period: 7.0,
        scene: scene_broadcast,
    },
    Page {
        title: "Let an agent lend a hand",
        lead: "Claude Code, Cursor and others can use your terminals, if you let them.",
        points: &[
            "You choose: full access, read only or none, and which tools.",
            "The AI Hub shows every request and its answer.",
            "Connect yours in Settings → AI agents.",
        ],
        key: Some(("panel.ai", "opens the AI Hub")),
        period: 9.0,
        scene: scene_agent,
    },
    Page {
        title: "Lost? Just type",
        lead: "The command palette finds servers, tabs, snippets and every action.",
        points: &["Type a few letters and press Enter.", "If you learn one shortcut, make it this one."],
        key: Some(("palette", "opens the palette")),
        period: 9.0,
        scene: scene_palette,
    },
    Page {
        title: "Make it yours",
        lead: "Click a theme: the whole app changes right now.",
        points: &["Icon styles, glass and spacing are in Settings → Appearance.", "Every shortcut can be changed in Settings → Shortcuts."],
        key: None,
        period: 3600.0,
        scene: |_| {},
    },
    Page {
        title: "You're all set",
        lead: "You can take this tour again in Settings → About.",
        points: &[],
        key: None,
        period: 3600.0,
        scene: scene_ready,
    },
];

const THEMES_PAGE: usize = 8;
const LAST: usize = PAGES.len() - 1;
/// Shortcuts worth keeping, listed on the last page.
const KEEP: [(&str, &str); 6] = [
    ("palette", "Find anything"),
    ("tab.new", "New tab"),
    ("pane.split_h", "Split the terminal"),
    ("sftp.toggle", "Files panel"),
    ("find.terminal", "Find in the terminal"),
    ("settings", "Settings"),
];

pub fn render_tour(
    ctx: &Context,
    state: &mut Option<TourState>,
    keys: &BTreeMap<String, String>,
    atlas: &PixelIconAtlas,
    theme: &AppTheme,
    win_btn: Vec2,
    actions: &mut Vec<AppAction>,
) {
    let Some(st) = state.as_mut() else { return };
    let now = ctx.input(|i| i.time);
    // Nothing behind the tour should get the keys.
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });

    let mut accept = false;
    let mut then: Option<AppAction> = None;
    let shortcut = PAGES[st.page].key.map(|(id, _)| shortcut_text(keys, id)).filter(|s| !s.is_empty());
    if let Some(combo) = shortcut.as_deref().and_then(Combo::parse)
        && combo.consume(ctx)
    {
        st.tried[st.page] = Some(now);
    }
    let key = |k| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    if key(Key::ArrowRight) {
        st.go(st.page + 1);
    }
    if key(Key::ArrowLeft) {
        st.go(st.page.saturating_sub(1));
    }
    if key(Key::Enter) {
        if st.page == LAST { accept = true } else { st.go(st.page + 1) }
    }
    if key(Key::Escape) {
        if st.first_time && st.page != LAST { st.go(LAST) } else { accept = true }
    }

    let since = *st.since.get_or_insert(now);
    let t = (now - since) as f32;
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("ams_tour")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        // Takes the clicks meant for the app behind.
        ui.allocate_rect(screen, Sense::click_and_drag());
        ui.painter().rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(if theme.is_dark_ui { 170 } else { 110 }));
        crate::app::overlay_title_bar(ui, theme, win_btn);

        let text_h = 214.0;
        let w = (screen.width() - 48.0).min(920.0).min((screen.height() - 32.0 - text_h) / SCENE.y * SCENE.x).max(560.0);
        let scene_h = (w * SCENE.y / SCENE.x).round();
        let card = Rect::from_center_size(screen.center(), Vec2::new(w, scene_h + text_h)).round();
        let radius = CornerRadius::same(18);
        let p = ui.painter().clone();
        p.add(egui::Shadow { offset: [0, 24], blur: 60, spread: 0, color: Color32::from_black_alpha(if theme.is_dark_ui { 150 } else { 70 }) }.as_shape(card, radius));
        p.rect_filled(card, radius, theme.bg_surface);

        let stage = Rect::from_min_size(card.min, Vec2::new(w, scene_h));
        paint_stage(&p, stage, now as f32, theme);
        let page = &PAGES[st.page];
        let enter = ease(t, 0.0, 0.35);
        let slide = Vec2::new((1.0 - enter) * 36.0 * st.dir, 0.0);
        let mut scene_p = p.with_clip_rect(stage.intersect(p.clip_rect()));
        let local = t % page.period;
        let fade = if page.period < 100.0 { ease(local, 0.0, 0.3).min(1.0 - ease(local, page.period - 0.35, page.period)) } else { 1.0 };
        scene_p.set_opacity(enter * fade);
        (page.scene)(&Scene { p: &scene_p, o: stage.min + slide, s: w / SCENE.x, t: local, th: theme, atlas, keys });
        if st.page == THEMES_PAGE {
            theme_grid(ui, stage, theme, actions);
        }

        p.line_segment([stage.left_bottom(), stage.right_bottom()], Stroke::new(1.0, theme.border));
        p.rect_stroke(card, radius, Stroke::new(1.0, theme.border), StrokeKind::Inside);

        // What it is
        let left = card.left() + 34.0 + slide.x * 0.4;
        let mut tp = p.with_clip_rect(card.intersect(p.clip_rect()));
        tp.set_opacity(enter);
        let try_w = if shortcut.is_some() { 226.0 } else { 0.0 };
        let text_w = w - 68.0 - if try_w > 0.0 { try_w + 28.0 } else { 0.0 };
        let mut y = stage.bottom() + 20.0;
        tp.text(Pos2::new(left, y), Align2::LEFT_TOP, page.title, FontId::proportional(22.0), theme.fg_primary);
        y += 31.0;
        tp.text(Pos2::new(left, y), Align2::LEFT_TOP, page.lead, FontId::proportional(13.5), theme.fg_primary);
        y += 26.0;
        for (i, point) in page.points.iter().enumerate() {
            let a = ease(t, 0.12 + i as f32 * 0.08, 0.45 + i as f32 * 0.08);
            let mut pp = tp.clone();
            pp.set_opacity(a);
            pp.circle_filled(Pos2::new(left + 3.0, y + 8.0), 2.2, theme.accent);
            let galley = pp.layout(point.to_string(), FontId::proportional(12.5), theme.fg_muted, text_w - 14.0);
            let h = galley.size().y;
            pp.galley(Pos2::new(left + 14.0, y), galley, theme.fg_muted);
            y += h + 5.0;
        }
        if let (Some(keys), Some((_, what))) = (&shortcut, page.key) {
            let r = Rect::from_min_size(Pos2::new(card.right() - 34.0 - try_w, stage.bottom() + 24.0), Vec2::new(try_w, 104.0));
            try_card(&tp, r, keys, what, st.tried[st.page].map(|at| (now - at) as f32), now as f32, theme);
        }
        if st.page == LAST {
            let mut x = card.left() + 34.0;
            let y = stage.bottom() + 92.0;
            for (label, action) in [
                ("Add a server", AppAction::OpenSessionEditor(None)),
                ("Import ~/.ssh/config", AppAction::ImportSshConfig),
                ("What's new in this version", AppAction::OpenGuide(crate::welcome::GuideKind::WhatsNew)),
            ] {
                let r = button(ui, Pos2::new(x, y), label, false, theme);
                x = r.0.right() + 8.0;
                if r.1 {
                    then = Some(action);
                    accept = true;
                }
            }
        }

        // Footer
        let mid = card.bottom() - 34.0;
        if st.page != LAST {
            let r = Rect::from_min_size(Pos2::new(card.left() + 26.0, mid - 15.0), Vec2::new(84.0, 30.0));
            let resp = ui.interact(r, ui.scope_id().with("skip"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let (label, ink) = (if st.first_time { "Skip tour" } else { "Close" }, if resp.hovered() { theme.fg_primary } else { theme.fg_muted });
            p.text(Pos2::new(r.left() + 8.0, mid), Align2::LEFT_CENTER, label, FontId::proportional(12.5), ink);
            if resp.clicked() {
                if st.first_time { st.go(LAST) } else { accept = true }
            }
        }
        let page_now = st.page;
        for (i, page) in PAGES.iter().enumerate() {
            let c = Pos2::new(card.center().x + (i as f32 - LAST as f32 * 0.5) * 18.0, mid);
            let resp = ui.interact(Rect::from_center_size(c, Vec2::new(18.0, 24.0)), ui.scope_id().with(("dot", i)), Sense::click());
            let on = ctx.animate_bool_with_time(ui.scope_id().with(("dot_on", i)), i == page_now, 0.2);
            let col = if i <= page_now { theme.accent } else { theme.fg_muted.gamma_multiply(if resp.hovered() { 0.9 } else { 0.4 }) };
            p.rect_filled(Rect::from_center_size(c, Vec2::new(6.0 + 9.0 * on, 6.0)), CornerRadius::same(3), col);
            if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(page.title).clicked() {
                st.go(i);
            }
        }
        let label = match (page_now, st.first_time) {
            (0, _) => "Let's go",
            (LAST, true) => "Got it, start",
            (LAST, false) => "Done",
            _ => "Next",
        };
        let right = card.right() - 26.0;
        let (r, clicked) = button_right(ui, Pos2::new(right, mid - 16.0), label, true, theme);
        if clicked {
            if page_now == LAST { accept = true } else { st.go(page_now + 1) }
        }
        if page_now > 0 && button_right(ui, Pos2::new(r.left() - 8.0, mid - 16.0), "Back", false, theme).1 {
            st.go(page_now - 1);
        }
    });

    if accept {
        *state = None;
        actions.push(AppAction::TourDone);
        actions.extend(then);
    } else if ctx.input(|i| i.focused) {
        // Animated only while someone is looking.
        ctx.request_repaint();
    }
}

/// Size of the canvas scenes are drawn on; it is scaled to the window.
const SCENE: Vec2 = Vec2::new(820.0, 300.0);

/// 0 to 1 between `from` and `to` seconds, slowing down at the end.
pub(crate) fn ease(t: f32, from: f32, to: f32) -> f32 {
    1.0 - (1.0 - ((t - from) / (to - from)).clamp(0.0, 1.0)).powi(3)
}

fn lerp(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

pub(crate) fn alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

/// The part of `text` typed by `t`, at `cps` characters a second from `from`.
fn typed(text: &str, t: f32, from: f32, cps: f32) -> &str {
    let n = ((t - from) * cps).max(0.0) as usize;
    text.char_indices().nth(n).map_or(text, |(i, _)| &text[..i])
}

/// Slow pools of the theme's colors behind the scenes.
pub(crate) fn paint_stage(p: &Painter, r: Rect, t: f32, th: &AppTheme) {
    let round = CornerRadius { nw: 18, ne: 18, sw: 0, se: 0 };
    p.rect_filled(r, round, th.bg_rail);
    let p = p.with_clip_rect(r.shrink(1.0).intersect(p.clip_rect()));
    for (i, col) in [th.accent, th.accent_secondary, th.ansi[4], th.ansi[5]].into_iter().enumerate() {
        let f = i as f32;
        let c = r.min + r.size() * Vec2::new(0.5 + 0.42 * (t * 0.11 + f * 1.9).sin(), 0.5 + 0.5 * (t * 0.09 + f * 2.7).cos());
        glow(&p, c, r.width() * 0.3, alpha(col, if th.is_dark_ui { 0.13 } else { 0.17 }));
    }
    let dot = alpha(th.fg_muted, 0.13);
    let step = r.width() / 34.0;
    for ix in 1..34 {
        for iy in 1..=(r.height() / step) as i32 {
            p.circle_filled(r.min + Vec2::new(ix as f32, iy as f32) * step, 0.8, dot);
        }
    }
}

/// A round light that fades to nothing at `radius`.
pub(crate) fn glow(p: &Painter, c: Pos2, radius: f32, col: Color32) {
    const N: u32 = 40;
    let mut m = egui::Mesh::default();
    m.colored_vertex(c, col);
    for ring in 1..=4u32 {
        let k = ring as f32 / 4.0;
        for i in 0..N {
            let a = TAU * i as f32 / N as f32;
            m.colored_vertex(c + Vec2::angled(a) * radius * k, alpha(col, (1.0 - k).powi(2)));
        }
    }
    for i in 0..N {
        let j = (i + 1) % N;
        m.add_triangle(0, 1 + i, 1 + j);
        for ring in 0..3 {
            let (a, b) = (1 + ring * N, 1 + (ring + 1) * N);
            m.add_triangle(a + i, b + i, b + j);
            m.add_triangle(a + i, b + j, a + j);
        }
    }
    p.add(Shape::mesh(m));
}

/// Sparks from `c`, `t` seconds after they started.
fn burst(p: &Painter, c: Pos2, t: f32, size: f32, th: &AppTheme) {
    if !(0.0..1.4).contains(&t) {
        return;
    }
    let cols = [th.accent, th.status_ok, th.status_warn, th.ansi[4], th.ansi[5]];
    for i in 0..34 {
        let f = i as f32;
        let speed = 70.0 + (f * 37.0) % 90.0;
        let at = Vec2::angled(f * 2.399) * speed * ease(t, 0.0, 1.1) + Vec2::new(0.0, 70.0 * t * t);
        p.circle_filled(c + at * size, (1.4 + f % 3.0 * 0.7) * size, alpha(cols[i % cols.len()], 1.0 - t / 1.4));
    }
}

/// A keyboard shortcut as key caps, centered on `c`. `down` presses them.
fn key_caps(p: &Painter, c: Pos2, combo: &str, size: f32, down: f32, col: Color32, th: &AppTheme) {
    let keys: Vec<&str> = combo.split('+').collect();
    let font = FontId::proportional(size);
    let caps: Vec<_> = keys.iter().map(|k| p.layout_no_wrap(k.replace("Arrow", ""), font.clone(), col)).collect();
    let (gap, pad, h) = (size * 0.4, size * 0.75, size * 2.1);
    let widths: Vec<f32> = caps.iter().map(|g| (g.size().x + pad * 2.0).max(h)).collect();
    let mut x = c.x - (widths.iter().sum::<f32>() + gap * (caps.len() - 1) as f32) * 0.5;
    for (g, w) in caps.into_iter().zip(widths) {
        let r = Rect::from_min_size(Pos2::new(x, c.y - h * 0.5), Vec2::new(w, h));
        let radius = CornerRadius::same((size * 0.45) as u8);
        p.rect_filled(r.translate(Vec2::new(0.0, 3.0)), radius, alpha(col, 0.35));
        let r = r.translate(Vec2::new(0.0, 3.0 * down));
        p.rect_filled(r, radius, th.bg_surface);
        p.rect_stroke(r, radius, Stroke::new(1.0, alpha(col, 0.7)), StrokeKind::Inside);
        p.galley(r.center() - g.size() * 0.5, g, col);
        x += w + gap;
    }
}

fn try_card(p: &Painter, r: Rect, keys: &str, what: &str, done: Option<f32>, now: f32, th: &AppTheme) {
    let col = if done.is_some() { th.status_ok } else { th.accent };
    p.rect_filled(r, CornerRadius::same(12), alpha(col, 0.08));
    let pulse = if done.is_some() { 0.6 } else { 0.35 + 0.25 * (now * 3.0).sin() };
    p.rect_stroke(r, CornerRadius::same(12), Stroke::new(1.0, alpha(col, pulse)), StrokeKind::Inside);
    let head = if done.is_some() { "✓ Nice!" } else { "Try it now" };
    p.text(Pos2::new(r.center().x, r.top() + 16.0), Align2::CENTER_CENTER, head, FontId::proportional(12.0), col);
    let down = done.map_or(0.0, |t| 1.0 - ease(t, 0.05, 0.3));
    let size = if keys.len() > 14 { 11.0 } else { 13.0 };
    key_caps(p, r.center() + Vec2::new(0.0, 1.0), keys, size, down, if done.is_some() { col } else { th.fg_primary }, th);
    p.text(Pos2::new(r.center().x, r.bottom() - 15.0), Align2::CENTER_CENTER, what, FontId::proportional(11.5), th.fg_muted);
    if let Some(t) = done {
        let mut free = p.clone();
        free.set_clip_rect(p.ctx().content_rect());
        burst(&free, r.center(), t, 1.0, th);
    }
}

fn button(ui: &mut Ui, at: Pos2, label: &str, primary: bool, th: &AppTheme) -> (Rect, bool) {
    let ink = if primary { th.on_accent() } else { th.fg_primary };
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.5), ink);
    let r = Rect::from_min_size(at, Vec2::new((galley.size().x + 28.0).max(72.0), 32.0));
    let resp = ui.interact(r, ui.scope_id().with(label), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let (fill, line) = if primary {
        (if resp.hovered() { th.accent.gamma_multiply(0.88) } else { th.accent }, Color32::TRANSPARENT)
    } else {
        th.button_colors(resp.hovered())
    };
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(9), fill);
    p.rect_stroke(r, CornerRadius::same(9), Stroke::new(1.0, line), StrokeKind::Inside);
    p.galley((r.center() - galley.size() * 0.5).round(), galley, ink);
    (r, resp.clicked())
}

pub(crate) fn button_right(ui: &mut Ui, top_right: Pos2, label: &str, primary: bool, th: &AppTheme) -> (Rect, bool) {
    let w = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.5), th.fg_primary).size().x;
    button(ui, top_right - Vec2::new((w + 28.0).max(72.0), 0.0), label, primary, th)
}

/// Every theme as a tiny window; a click applies it.
fn theme_grid(ui: &mut Ui, stage: Rect, current: &AppTheme, actions: &mut Vec<AppAction>) {
    const COLS: usize = 7;
    let rows = ThemeName::ALL.len().div_ceil(COLS);
    let area = stage.shrink2(Vec2::new(34.0, 20.0));
    let gap = 10.0;
    let cell = Vec2::new((area.width() - gap * (COLS - 1) as f32) / COLS as f32, (area.height() - gap * (rows - 1) as f32) / rows as f32);
    for (i, name) in ThemeName::ALL.into_iter().enumerate() {
        let th = AppTheme::from_name(name);
        let at = area.min + Vec2::new((i % COLS) as f32 * (cell.x + gap), (i / COLS) as f32 * (cell.y + gap));
        let resp = ui.interact(Rect::from_min_size(at, cell), ui.scope_id().with(("theme", i)), Sense::click());
        let lift = ui.ctx().animate_bool_with_time(resp.id.with("lift"), resp.hovered(), 0.12);
        let r = Rect::from_min_size(at - Vec2::new(0.0, 3.0 * lift), cell);
        let on = name == current.kind;
        let p = ui.painter();
        let radius = CornerRadius::same(9);
        p.rect_filled(r, radius, th.bg_terminal);
        p.rect_filled(Rect::from_min_size(r.min, Vec2::new(cell.x, 13.0)), CornerRadius { nw: 9, ne: 9, sw: 0, se: 0 }, th.bg_ribbon);
        p.circle_filled(r.min + Vec2::new(9.0, 6.5), 2.2, th.accent);
        for (n, (w, col)) in [(0.34, th.accent), (0.62, th.term_fg), (0.46, th.ansi[2])].into_iter().enumerate() {
            let y = r.top() + 21.0 + n as f32 * 8.0;
            if y < r.bottom() - 22.0 {
                p.rect_filled(Rect::from_min_size(Pos2::new(r.left() + 8.0, y), Vec2::new((cell.x - 16.0) * w, 3.0)), CornerRadius::same(1), col);
            }
        }
        let name_p = p.with_clip_rect(r.shrink(2.0));
        name_p.text(Pos2::new(r.left() + 8.0, r.bottom() - 11.0), Align2::LEFT_CENTER, name.label(), FontId::proportional(10.5), th.term_fg);
        let edge = if on { Stroke::new(2.0, current.accent) } else { Stroke::new(1.0, if resp.hovered() { current.fg_primary } else { current.border }) };
        p.rect_stroke(r, radius, edge, if on { StrokeKind::Outside } else { StrokeKind::Inside });
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
            actions.push(AppAction::SwitchTheme(name));
        }
    }
}

/// Draws on a canvas of `SCENE` points, `t` seconds into the scene.
struct Scene<'a> {
    p: &'a Painter,
    o: Pos2,
    s: f32,
    t: f32,
    th: &'a AppTheme,
    atlas: &'a PixelIconAtlas,
    keys: &'a BTreeMap<String, String>,
}

impl Scene<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.o + Vec2::new(x, y) * self.s
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.at(x, y), Vec2::new(w, h) * self.s)
    }

    fn radius(&self, r: f32) -> CornerRadius {
        CornerRadius::same((r * self.s) as u8)
    }

    fn fill(&self, r: Rect, radius: f32, col: Color32) {
        self.p.rect_filled(r, self.radius(radius), col);
    }

    fn line(&self, r: Rect, radius: f32, w: f32, col: Color32) {
        self.p.rect_stroke(r, self.radius(radius), Stroke::new(w, col), StrokeKind::Inside);
    }

    fn text(&self, x: f32, y: f32, text: &str, size: f32, col: Color32) -> f32 {
        self.p.text(self.at(x, y), Align2::LEFT_CENTER, text, FontId::proportional(size * self.s), col).right()
    }

    /// Terminal text; returns where it ends, in canvas points.
    fn mono(&self, x: f32, y: f32, text: &str, col: Color32) -> f32 {
        let r = self.p.text(self.at(x, y), Align2::LEFT_CENTER, text, FontId::monospace(11.0 * self.s), col);
        (r.right() - self.o.x) / self.s
    }

    /// A prompt with a command typed from `from`. The cursor stays until it runs.
    fn prompt(&self, x: f32, y: f32, prompt: &str, cmd: &str, from: f32) {
        let x = self.mono(x, y, prompt, self.th.ansi[2]);
        let shown = typed(cmd, self.t, from, 22.0);
        let x = if shown.is_empty() { x } else { self.mono(x, y, shown, self.th.term_fg) };
        let ends = from + cmd.len() as f32 / 22.0 + 0.2;
        let cursor = if cmd.is_empty() { (self.t * 1.8).fract() < 0.6 } else { self.t < ends };
        if cursor {
            self.fill(self.rect(x + 2.0, y - 7.0, 6.0, 14.0), 1.0, alpha(self.th.accent, 0.9));
        }
    }

    /// Lines that appear one after another from `from`.
    fn output(&self, x: f32, y: f32, from: f32, lines: &[(&str, Color32)]) {
        for (i, (text, col)) in lines.iter().enumerate() {
            let a = ease(self.t, from + i as f32 * 0.16, from + i as f32 * 0.16 + 0.15);
            if a > 0.0 {
                self.mono(x, y + i as f32 * 17.0, text, alpha(*col, a));
            }
        }
    }

    fn icon(&self, icon: PixelIcon, x: f32, y: f32, size: f32, col: Color32) {
        self.atlas.paint_colored(self.p, icon, Rect::from_center_size(self.at(x, y), Vec2::splat(size * self.s)), col);
    }

    /// A pane or panel with a header.
    fn pane(&self, r: Rect, icon: PixelIcon, title: &str, terminal: bool, lit: bool) {
        let th = self.th;
        self.p.add(egui::Shadow { offset: [0, 8], blur: 22, spread: 0, color: Color32::from_black_alpha(60) }.as_shape(r, self.radius(9.0)));
        self.fill(r, 9.0, if terminal { th.bg_terminal } else { th.bg_panel });
        self.line(r, 9.0, if lit { 1.5 } else { 1.0 }, if lit { th.accent } else { th.border });
        let (x, y) = ((r.left() - self.o.x) / self.s, (r.top() - self.o.y) / self.s);
        self.icon(icon, x + 15.0, y + 13.0, 12.0, if lit { th.accent } else { th.fg_muted });
        self.inside(r, |s| {
            s.text(x + 26.0, y + 13.0, title, 11.0, th.fg_muted);
        });
    }

    /// The same scene, drawing only inside `r`.
    fn inside(&self, r: Rect, draw: impl FnOnce(&Scene)) {
        let p = self.p.with_clip_rect(r.shrink(1.0).intersect(self.p.clip_rect()));
        draw(&Scene { p: &p, ..*self });
    }

    fn pointer(&self, x: f32, y: f32, click_at: f32) {
        let k = self.t - click_at;
        if (0.0..0.5).contains(&k) {
            self.p.circle_stroke(self.at(x, y), (4.0 + 26.0 * k * 2.0) * self.s, Stroke::new(2.0, alpha(self.th.accent, 1.0 - k * 2.0)));
        }
        let size = if (-0.08..0.12).contains(&k) { 0.85 } else { 1.0 } * self.s;
        let pts = [(0.0, 0.0), (0.0, 16.0), (4.2, 12.4), (11.2, 11.6)];
        let c = self.at(x, y);
        let pts: Vec<Pos2> = pts.iter().map(|&(x, y)| c + Vec2::new(x, y) * size).collect();
        self.p.add(Shape::convex_polygon(vec![pts[0], pts[1], pts[2]], Color32::WHITE, Stroke::NONE));
        self.p.add(Shape::convex_polygon(vec![pts[0], pts[2], pts[3]], Color32::WHITE, Stroke::NONE));
        self.p.add(Shape::closed_line(pts, Stroke::new(1.2, Color32::from_gray(20))));
    }

    /// A small label with a rounded background, centered.
    fn pill(&self, x: f32, y: f32, text: &str, col: Color32, a: f32) {
        let galley = self.p.layout_no_wrap(text.to_string(), FontId::proportional(11.5 * self.s), alpha(col, a));
        let r = Rect::from_center_size(self.at(x, y), galley.size() + Vec2::new(20.0, 10.0) * self.s);
        self.fill(r, 12.0, alpha(self.th.bg_surface, a));
        self.fill(r, 12.0, alpha(col, 0.14 * a));
        self.line(r, 12.0, 1.0, alpha(col, 0.6 * a));
        self.p.galley(r.center() - galley.size() * 0.5, galley, col);
    }
}

fn scene_welcome(s: &Scene) {
    let th = s.th;
    let c = s.at(410.0, 150.0);
    let hello = ease(s.t, 0.1, 0.9);
    glow(s.p, c, 170.0 * s.s * hello, alpha(th.accent, 0.35 + 0.06 * (s.t * 2.0).sin()));
    for i in 0..3 {
        let k = (s.t * 0.28 + i as f32 / 3.0).fract();
        s.p.circle_stroke(c, (60.0 + 190.0 * k) * s.s, Stroke::new(1.2, alpha(th.accent, 0.35 * (1.0 - k) * hello)));
    }
    let around = [
        (PixelIcon::ShellPowerShell, th.ansi[4]),
        (PixelIcon::SshServer, th.ansi[2]),
        (PixelIcon::FolderOpen, th.ansi[3]),
        (PixelIcon::Edit, th.ansi[6]),
        (PixelIcon::AiRobot, th.ansi[5]),
        (PixelIcon::Snippets, th.ansi[1]),
        (PixelIcon::ShellWsl, th.ansi[3]),
        (PixelIcon::Tunnel, th.ansi[4]),
    ];
    let place = |i: usize| {
        let a = s.t * 0.45 + TAU * i as f32 / around.len() as f32;
        (410.0 + a.cos() * 275.0 * hello, 150.0 + a.sin() * 92.0 * hello, a.sin())
    };
    let draw = |front: bool| {
        for (i, &(icon, col)) in around.iter().enumerate() {
            let (x, y, z) = place(i);
            if (z > 0.0) == front {
                let k = 0.78 + 0.22 * z;
                let a = (0.55 + 0.45 * z).clamp(0.25, 1.0) * hello;
                let r = Rect::from_center_size(s.at(x, y), Vec2::splat(46.0 * k * s.s));
                s.fill(r, 12.0 * k, alpha(th.bg_surface, a));
                s.line(r, 12.0 * k, 1.0, alpha(col, 0.55 * a));
                s.icon(icon, x, y, 22.0 * k, alpha(col, a));
            }
        }
    };
    draw(false);
    let logo = 104.0 * s.s;
    let bob = (s.t * 1.4).sin() * 3.0 * s.s;
    crate::signal_icons::draw_app_logo(s.p, Rect::from_center_size(c + Vec2::new(0.0, bob), Vec2::splat(logo)));
    draw(true);
}

fn scene_panes(s: &Scene) {
    let th = s.th;
    let right = ease(s.t, 1.5, 2.0);
    let down = ease(s.t, 3.0, 3.5);
    let swap = ease(s.t, 5.0, 5.7);
    let (x, y, w, h, gap) = (150.0, 28.0, 520.0, 244.0, 8.0);
    let half = (w - gap) * 0.5;
    let left_w = lerp(w, half, right);
    let half_h = (h - gap) * 0.5;
    if right > 0.0 {
        let wsl_h = lerp(h, half_h, down);
        let top = lerp(y, y + half_h + gap, swap);
        let r = s.rect(x + half + gap, top, half * right, wsl_h);
        s.pane(r, PixelIcon::ShellWsl, "Ubuntu", true, false);
        s.inside(r, |s| {
            s.prompt(x + half + 22.0, top + 40.0, "~/api$ ", "make test", 2.0);
            s.output(x + half + 22.0, top + 58.0, 2.6, &[("✓ 128 passed", th.ansi[2])]);
        });
        // The one being dragged goes over the other.
        if down > 0.0 {
            let r = s.rect(x + half + gap, lerp(y + half_h + gap, y, swap), half, half_h);
            s.pane(r, PixelIcon::SshServer, "web-01", true, swap > 0.0);
            let y = lerp(y + half_h + gap, y, swap);
            s.inside(r, |s| {
                s.prompt(x + half + 22.0, y + 40.0, "deploy@web-01:~$ ", "uptime", 3.6);
                s.output(x + half + 22.0, y + 58.0, 4.2, &[(" up 214 days, load 0.08", th.term_muted)]);
            });
        }
    }
    let r = s.rect(x, y, left_w, h);
    s.pane(r, PixelIcon::ShellPowerShell, "PowerShell", true, swap == 0.0);
    s.inside(r, |s| {
        s.prompt(x + 14.0, y + 40.0, "PS C:\\shop> ", "npm run dev", 0.3);
        s.output(x + 14.0, y + 62.0, 0.95, &[
            ("ready in 312 ms", th.ansi[2]),
            ("Local: http://localhost:5173", th.ansi[6]),
            ("watching for changes…", th.term_muted),
        ]);
    });
    if s.t > 4.0 {
        let k = ease(s.t, 4.0, 4.7);
        let px = lerp(760.0, x + half + gap + 120.0, k);
        s.pointer(px, lerp(250.0, y + half_h + gap + 14.0, k) - (half_h + gap) * swap, 4.85);
    }
    s.pill(410.0, 285.0, "Split right", th.accent, ease(s.t, 1.4, 1.6) * (1.0 - ease(s.t, 2.5, 2.8)));
    s.pill(410.0, 285.0, "Split down", th.accent, ease(s.t, 2.9, 3.1) * (1.0 - ease(s.t, 4.0, 4.3)));
    s.pill(410.0, 285.0, "Drag to move", th.accent, ease(s.t, 4.8, 5.0));
}

fn scene_servers(s: &Scene) {
    let th = s.th;
    let list = s.rect(90.0, 36.0, 210.0, 228.0);
    s.pane(list, PixelIcon::SshServer, "Sessions", false, false);
    let red = crate::sidebar::session_color(1).unwrap_or(th.status_err);
    let green = crate::sidebar::session_color(4).unwrap_or(th.status_ok);
    let hot = s.t > 0.9;
    for (i, (name, col, folder)) in
        [("Production", th.fg_muted, true), ("web-01", red, false), ("web-02", red, false), ("db-main", red, false), ("Lab", th.fg_muted, true), ("raspberry", green, false)]
            .into_iter()
            .enumerate()
    {
        let y = 80.0 + i as f32 * 30.0;
        let a = ease(s.t, i as f32 * 0.06, 0.3 + i as f32 * 0.06);
        if name == "web-01" && hot {
            s.fill(s.rect(98.0, y - 13.0, 194.0, 26.0), 6.0, alpha(th.accent, 0.16));
        }
        if folder {
            s.icon(PixelIcon::FolderOpen, 112.0, y, 13.0, alpha(th.fg_muted, a));
            s.text(126.0, y, name, 11.5, alpha(th.fg_muted, a));
        } else {
            s.p.circle_filled(s.at(128.0, y), 4.0 * s.s, alpha(col, a));
            s.text(142.0, y, name, 12.5, alpha(th.fg_primary, a));
        }
    }
    // The connection: dashes that run to the terminal, then a lock.
    let link = ease(s.t, 1.35, 1.9);
    if link > 0.0 {
        let (a, b) = (s.at(300.0, 110.0), s.at(430.0, 110.0));
        let n = 13;
        for i in 0..n {
            let k = (i as f32 / n as f32 + s.t * 0.5).fract();
            if k < link {
                s.p.circle_filled(a + (b - a) * k, 2.2 * s.s, alpha(th.accent, (k * (1.0 - k) * 5.0).min(1.0)));
            }
        }
        let k = ease(s.t, 2.0, 2.4);
        if k > 0.0 {
            s.p.circle_filled(s.at(365.0, 110.0), 17.0 * k * s.s, th.bg_surface);
            s.p.circle_stroke(s.at(365.0, 110.0), 17.0 * k * s.s, Stroke::new(1.3, th.status_ok));
            s.icon(PixelIcon::Key, 365.0, 110.0, 16.0 * k, th.status_ok);
        }
    }
    let open = ease(s.t, 1.7, 2.2);
    if open > 0.0 {
        let r = s.rect(430.0, 36.0 + 14.0 * (1.0 - open), 300.0, 228.0);
        let mut p = s.p.clone();
        p.multiply_opacity(open);
        let s = &Scene { p: &p, ..*s };
        s.pane(r, PixelIcon::SshServer, "web-01", true, true);
        s.inside(r, |s| {
            s.output(446.0, 78.0, 2.4, &[("Connected to web-01", th.ansi[2]), ("Ubuntu 24.04 LTS", th.term_muted)]);
            s.prompt(446.0, 120.0, "deploy@web-01:~$ ", "systemctl status shop", 3.1);
            s.output(446.0, 140.0, 4.2, &[
                ("● shop.service - Shop API", th.ansi[2]),
                ("  Active: active (running)", th.term_fg),
                ("  Memory: 84.2M", th.term_muted),
                ("  since Mon 09:14; 3 days ago", th.term_muted),
            ]);
        });
    }
    let k = ease(s.t, 0.3, 0.9);
    s.pointer(lerp(380.0, 200.0, k), lerp(240.0, 112.0, k), 1.1);
}

fn scene_files(s: &Scene) {
    let th = s.th;
    let file = |x: f32, y: f32, name: &str, a: f32| {
        let dir = !name.contains('.');
        let icon = PixelIconAtlas::file_icon_for_name(name, dir);
        let r = Rect::from_center_size(s.at(x, y), Vec2::splat(14.0 * s.s));
        s.atlas.paint_file(s.p, icon, name, r, alpha(if dir { th.ansi[3] } else { th.ansi[6] }, a));
        s.text(x + 15.0, y, name, 12.0, alpha(th.fg_primary, a));
    };
    s.pane(s.rect(80.0, 36.0, 200.0, 200.0), PixelIcon::FolderOpen, "Your PC", false, false);
    for (i, n) in ["photos", "report.pdf", "notes.md", "deploy.sh"].into_iter().enumerate() {
        file(102.0, 78.0 + i as f32 * 28.0, n, 1.0);
    }
    s.pane(s.rect(540.0, 36.0, 200.0, 200.0), PixelIcon::Sftp, "web-01  /srv/shop", false, s.t > 1.5);
    let landed = ease(s.t, 3.3, 3.6);
    for (i, n) in ["config", "logs", "app.py"].into_iter().enumerate() {
        let shift = if i == 2 { 28.0 * landed } else { 0.0 };
        file(562.0, 78.0 + i as f32 * 28.0 + shift, n, 1.0);
    }
    // The dragged file, then its upload.
    let drag = ease(s.t, 0.9, 1.9);
    let (sx, sy, ex, ey) = (102.0, 162.0, 562.0, 134.0);
    if s.t < 0.9 {
        let k = ease(s.t, 0.2, 0.7);
        s.pointer(lerp(300.0, 130.0, k), lerp(260.0, 164.0, k), 0.75);
    } else if s.t < 3.4 {
        let (x, y) = (lerp(sx, ex, drag), lerp(sy, ey, drag) - (drag * std::f32::consts::PI).sin() * 55.0);
        let r = s.rect(x - 14.0, y - 13.0, 112.0, 26.0);
        s.fill(r, 7.0, th.bg_surface);
        s.line(r, 7.0, 1.2, th.accent);
        file(x, y, "deploy.sh", 1.0);
        if drag < 0.999 {
            s.pointer(x + 40.0, y + 4.0, 0.9);
        }
    } else {
        s.fill(s.rect(548.0, 121.0, 184.0, 26.0), 6.0, alpha(th.status_ok, 0.22 * (1.0 - ease(s.t, 4.6, 5.6))));
        file(ex, ey, "deploy.sh", 1.0);
    }
    let up = ((s.t - 2.0) / 1.3).clamp(0.0, 1.0);
    if s.t > 1.9 {
        let a = ease(s.t, 1.9, 2.1);
        s.fill(s.rect(310.0, 262.0, 200.0, 7.0), 3.0, alpha(th.border, a));
        s.fill(s.rect(310.0, 262.0, 200.0 * up, 7.0), 3.0, alpha(if up < 1.0 { th.accent } else { th.status_ok }, a));
        s.pill(410.0, 243.0, if up < 1.0 { "Uploading deploy.sh" } else { "✓ Uploaded" }, if up < 1.0 { th.accent } else { th.status_ok }, a);
    }
    s.p.text(s.at(410.0, 112.0), Align2::CENTER_CENTER, "Drag and drop", FontId::proportional(13.0 * s.s), alpha(th.fg_muted, 1.0 - drag));
}

fn scene_editor(s: &Scene) {
    let th = s.th;
    let r = s.rect(140.0, 24.0, 540.0, 252.0);
    let log = ease(s.t, 4.6, 5.0);
    s.pane(r, PixelIcon::FileText, "", true, true);
    s.fill(s.rect(141.0, 25.0, 538.0, 27.0), 8.0, th.bg_panel);
    for (i, name) in ["orders.py", "app.log"].into_iter().enumerate() {
        let x = 150.0 + i as f32 * 112.0;
        let on = if i == 0 { 1.0 - log } else { log };
        s.fill(s.rect(x, 28.0, 106.0, 24.0), 6.0, alpha(th.accent, 0.18 * on));
        s.icon(if i == 0 { PixelIcon::FileCode } else { PixelIcon::FileText }, x + 14.0, 40.0, 12.0, th.fg_muted);
        s.text(x + 26.0, 40.0, name, 11.5, if on > 0.5 { th.fg_primary } else { th.fg_muted });
    }
    let (kw, st, f, tx, dim) = (th.ansi[5], th.ansi[2], th.ansi[4], th.term_fg, th.term_muted);
    s.inside(r, |s| {
        let mut p = s.p.clone();
        p.multiply_opacity(1.0 - log);
        let c = Scene { p: &p, ..*s };
        let code: [&[(&str, Color32)]; 7] = [
            &[("from ", kw), ("shop ", tx), ("import ", kw), ("db, mail", tx)],
            &[],
            &[("def ", kw), ("ship", f), ("(order):", tx)],
            &[("    \"\"\"Send it and tell the customer.\"\"\"", st)],
            &[("    db.save(order, status=", tx), ("\"sent\"", st), (")", tx)],
            &[("    mail.notify(order.email)", tx)],
            &[("    return ", kw), ("order.id", tx)],
        ];
        let mut left = ((s.t - 0.2) * 62.0).max(0.0) as usize;
        for (i, line) in code.iter().enumerate() {
            let y = 74.0 + i as f32 * 22.0;
            c.mono(156.0, y, &format!("{:>2}", i + 1), alpha(dim, 0.7));
            let mut x = 186.0;
            for (text, col) in *line {
                let n = text.chars().count().min(left);
                left -= n;
                if n > 0 {
                    x = c.mono(x, y, &text.chars().take(n).collect::<String>(), *col);
                }
            }
        }
        if s.t > 3.1 {
            c.pill(585.0, 250.0, "✓ Saved to web-01", th.status_ok, ease(s.t, 3.1, 3.4));
        }

        // A log that shrinks to its errors.
        let mut p = s.p.clone();
        p.multiply_opacity(log);
        let l = Scene { p: &p, ..*s };
        let only = ease(s.t, 6.6, 7.3);
        let mut kept = 0.0;
        for (i, (level, text)) in [
            ("INFO ", "GET /orders 200 12ms"),
            ("INFO ", "GET /health 200 1ms"),
            ("ERROR", "payment timeout, order 8841"),
            ("INFO ", "POST /cart 201 9ms"),
            ("WARN ", "slow query, 830ms"),
            ("ERROR", "payment timeout, order 8846"),
            ("INFO ", "GET /orders 200 11ms"),
            ("ERROR", "gateway answered 502"),
        ]
        .into_iter()
        .enumerate()
        {
            let bad = level == "ERROR";
            let y0 = 74.0 + i as f32 * 22.0;
            let y = if bad { lerp(y0, 74.0 + kept * 22.0, only) } else { y0 };
            kept += if bad { 1.0 } else { 0.0 };
            let a = ease(s.t, 4.9 + i as f32 * 0.12, 5.1 + i as f32 * 0.12) * if bad { 1.0 } else { 1.0 - ease(s.t, 6.5, 6.8) };
            let col = if bad { th.status_err } else if level == "WARN " { th.status_warn } else { th.status_ok };
            if a > 0.0 {
                let x = l.mono(156.0, y, &format!("09:41:{:02} ", i * 7 + 3), alpha(dim, a));
                let x = l.mono(x, y, level, alpha(col, a));
                l.mono(x + 8.0, y, text, alpha(tx, a));
            }
        }
        l.pill(620.0, 74.0, "Only errors", th.status_err, ease(s.t, 6.2, 6.4));
    });
    if s.t > 5.5 {
        let k = ease(s.t, 5.5, 6.2);
        s.pointer(lerp(720.0, 628.0, k), lerp(270.0, 80.0, k), 6.35);
    }
}

fn scene_broadcast(s: &Scene) {
    let th = s.th;
    let ran = s.t - 2.3;
    for (i, (name, up)) in [("web-01", "up 214 days"), ("web-02", "up 214 days"), ("web-03", "up 9 days"), ("db-main", "up 402 days")].into_iter().enumerate() {
        let (cx, cy) = ((i % 2) as f32, (i / 2) as f32);
        let k = ease(s.t, i as f32 * 0.08, 0.4 + i as f32 * 0.08);
        let (x, y) = (114.0 + cx * 308.0, 20.0 + cy * 140.0 + (1.0 - k) * 16.0);
        let r = s.rect(x, y, 284.0, 120.0);
        s.pane(r, PixelIcon::SshServer, name, true, s.t > 0.5);
        s.inside(r, |s| {
            s.prompt(x + 14.0, y + 42.0, "$ ", "uptime && df -h /", 0.9);
            let late = 2.5 + i as f32 * 0.22;
            s.output(x + 14.0, y + 62.0, late, &[(up, th.term_fg), ("/dev/sda1   41% used", th.term_muted)]);
            let done = ease(s.t, late + 0.4, late + 0.7);
            if done > 0.0 {
                let c = s.at(x + 266.0, y + 15.0);
                s.p.circle_filled(c, 9.0 * done * s.s, alpha(th.status_ok, 0.22));
                s.p.text(c, Align2::CENTER_CENTER, "✓", FontId::proportional(11.0 * s.s), alpha(th.status_ok, done));
            }
        });
    }
    // Every key goes out in a ring from the middle.
    let c = s.at(410.0, 150.0);
    if s.t > 0.9 && ran < 0.0 {
        for i in 0..2 {
            let k = (s.t * 1.6 + i as f32 * 0.5).fract();
            s.p.circle_stroke(c, (24.0 + 190.0 * k) * s.s, Stroke::new(1.6, alpha(th.accent, 0.5 * (1.0 - k))));
        }
    }
    let k = ease(s.t, 0.4, 0.8);
    s.p.circle_filled(c, 23.0 * k * s.s, th.bg_surface);
    s.p.circle_stroke(c, 23.0 * k * s.s, Stroke::new(1.6, th.accent));
    s.icon(PixelIcon::MultiExec, 410.0, 150.0, 21.0 * k, th.accent);
}

fn scene_agent(s: &Scene) {
    let th = s.th;
    let chat = s.rect(70.0, 28.0, 300.0, 244.0);
    s.pane(chat, PixelIcon::AiRobot, "Your agent", false, false);
    let bubble = |y: f32, h: f32, mine: bool, from: f32, lines: &[&str]| {
        let a = ease(s.t, from, from + 0.3);
        if a <= 0.0 {
            return;
        }
        let x = if mine { 140.0 } else { 84.0 };
        let r = s.rect(x, y + 10.0 * (1.0 - a), 216.0, h);
        s.fill(r, 10.0, alpha(if mine { th.accent } else { th.bg_hover }, if mine { 0.22 * a } else { a }));
        for (i, l) in lines.iter().enumerate() {
            s.text(x + 13.0, y + 16.0 + i as f32 * 17.0 + 10.0 * (1.0 - a), l, 12.0, alpha(th.fg_primary, a));
        }
    };
    bubble(62.0, 32.0, true, 0.3, &["Why is the shop slow?"]);
    if (1.0..5.6).contains(&s.t) {
        for i in 0..3 {
            let b = ((s.t * 5.0 - i as f32 * 0.7).sin() * 3.0).max(0.0);
            s.p.circle_filled(s.at(96.0 + i as f32 * 11.0, 118.0 - b), 3.0 * s.s, th.fg_muted);
        }
    }
    bubble(106.0, 66.0, false, 5.6, &["The disk is full: old logs", "take up 41 GB. Shall I", "compress them?"]);
    bubble(184.0, 32.0, true, 7.0, &["Yes, please"]);

    let lit = s.t > 2.0;
    let term = s.rect(450.0, 28.0, 300.0, 196.0);
    s.pane(term, PixelIcon::SshServer, "web-01", true, lit);
    s.inside(term, |s| {
        s.prompt(464.0, 72.0, "$ ", if s.t > 2.1 { "df -h /" } else { "" }, 2.1);
        s.output(464.0, 92.0, 2.7, &[("/dev/sda1  50G  48G   96%", th.status_err)]);
        if s.t > 3.4 {
            s.prompt(464.0, 116.0, "$ ", "du -sh /var/log", 3.4);
            s.output(464.0, 136.0, 4.3, &[("41G  /var/log", th.status_warn)]);
        }
        if s.t > 7.5 {
            s.prompt(464.0, 160.0, "$ ", "gzip /var/log/*.1", 7.5);
        }
    });
    // Requests go right, answers come back.
    for (from, back, label) in [(1.3, false, "run_command"), (4.6, true, "41G /var/log")] {
        let k = ((s.t - from) / 0.9).clamp(0.0, 1.0);
        if k > 0.0 && k < 1.0 {
            let k = k * k * (3.0 - 2.0 * k);
            let x = if back { lerp(460.0, 340.0, k) } else { lerp(340.0, 470.0, k) };
            s.pill(x, 126.0, label, if back { th.status_ok } else { th.accent }, 1.0);
        }
    }
    // Who is in charge
    for (i, (label, col)) in [("Full access", th.status_ok), ("Read only", th.status_warn), ("Paused", th.status_err)].into_iter().enumerate() {
        let on = i == 0;
        let (x, c) = (500.0 + i as f32 * 100.0, if on { col } else { th.fg_muted });
        s.pill(x, 254.0, label, c, if on { 1.0 } else { 0.55 });
    }
}

fn scene_palette(s: &Scene) {
    let th = s.th;
    let k = ease(s.t, 0.0, 0.4);
    let r = s.rect(190.0, 30.0 - 12.0 * (1.0 - k), 440.0, 240.0);
    s.p.add(egui::Shadow { offset: [0, 14], blur: 40, spread: 0, color: Color32::from_black_alpha(110) }.as_shape(r, s.radius(12.0)));
    s.fill(r, 12.0, th.bg_surface);
    s.line(r, 12.0, 1.2, alpha(th.accent, 0.6));
    let rounds: [(&str, [(PixelIcon, &str); 3]); 3] = [
        ("web", [(PixelIcon::SshServer, "Connect web-01"), (PixelIcon::SshServer, "Connect web-02"), (PixelIcon::SshServer, "Go to tab web-03")]),
        ("spl", [(PixelIcon::SplitV, "Split right"), (PixelIcon::SplitH, "Split down"), (PixelIcon::SplitQuad, "Layout: Four panes")]),
        ("log", [(PixelIcon::Snippets, "Run snippet Docker Logs"), (PixelIcon::FileText, "Go to app.log"), (PixelIcon::Search, "Search the terminal")]),
    ];
    let n = ((s.t / 3.0) as usize).min(2);
    let t = s.t - n as f32 * 3.0;
    let (query, hits) = &rounds[n];
    s.icon(PixelIcon::Search, 214.0, 56.0, 16.0, th.fg_muted);
    let shown = typed(query, t, 0.45, 7.0);
    let end = if shown.is_empty() {
        s.text(234.0, 56.0, "Search for anything…", 15.0, alpha(th.fg_muted, 0.6));
        234.0
    } else {
        (s.text(234.0, 56.0, shown, 15.0, th.fg_primary) - s.o.x) / s.s
    };
    if (s.t * 1.8).fract() < 0.6 {
        s.fill(s.rect(end + 1.5, 47.0, 1.8, 18.0), 0.0, th.accent);
    }
    s.p.line_segment([s.at(191.0, 80.0), s.at(629.0, 80.0)], Stroke::new(1.0, th.border));
    let pick = if t > 1.6 { 1.0_f32.min(ease(t, 1.6, 1.8)) } else { 0.0 } * if n == 1 { 1.0 } else { 0.0 };
    let go = ease(t, 2.2, 2.35) * (1.0 - ease(t, 2.45, 2.8));
    let a0 = ease(t, 0.9, 1.1);
    s.fill(s.rect(200.0, 92.0 + 54.0 * pick, 420.0, 48.0), 9.0, alpha(th.accent, (0.16 + 0.4 * go) * a0));
    for (i, (icon, label)) in hits.iter().enumerate() {
        let a = ease(t, 0.85 + i as f32 * 0.1, 1.1 + i as f32 * 0.1);
        let y = 116.0 + i as f32 * 54.0 + 8.0 * (1.0 - a);
        s.icon(*icon, 224.0, y, 18.0, alpha(th.accent, a));
        s.text(246.0, y, label, 14.0, alpha(th.fg_primary, a));
    }
    if t > 1.9 {
        let a = ease(t, 1.9, 2.1);
        s.pill(588.0, 116.0 + 54.0 * pick, "Enter", th.accent, a);
    }
}

fn scene_ready(s: &Scene) {
    let th = s.th;
    for i in 0..4 {
        let at = s.at(130.0 + i as f32 * 187.0, 80.0 + (i % 2) as f32 * 60.0);
        burst(s.p, at, s.t - 0.15 - i as f32 * 0.22, 1.5 * s.s, th);
    }
    let c = s.at(196.0, 142.0);
    let pop = ease(s.t, 0.0, 0.5);
    glow(s.p, c, 150.0 * s.s * pop, alpha(th.accent, 0.32));
    crate::signal_icons::draw_app_logo(s.p, Rect::from_center_size(c + Vec2::new(0.0, (s.t * 1.4).sin() * 3.0 * s.s), Vec2::splat(112.0 * s.s)));
    s.p.text(s.at(196.0, 226.0), Align2::CENTER_CENTER, "Shortcuts worth keeping", FontId::proportional(13.0 * s.s), th.fg_muted);
    let list: Vec<(String, &str)> = KEEP.iter().map(|(id, what)| (shortcut_text(s.keys, id), *what)).filter(|(k, _)| !k.is_empty()).collect();
    for (i, (combo, what)) in list.iter().enumerate() {
        let k = ease(s.t, 0.25 + i as f32 * 0.09, 0.65 + i as f32 * 0.09);
        let y = 42.0 + i as f32 * 43.0;
        let mut p = s.p.clone();
        p.multiply_opacity(k);
        let c = Scene { p: &p, ..*s };
        key_caps(&p, s.at(480.0 + 20.0 * (1.0 - k), y), combo, 12.0 * s.s, 0.0, th.fg_primary, th);
        c.text(590.0, y, what, 13.5, th.fg_primary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Run {
        ctx: Context,
        atlas: PixelIconAtlas,
        keys: BTreeMap<String, String>,
        st: Option<TourState>,
        actions: Vec<AppAction>,
        time: f64,
        size: Vec2,
    }

    impl Run {
        fn new(first_time: bool) -> Self {
            let ctx = Context::default();
            let mut atlas = PixelIconAtlas::default();
            atlas.ensure_loaded(&ctx);
            Self { ctx, atlas, keys: BTreeMap::new(), st: Some(TourState::new(first_time)), actions: Vec::new(), time: 0.0, size: Vec2::new(1280.0, 800.0) }
        }

        fn frame(&mut self, dt: f64, mut events: Vec<egui::Event>) -> Vec<(String, Rect)> {
            self.time += dt;
            let held = events.iter().find_map(|e| if let egui::Event::Key { modifiers, .. } = e { Some(*modifiers) } else { None }).unwrap_or_default();
            events.insert(0, egui::Event::ModifiersChanged(held));
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, self.size));
            let input = egui::RawInput { screen_rect, time: Some(self.time), events, ..Default::default() };
            let theme = AppTheme::from_name(ThemeName::MonoIce);
            let mut out = self.ctx.clone().run_ui(input, |ui| {
                render_tour(ui.ctx(), &mut self.st, &self.keys, &self.atlas, &theme, Vec2::new(46.0, 36.0), &mut self.actions);
            });
            out.textures_delta.clear();
            let mut texts = Vec::new();
            for s in &out.shapes {
                if let Shape::Text(t) = &s.shape {
                    texts.push((t.galley.job.text.clone(), t.visual_bounding_rect()));
                }
            }
            texts
        }

        fn key(&mut self, key: Key, modifiers: egui::Modifiers) {
            self.frame(0.02, vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
        }
    }

    #[test]
    fn every_scene_draws_from_start_to_end() {
        for size in [Vec2::new(900.0, 600.0), Vec2::new(1920.0, 1080.0)] {
            let mut run = Run::new(true);
            run.size = size;
            run.frame(0.0, Vec::new());
            for (i, page) in PAGES.iter().enumerate() {
                assert_eq!(run.st.as_ref().unwrap().page, i);
                for _ in 0..(page.period.min(4.0) / 0.25) as usize {
                    let texts = run.frame(0.25, Vec::new());
                    let next = texts.iter().rfind(|(t, _)| ["Let's go", "Next", "Got it, start"].contains(&t.as_str())).unwrap().1;
                    assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(next), "{size:?} {next:?}");
                }
                run.key(Key::ArrowRight, egui::Modifiers::NONE);
            }
            assert!(run.st.is_some() && run.actions.is_empty());
        }
    }

    #[test]
    fn the_words_fit_over_the_buttons() {
        let mut run = Run::new(true);
        run.size = Vec2::new(900.0, 600.0);
        for page in &PAGES {
            let texts = run.frame(1.0, Vec::new());
            let texts = if texts.is_empty() { run.frame(1.0, Vec::new()) } else { texts };
            let button = texts.iter().rfind(|(t, _)| ["Let's go", "Next", "Got it, start"].contains(&t.as_str())).unwrap().1;
            for point in page.points {
                let r = texts.iter().find(|(t, _)| t == point).unwrap().1;
                assert!(r.bottom() < button.top() - 4.0, "{point:?} reaches the buttons: {r:?} {button:?}");
            }
            run.key(Key::ArrowRight, egui::Modifiers::NONE);
        }
    }

    #[test]
    fn a_shortcut_is_only_practice() {
        let mut run = Run::new(true);
        run.key(Key::ArrowRight, egui::Modifiers::NONE);
        run.frame(0.1, Vec::new());
        run.key(Key::D, egui::Modifiers { ctrl: true, shift: true, command: true, ..Default::default() });
        assert!(run.st.as_ref().unwrap().tried[1].is_some());
        assert!(run.actions.is_empty());
        assert!(run.frame(0.1, Vec::new()).iter().any(|(t, _)| t == "✓ Nice!"));

        // A command the user left without a shortcut has nothing to try.
        let mut run = Run::new(true);
        run.keys.insert("pane.split_h".into(), String::new());
        run.key(Key::ArrowRight, egui::Modifiers::NONE);
        assert!(!run.frame(0.1, Vec::new()).iter().any(|(t, _)| t == "Try it now"));
    }

    #[test]
    fn the_first_time_it_ends_only_when_accepted() {
        let mut run = Run::new(true);
        run.frame(0.1, Vec::new());
        run.key(Key::Escape, egui::Modifiers::NONE);
        assert_eq!(run.st.as_ref().unwrap().page, LAST);
        assert!(run.actions.is_empty());
        run.key(Key::Enter, egui::Modifiers::NONE);
        assert!(run.st.is_none() && matches!(run.actions[..], [AppAction::TourDone]));

        // Opened from Settings, it just closes.
        let mut run = Run::new(false);
        run.frame(0.1, Vec::new());
        run.key(Key::Escape, egui::Modifiers::NONE);
        assert!(run.st.is_none());
    }

    #[test]
    fn every_shortcut_shown_is_a_command_with_a_default() {
        let ids = PAGES.iter().filter_map(|p| p.key).chain(KEEP);
        for (id, _) in ids {
            assert!(Combo::parse(crate::keymap::default_text(id)).is_some(), "{id}");
        }
    }

    #[test]
    fn typing_never_cuts_a_character() {
        for n in 0..12 {
            let part = typed("añ…→ok", n as f32, 0.0, 1.0);
            assert!("añ…→ok".starts_with(part));
        }
    }
}
