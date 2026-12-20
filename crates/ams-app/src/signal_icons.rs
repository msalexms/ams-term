//! "Signal" icon family — original vector glyphs for ams-term.
//!
//! Grammar: a 24-unit grid, one optical stroke weight, round caps, mostly
//! orthogonal paths (like a schematic trace) and a single filled **node** as
//! the signature of each glyph. Everything is drawn with the egui painter, so
//! icons stay razor sharp at any size and take any tint.

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

use crate::pixel_icons::PixelIcon;

struct Pen<'a> {
    painter: &'a Painter,
    ox: f32,
    oy: f32,
    k: f32,
    stroke: Stroke,
    col: Color32,
}

impl Pen<'_> {
    #[inline]
    fn p(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.ox + x * self.k, self.oy + y * self.k)
    }

    fn caps(&self, a: (f32, f32), b: (f32, f32)) {
        if self.col.a() == 255 {
            let r = self.stroke.width * 0.5;
            self.painter.circle_filled(self.p(a.0, a.1), r, self.col);
            self.painter.circle_filled(self.p(b.0, b.1), r, self.col);
        }
    }

    /// Open polyline with round caps.
    fn line(&self, pts: &[(f32, f32)]) {
        if pts.len() == 2 {
            let a = self.p(pts[0].0, pts[0].1);
            let b = self.p(pts[1].0, pts[1].1);
            self.painter.line_segment([a, b], self.stroke);
            self.caps(pts[0], pts[1]);
            return;
        }
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.p(x, y)).collect();
        self.painter.add(Shape::line(v, self.stroke));
        if let (Some(&a), Some(&b)) = (pts.first(), pts.last()) {
            self.caps(a, b);
        }
    }

    /// Closed polygon outline.
    fn poly(&self, pts: &[(f32, f32)]) {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.p(x, y)).collect();
        self.painter.add(Shape::closed_line(v, self.stroke));
    }

    fn rrect(&self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
        let rect = Rect::from_min_max(self.p(x0, y0), self.p(x1, y1));
        let cr = CornerRadius::same((r * self.k).round().clamp(0.0, 20.0) as u8);
        self.painter
            .rect_stroke(rect, cr, self.stroke, StrokeKind::Middle);
    }

    /// The signature node: a solid dot.
    fn node(&self, x: f32, y: f32, r: f32) {
        self.painter
            .circle_filled(self.p(x, y), (r * self.k).max(1.2), self.col);
    }

    fn ring(&self, x: f32, y: f32, r: f32) {
        self.painter
            .circle_stroke(self.p(x, y), r * self.k, self.stroke);
    }

    fn arc(&self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Vec<(f32, f32)> {
        let steps = 20;
        let pts: Vec<(f32, f32)> = (0..=steps)
            .map(|i| {
                let t = i as f32 / steps as f32;
                let a = (a0 + (a1 - a0) * t).to_radians();
                (cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        self.line(&pts);
        pts
    }

    fn arrow_head(&self, tip: (f32, f32), dx: f32, dy: f32) {
        // (dx, dy) is the unit direction the arrow points to.
        let (px, py) = (-dy, dx);
        let back = 3.4;
        let side = 3.4;
        self.line(&[
            (tip.0 - dx * back + px * side, tip.1 - dy * back + py * side),
            tip,
            (tip.0 - dx * back - px * side, tip.1 - dy * back - py * side),
        ]);
    }

    fn page(&self) {
        self.line(&[
            (14.0, 3.5),
            (6.5, 3.5),
            (6.5, 20.5),
            (17.5, 20.5),
            (17.5, 7.0),
            (14.0, 3.5),
            (14.0, 7.0),
            (17.5, 7.0),
        ]);
    }

    fn folder(&self) {
        self.line(&[
            (4.0, 18.5),
            (4.0, 5.5),
            (9.5, 5.5),
            (11.5, 8.0),
            (20.0, 8.0),
            (20.0, 18.5),
            (4.0, 18.5),
        ]);
    }
}

/// The ams-term app mark: the real app icon (`assets/icon-256.png`). It is resampled on the
/// CPU (Lanczos plus a light sharpen) to the exact device-pixel size it is drawn at and then
/// painted 1:1 on the pixel grid, so it stays crisp at toolbar sizes. Every icon pack uses it.
pub fn draw_app_logo(painter: &Painter, rect: Rect) {
    const PNG: &[u8] = include_bytes!("../../../assets/icon-256.png");
    let ctx = painter.ctx();
    let ppp = ctx.pixels_per_point();
    let px = (rect.width().min(rect.height()) * ppp).round().clamp(8.0, 512.0) as u32;
    let id = egui::Id::unique(("ams_app_logo_texture", px));
    let tex = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)).or_else(|| {
        let src = image::load_from_memory(PNG).ok()?.to_rgba8();
        let mut img = image::imageops::resize(&src, px, px, image::imageops::FilterType::Lanczos3);
        if px <= 48 {
            img = image::imageops::unsharpen(&img, 0.6, 2);
        }
        let color = egui::ColorImage::from_rgba_unmultiplied(
            [px as usize, px as usize],
            img.as_raw(),
        );
        let handle = ctx.load_texture(
            format!("ams_app_logo_{px}"),
            color,
            egui::TextureOptions::LINEAR,
        );
        ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
        Some(handle)
    });
    if let Some(tex) = tex {
        // Snap to whole device pixels so the texture maps 1:1 onto the screen.
        let side = px as f32 / ppp;
        let c = rect.center();
        let min = Pos2::new(
            ((c.x - side * 0.5) * ppp).round() / ppp,
            ((c.y - side * 0.5) * ppp).round() / ppp,
        );
        painter.image(
            tex.id(),
            Rect::from_min_size(min, egui::Vec2::splat(side)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

pub fn draw_signal_icon(painter: &Painter, icon: PixelIcon, rect: Rect, tint: Color32) {
    let s = rect.width().min(rect.height()).max(4.0);
    let w = (s * 0.088).clamp(1.15, 2.3);
    let pen = Pen {
        painter,
        ox: rect.center().x - s * 0.5,
        oy: rect.center().y - s * 0.5,
        k: s / 24.0,
        stroke: Stroke::new(w, tint),
        col: tint,
    };

    match icon {
        // ---------------------------------------------------------- brand
        PixelIcon::Logo => draw_app_logo(painter, rect),

        // ------------------------------------------------------- app chrome
        PixelIcon::NewSession => {
            pen.line(&[(12.0, 5.0), (12.0, 19.0)]);
            pen.line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        PixelIcon::Home => {
            pen.line(&[
                (4.0, 11.0),
                (12.0, 4.0),
                (20.0, 11.0),
            ]);
            pen.line(&[(6.5, 9.5), (6.5, 20.0), (17.5, 20.0), (17.5, 9.5)]);
            pen.node(12.0, 15.0, 1.6);
        }
        PixelIcon::SplitSingle => {
            pen.rrect(4.0, 5.0, 20.0, 19.0, 2.5);
            pen.node(8.0, 9.0, 1.3);
        }
        PixelIcon::SplitH => {
            pen.rrect(4.0, 5.0, 20.0, 19.0, 2.5);
            pen.line(&[(12.0, 5.0), (12.0, 19.0)]);
        }
        PixelIcon::SplitV => {
            pen.rrect(4.0, 5.0, 20.0, 19.0, 2.5);
            pen.line(&[(4.0, 12.0), (20.0, 12.0)]);
        }
        PixelIcon::SplitQuad => {
            pen.rrect(4.0, 5.0, 20.0, 19.0, 2.5);
            pen.line(&[(12.0, 5.0), (12.0, 19.0)]);
            pen.line(&[(4.0, 12.0), (20.0, 12.0)]);
        }
        PixelIcon::MultiExec => {
            // One source fanning out to three targets.
            pen.node(5.0, 12.0, 1.9);
            pen.line(&[(5.0, 12.0), (11.0, 12.0)]);
            pen.line(&[(11.0, 5.5), (11.0, 18.5)]);
            pen.line(&[(11.0, 5.5), (18.0, 5.5)]);
            pen.line(&[(11.0, 12.0), (18.0, 12.0)]);
            pen.line(&[(11.0, 18.5), (18.0, 18.5)]);
            pen.node(19.5, 5.5, 1.5);
            pen.node(19.5, 12.0, 1.5);
            pen.node(19.5, 18.5, 1.5);
        }
        PixelIcon::Sftp => {
            // A folder with a link trace to a remote node: files of the server.
            pen.line(&[
                (3.5, 18.0),
                (3.5, 5.0),
                (8.5, 5.0),
                (10.5, 7.5),
                (16.5, 7.5),
                (16.5, 10.0),
            ]);
            pen.line(&[(3.5, 18.0), (12.5, 18.0)]);
            pen.line(&[(3.5, 10.5), (13.0, 10.5)]);
            pen.line(&[(16.5, 13.0), (16.5, 16.0), (19.0, 16.0)]);
            pen.node(19.8, 16.0, 1.9);
        }
        PixelIcon::Tunnel => {
            // A tunnel mouth with traffic running through it.
            pen.line(&[(4.5, 19.5), (4.5, 12.0)]);
            pen.line(&[(19.5, 19.5), (19.5, 12.0)]);
            pen.arc(12.0, 12.0, 7.5, 180.0, 360.0);
            pen.line(&[(2.5, 19.5), (21.5, 19.5)]);
            pen.node(8.0, 15.5, 1.5);
            pen.line(&[(10.5, 15.5), (15.5, 15.5)]);
            pen.arrow_head((16.2, 15.5), 1.0, 0.0);
        }
        PixelIcon::Snippets => {
            // A stack of saved commands: a prompt card in front of another.
            pen.line(&[(8.0, 4.5), (19.5, 4.5), (19.5, 15.0)]);
            pen.rrect(4.0, 8.0, 16.0, 20.0, 2.5);
            pen.line(&[(7.0, 11.8), (9.6, 14.0), (7.0, 16.2)]);
            pen.node(12.8, 16.2, 1.4);
        }
        PixelIcon::AiRobot => {
            pen.rrect(5.5, 8.0, 18.5, 19.0, 3.0);
            pen.line(&[(12.0, 8.0), (12.0, 4.5)]);
            pen.node(12.0, 3.8, 1.4);
            pen.node(9.5, 13.0, 1.5);
            pen.node(14.5, 13.0, 1.5);
            pen.line(&[(9.5, 16.2), (14.5, 16.2)]);
        }
        PixelIcon::AiSpark => {
            pen.poly(&[
                (12.0, 3.0),
                (14.0, 9.5),
                (21.0, 12.0),
                (14.0, 14.5),
                (12.0, 21.0),
                (10.0, 14.5),
                (3.0, 12.0),
                (10.0, 9.5),
            ]);
        }
        PixelIcon::Search => {
            painter.circle_stroke(pen.p(10.5, 10.5), 5.8 * pen.k, pen.stroke);
            pen.line(&[(14.8, 14.8), (20.0, 20.0)]);
        }
        PixelIcon::CommandPalette => {
            pen.rrect(4.5, 4.5, 19.5, 19.5, 4.0);
            pen.line(&[(9.5, 15.5), (14.5, 8.5)]);
        }
        PixelIcon::Settings => {
            // Three faders with offset knobs.
            for (y, x) in [(6.5_f32, 8.5_f32), (12.0, 15.5), (17.5, 10.5)] {
                pen.line(&[(4.5, y), (x - 2.6, y)]);
                pen.line(&[(x + 2.6, y), (19.5, y)]);
                pen.ring(x, y, 1.9);
            }
        }
        PixelIcon::SidebarDock => {
            pen.rrect(4.0, 5.0, 20.0, 19.0, 2.5);
            pen.line(&[(9.5, 5.0), (9.5, 19.0)]);
            pen.node(6.75, 9.0, 0.9);
        }
        PixelIcon::ExportLog => {
            pen.line(&[(13.0, 3.5), (5.5, 3.5), (5.5, 20.5), (15.5, 20.5), (15.5, 16.0)]);
            pen.line(&[(10.0, 12.0), (20.0, 12.0)]);
            pen.arrow_head((20.2, 12.0), 1.0, 0.0);
        }

        // -------------------------------------------------- protocols/shells
        PixelIcon::SshServer => {
            pen.rrect(4.5, 4.5, 19.5, 10.5, 2.5);
            pen.rrect(4.5, 13.5, 19.5, 19.5, 2.5);
            pen.node(8.0, 7.5, 1.3);
            pen.node(8.0, 16.5, 1.3);
            pen.line(&[(12.5, 7.5), (16.0, 7.5)]);
            pen.line(&[(12.5, 16.5), (16.0, 16.5)]);
        }
        PixelIcon::ShellPowerShell => {
            pen.line(&[(5.5, 7.0), (11.5, 12.0), (5.5, 17.0)]);
            pen.line(&[(13.5, 17.5), (19.0, 17.5)]);
        }
        PixelIcon::ShellCmd => {
            pen.rrect(3.5, 5.5, 20.5, 18.5, 2.5);
            pen.line(&[(7.5, 9.5), (10.5, 12.0), (7.5, 14.5)]);
            pen.line(&[(12.5, 14.8), (16.0, 14.8)]);
        }
        PixelIcon::ShellWsl => {
            pen.line(&[(4.5, 6.5), (10.0, 12.0), (4.5, 17.5)]);
            pen.line(&[(11.5, 6.5), (17.0, 12.0), (11.5, 17.5)]);
            pen.node(20.0, 17.5, 1.5);
        }
        PixelIcon::ShellBash => {
            pen.line(&[(5.5, 7.0), (11.5, 12.0), (5.5, 17.0)]);
            pen.node(17.0, 16.5, 2.0);
        }
        PixelIcon::QuickConnect => {
            pen.poly(&[
                (13.5, 3.0),
                (5.5, 13.5),
                (11.0, 13.5),
                (10.0, 21.0),
                (18.5, 10.0),
                (13.0, 10.0),
            ]);
        }

        // ------------------------------------------------------------ files
        PixelIcon::FolderClosed => pen.folder(),
        PixelIcon::FolderOpen => {
            pen.line(&[
                (4.0, 18.5),
                (4.0, 5.5),
                (9.5, 5.5),
                (11.5, 8.0),
                (18.0, 8.0),
                (18.0, 10.5),
            ]);
            pen.line(&[(4.0, 18.5), (6.8, 10.5), (21.0, 10.5), (18.2, 18.5), (4.0, 18.5)]);
        }
        PixelIcon::FileText => {
            pen.page();
            pen.line(&[(9.5, 12.0), (14.5, 12.0)]);
            pen.line(&[(9.5, 15.5), (14.5, 15.5)]);
        }
        PixelIcon::FileCode => {
            pen.page();
            pen.line(&[(10.6, 11.6), (8.6, 14.0), (10.6, 16.4)]);
            pen.line(&[(13.4, 11.6), (15.4, 14.0), (13.4, 16.4)]);
        }
        PixelIcon::FileArchive => {
            pen.page();
            pen.node(12.0, 9.5, 0.95);
            pen.node(12.0, 12.5, 0.95);
            pen.rrect(10.6, 14.4, 13.4, 18.0, 0.8);
        }
        PixelIcon::FileBinary => {
            pen.page();
            pen.rrect(8.8, 11.4, 11.4, 16.4, 1.2);
            pen.line(&[(14.4, 11.4), (14.4, 16.4)]);
        }
        PixelIcon::FileParent => {
            pen.line(&[(18.5, 18.5), (18.5, 9.0), (6.5, 9.0)]);
            pen.arrow_head((6.2, 9.0), -1.0, 0.0);
        }
        PixelIcon::StarOutline | PixelIcon::StarFilled => {
            let c = pen.p(12.0, 12.4);
            let pts: Vec<Pos2> = (0..10)
                .map(|i| {
                    let a = (-90.0 + i as f32 * 36.0).to_radians();
                    let r = if i % 2 == 0 { 9.0 } else { 4.1 } * pen.k;
                    Pos2::new(c.x + r * a.cos(), c.y + r * a.sin())
                })
                .collect();
            if icon == PixelIcon::StarFilled {
                for i in 0..10 {
                    painter.add(Shape::convex_polygon(
                        vec![c, pts[i], pts[(i + 1) % 10]],
                        tint,
                        Stroke::NONE,
                    ));
                }
            }
            painter.add(Shape::closed_line(pts, pen.stroke));
        }

        // ---------------------------------------------------------- actions
        PixelIcon::Upload => {
            pen.line(&[(12.0, 17.5), (12.0, 5.0)]);
            pen.arrow_head((12.0, 4.8), 0.0, -1.0);
            pen.line(&[(5.5, 20.0), (18.5, 20.0)]);
        }
        PixelIcon::Download => {
            pen.line(&[(12.0, 4.5), (12.0, 16.5)]);
            pen.arrow_head((12.0, 16.8), 0.0, 1.0);
            pen.line(&[(5.5, 20.0), (18.5, 20.0)]);
        }
        PixelIcon::NewFolder => {
            pen.folder();
            pen.line(&[(12.0, 11.0), (12.0, 16.0)]);
            pen.line(&[(9.5, 13.5), (14.5, 13.5)]);
        }
        PixelIcon::Trash => {
            pen.line(&[(5.0, 7.0), (19.0, 7.0)]);
            pen.line(&[(10.0, 7.0), (10.0, 4.5), (14.0, 4.5), (14.0, 7.0)]);
            pen.line(&[(6.8, 7.0), (7.8, 20.0), (16.2, 20.0), (17.2, 7.0)]);
            pen.line(&[(10.5, 10.5), (10.5, 16.5)]);
            pen.line(&[(13.5, 10.5), (13.5, 16.5)]);
        }
        PixelIcon::Refresh => {
            let pts = pen.arc(12.0, 12.0, 7.5, -50.0, 235.0);
            let tip = *pts.last().unwrap();
            // Head tangent to the arc end.
            let a = 235.0_f32.to_radians();
            let (dx, dy) = (-a.sin(), a.cos());
            pen.arrow_head(tip, dx, dy);
        }
        PixelIcon::Edit => {
            pen.poly(&[
                (4.5, 19.5),
                (5.5, 14.8),
                (15.5, 4.8),
                (19.2, 8.5),
                (9.2, 18.5),
            ]);
            pen.line(&[(13.2, 7.1), (16.9, 10.8)]);
        }
        PixelIcon::Play => {
            pen.poly(&[(8.0, 5.0), (19.0, 12.0), (8.0, 19.0)]);
        }
        PixelIcon::Copy => {
            pen.rrect(4.5, 9.0, 15.0, 20.0, 2.2);
            pen.line(&[(9.0, 6.0), (9.0, 4.5), (19.5, 4.5), (19.5, 15.0), (18.0, 15.0)]);
        }
        PixelIcon::Key => {
            pen.ring(8.0, 15.5, 3.4);
            pen.line(&[(10.6, 13.0), (19.5, 4.5)]);
            pen.line(&[(16.0, 8.0), (18.5, 10.5)]);
            pen.line(&[(13.4, 10.6), (15.4, 12.6)]);
        }
        PixelIcon::Duplicate => {
            pen.rrect(4.5, 9.0, 15.0, 20.0, 2.2);
            pen.line(&[(9.0, 6.0), (9.0, 4.5), (19.5, 4.5), (19.5, 15.0), (18.0, 15.0)]);
            pen.line(&[(9.75, 12.5), (9.75, 16.5)]);
            pen.line(&[(7.75, 14.5), (11.75, 14.5)]);
        }
        PixelIcon::Close => {
            pen.line(&[(6.0, 6.0), (18.0, 18.0)]);
            pen.line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
    }
}
