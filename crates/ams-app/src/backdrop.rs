//! The user's own backdrop: a base colour with soft coloured glows that can
//! drift slowly like a lava lamp. Drawn as small gradient meshes on the GPU
//! (no image to regenerate), so moving it costs next to nothing.

use ams_core::CustomBackdrop;
use egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Vec2};

/// Rings and segments of each glow's gradient mesh.
const RINGS: usize = 10;
const SEGS: usize = 56;

/// Where glow `i` is at time `t` (seconds) and its radius, in `rect`.
pub fn blob_at(cb: &CustomBackdrop, i: usize, rect: Rect, t: f64) -> (Pos2, f32) {
    let b = cb.blobs[i];
    let dim = rect.width().max(rect.height());
    let base = rect.min + Vec2::new(b.x * rect.width(), b.y * rect.height());
    let m = cb.motion.clamp(0.0, 1.0);
    if m <= 0.001 {
        return (base, b.size * dim * 0.5);
    }
    // Each glow has its own slow, never-repeating-looking path: two sines per axis at
    // unrelated rates, plus a long rise and fall like wax in a lava lamp.
    let speed = 0.12 + m * 0.55;
    let t = t as f32 * speed;
    let k = i as f32;
    let wobble = Vec2::new(
        (t * (0.71 + k * 0.13) + k * 1.7).sin() + 0.5 * (t * (0.37 + k * 0.07) + k * 4.1).sin(),
        (t * (0.53 + k * 0.11) + k * 2.3).cos() + 0.5 * (t * (0.29 + k * 0.05) + k * 0.9).cos(),
    ) * (m * 0.07 * dim);
    let rise = Vec2::new(0.0, (t * (0.21 + k * 0.04) + k * 2.9).sin() * m * 0.16 * rect.height());
    let breathe = 1.0 + 0.12 * m * (t * (0.43 + k * 0.09) + k).sin();
    (base + wobble + rise, b.size * dim * 0.5 * breathe)
}

/// How long a frame of the moving backdrop can stay: each step moves a glow by about 0.15 % of
/// the window, too little to see on such soft gradients. Every step repaints the whole window.
pub fn frame_time(cb: &CustomBackdrop) -> std::time::Duration {
    let m = cb.motion.clamp(0.001, 1.0);
    let window_per_sec = (0.12 + m * 0.55) * m * 0.115;
    std::time::Duration::from_secs_f32((0.0015 / window_per_sec).clamp(0.066, 0.125))
}

/// The backdrop as this theme can use it. One made for the other brightness would hide the text
/// and icons drawn straight on it, so it takes the theme's own background and only a breath of
/// its colours; what the user saved doesn't change.
pub fn for_theme<'a>(cb: &'a CustomBackdrop, theme: &crate::theme::AppTheme) -> std::borrow::Cow<'a, CustomBackdrop> {
    let [r, g, b] = cb.base.map(f32::from);
    if (0.299 * r + 0.587 * g + 0.114 * b < 128.0) == theme.is_dark_ui {
        return std::borrow::Cow::Borrowed(cb);
    }
    let mut out = cb.clone();
    let base = [theme.bg_rail.r(), theme.bg_rail.g(), theme.bg_rail.b()];
    out.base = base;
    for blob in &mut out.blobs {
        blob.color = std::array::from_fn(|i| (f32::from(blob.color[i]) * 0.22 + f32::from(base[i]) * 0.78) as u8);
    }
    std::borrow::Cow::Owned(out)
}

/// Paints the backdrop in `rect` at time `t`, `alpha` scaling everything (window tint).
pub fn paint(painter: &Painter, rect: Rect, cb: &CustomBackdrop, t: f64, alpha: f32) {
    let [r, g, b] = cb.base;
    painter.rect_filled(
        rect,
        0.0,
        Color32::from_rgba_unmultiplied(r, g, b, (alpha * 255.0).round() as u8),
    );
    paint_glows(painter, rect, cb, t, alpha);
}

/// Only the glows (for previews that draw their own base).
pub fn paint_glows(painter: &Painter, rect: Rect, cb: &CustomBackdrop, t: f64, alpha: f32) {
    for i in 0..cb.blobs.len() {
        let (c, radius) = blob_at(cb, i, rect, t);
        glow(painter, c, radius, cb.blobs[i].color, 0.85 * alpha);
    }
}

