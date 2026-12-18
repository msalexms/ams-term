//! Horizontal arrangement of the workspace columns (sessions, terminal, editor, files).
//!
//! Pure geometry so it can be tested: the app decides *what* sits in each segment, this decides
//! *where*. Segments can be scaled in and out, which is how picking a column up and dropping it
//! elsewhere animates.

use egui::{Pos2, Rect, Vec2};

/// Default space between columns (and the grab area of the divider that sits in it).
#[cfg(test)]
pub const GAP: f32 = 12.0;

static GAP_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4140_0000); // 12.0

/// Current space between islands (Settings → Appearance), in pixels.
pub fn gap() -> f32 {
    f32::from_bits(GAP_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

/// Sets the space between islands; the window margin follows it.
pub fn set_gap(px: f32) {
    GAP_BITS.store(px.clamp(2.0, 32.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// Space between the outermost columns and the window edge (same as the gap).
pub fn edge() -> f32 {
    gap()
}

/// One thing in the row: a pane, a collapsing placeholder or a drop slot.
#[derive(Debug, Clone, Copy)]
pub struct SegIn {
    /// Fixed width in pixels, already scaled by how "open" the segment is.
    pub fixed: Option<f32>,
    /// Share of the leftover space for flexible segments (terminal, editor).
    pub weight: f32,
    /// Trailing gap, already scaled by how "open" the segment is.
    pub gap: f32,
}

/// Rectangles for `segs`, left to right, filling `body` with `edge()` margins.
pub fn place(body: Rect, segs: &[SegIn]) -> Vec<Rect> {
    // The last segment's trailing gap lands inside the right margin.
    let available = (body.width() - 2.0 * edge() + gap()).max(0.0);
    let fixed: f32 = segs.iter().map(|s| s.fixed.unwrap_or(0.0)).sum();
    let gaps: f32 = segs.iter().map(|s| s.gap).sum();
    let weights: f32 = segs.iter().filter(|s| s.fixed.is_none()).map(|s| s.weight).sum();
    let flex = (available - fixed - gaps).max(0.0);
    let mut x = body.left() + edge();
    let mut out = Vec::with_capacity(segs.len());
    for s in segs {
        let w = match s.fixed {
            Some(w) => w,
            None if weights > 0.0 => flex * s.weight / weights,
            None => 0.0,
        };
        out.push(Rect::from_min_size(Pos2::new(x, body.top()), Vec2::new(w, body.height())));
        x += w + s.gap;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> Rect {
        Rect::from_min_size(Pos2::new(0.0, 40.0), Vec2::new(1200.0, 700.0))
    }

    #[test]
    fn columns_fill_the_body_with_gaps() {
        let segs = [
            SegIn { fixed: Some(300.0), weight: 0.0, gap: GAP },
            SegIn { fixed: None, weight: 1.0, gap: GAP },
            SegIn { fixed: Some(360.0), weight: 0.0, gap: GAP },
        ];
        let r = place(body(), &segs);
        assert_eq!(r[0].left(), edge());
        assert_eq!(r[0].width(), 300.0);
        assert!((r[1].left() - (r[0].right() + GAP)).abs() < 0.01);
        assert!((r[2].left() - (r[1].right() + GAP)).abs() < 0.01);
        assert!((r[2].right() - (1200.0 - edge())).abs() < 0.01, "right margin: {}", r[2].right());
        assert_eq!(r[1].height(), 700.0);
    }

    #[test]
    fn flexible_columns_share_by_weight() {
        let segs = [
            SegIn { fixed: None, weight: 0.5, gap: GAP },
            SegIn { fixed: Some(200.0), weight: 0.0, gap: GAP },
            SegIn { fixed: None, weight: 0.5, gap: GAP },
        ];
        let r = place(body(), &segs);
        assert!((r[0].width() - r[2].width()).abs() < 0.01);
        assert!(r[1].center().x > r[0].center().x && r[1].center().x < r[2].center().x);
    }

    #[test]
    fn a_collapsed_segment_takes_no_room() {
        let with = [
            SegIn { fixed: Some(0.0), weight: 0.0, gap: 0.0 },
            SegIn { fixed: None, weight: 1.0, gap: GAP },
        ];
        let without = [SegIn { fixed: None, weight: 1.0, gap: GAP }];
        assert!((place(body(), &with)[1].width() - place(body(), &without)[0].width()).abs() < 0.01);
    }
}