/// One soft radial glow: a gaussian-like fall-off to fully transparent at `radius`.
fn glow(painter: &Painter, c: Pos2, radius: f32, rgb: [u8; 3], peak: f32) {
    if radius < 1.0 || peak <= 0.0 {
        return;
    }
    let col = |a: f32| Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], (a.clamp(0.0, 1.0) * 255.0) as u8);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, col(peak));
    let dirs: Vec<Vec2> = (0..SEGS)
        .map(|s| {
            let a = s as f32 / SEGS as f32 * std::f32::consts::TAU;
            Vec2::new(a.cos(), a.sin())
        })
        .collect();
    for ring in 1..=RINGS {
        let f = ring as f32 / RINGS as f32;
        let a = peak * (-4.0 * f * f).exp() * (1.0 - f.powi(4));
        for d in &dirs {
            mesh.colored_vertex(c + *d * (radius * f), col(a));
        }
    }
    let n = SEGS as u32;
    for s in 0..n {
        mesh.add_triangle(0, 1 + s, 1 + (s + 1) % n);
    }
    for ring in 1..RINGS as u32 {
        let a0 = 1 + (ring - 1) * n;
        let b0 = 1 + ring * n;
        for s in 0..n {
            let s1 = (s + 1) % n;
            mesh.add_triangle(a0 + s, b0 + s, b0 + s1);
            mesh.add_triangle(a0 + s, b0 + s1, a0 + s1);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// A pleasant random backdrop: a dark base and 3–4 glows of related hues.
pub fn random(seed: u64) -> CustomBackdrop {
    let mut x = seed | 1;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % 10_000) as f32 / 10_000.0
    };
    let hue0 = next() * 360.0;
    let n = 3 + (next() * 2.0) as usize;
    let blobs = (0..n)
        .map(|i| {
            let hue = (hue0 + i as f32 * (40.0 + next() * 50.0)) % 360.0;
            ams_core::BackdropBlob {
                color: hsv(hue, 0.65 + next() * 0.3, 0.8 + next() * 0.2),
                x: 0.1 + next() * 0.8,
                y: 0.1 + next() * 0.8,
                size: 0.35 + next() * 0.25,
            }
        })
        .collect();
    let base = hsv(hue0, 0.6, 0.09);
    CustomBackdrop { base, blobs, motion: 0.2 + next() * 0.5 }
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let hp = (h / 60.0) % 6.0;
    let x = c * (1.0 - ((hp % 2.0) - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let f = |u: f32| ((u + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [f(r), f(g), f(b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_backdrop_keeps_glows_where_they_were_placed() {
        let cb = CustomBackdrop { motion: 0.0, ..CustomBackdrop::default() };
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 500.0));
        let (a, ra) = blob_at(&cb, 0, rect, 0.0);
        let (b, rb) = blob_at(&cb, 0, rect, 123.0);
        assert_eq!(a, b);
        assert_eq!(ra, rb);
        let bl = cb.blobs[0];
        assert!((a.x - bl.x * 1000.0).abs() < 0.01 && (a.y - bl.y * 500.0).abs() < 0.01);
    }

    #[test]
    fn moving_backdrop_drifts_but_stays_near_its_place() {
        let cb = CustomBackdrop { motion: 1.0, ..CustomBackdrop::default() };
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 500.0));
        let (a, _) = blob_at(&cb, 1, rect, 0.0);
        let (b, _) = blob_at(&cb, 1, rect, 7.0);
        assert!(a.distance(b) > 1.0, "it should move");
        let home = Pos2::new(cb.blobs[1].x * 1000.0, cb.blobs[1].y * 500.0);
        assert!(b.distance(home) < 300.0, "but not wander off");
    }

    #[test]
    fn a_backdrop_never_has_the_brightness_of_the_other_kind_of_theme() {
        let lum = |c: [u8; 3]| c.iter().map(|&v| u32::from(v)).sum::<u32>() / 3;
        let mut all: Vec<_> = CustomBackdrop::presets().into_iter().map(|(_, cb)| cb).collect();
        all.push(CustomBackdrop { base: [240, 238, 230], ..CustomBackdrop::default() });
        for name in ams_core::ThemeName::ALL {
            let theme = crate::theme::AppTheme::from_name(name);
            for cb in &all {
                let shown = for_theme(cb, &theme);
                assert_eq!(lum(shown.base) < 128, theme.is_dark_ui, "{name:?}");
                if (lum(cb.base) < 128) == theme.is_dark_ui {
                    assert_eq!(*shown, *cb, "its own kind stays as it was made");
                } else {
                    assert!(shown.blobs.iter().all(|b| (lum(b.color) < 128) == theme.is_dark_ui), "{name:?}");
                }
            }
        }
    }

    #[test]
    fn random_backdrops_are_valid() {
        for seed in 1..50 {
            let cb = random(seed);
            assert!((3..=CustomBackdrop::MAX_BLOBS).contains(&cb.blobs.len()));
            assert!(cb.blobs.iter().all(|b| (0.0..=1.0).contains(&b.x) && (0.0..=1.0).contains(&b.y)));
        }
    }
}
