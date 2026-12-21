//! Binary-space-partitioning (BSP) 2D tiling layout engine.
//!
//! Treats terminals, the code editor, Sessions and Files as uniform floating island tiles separated
//! by transparent gaps (`columns::gap()`). Any tile can be dragged and dropped onto Left / Right / Top / Bottom
//! or Swap of any other tile or onto the outer workspace edges.

use egui::{Pos2, Rect, Vec2};

use crate::split_pane::{LayoutPreset, PaneId, SplitDir};

pub const MIN_FILES_WIDTH: f32 = 190.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TileKind {
    Terminal(PaneId),
    Editor,
    /// Second editor group, opened to the side of the main one.
    EditorSide,
    Sessions,
    Files,
}

impl TileKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Terminal(_) => "Terminal",
            Self::Editor => "Editor",
            Self::EditorSide => "Editor (side)",
            Self::Sessions => "Sessions",
            Self::Files => "Files",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropZone {
    Left,
    Right,
    Top,
    Bottom,
    Swap,
}

impl DropZone {
    pub fn label(self, is_edge: bool) -> &'static str {
        match (self, is_edge) {
            (Self::Left, true) => "Dock Left",
            (Self::Right, true) => "Dock Right",
            (Self::Top, true) => "Dock Top",
            (Self::Bottom, true) => "Dock Bottom",
            (Self::Left, false) => "Split Left",
            (Self::Right, false) => "Split Right",
            (Self::Top, false) => "Split Top",
            (Self::Bottom, false) => "Split Bottom",
            (Self::Swap, _) => "Swap",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropTarget {
    OnTile { target: TileKind, zone: DropZone },
    WorkspaceEdge(DropZone),
}

#[derive(Debug, Clone)]
pub enum TileNode {
    Leaf(TileKind),
    Split {
        dir: SplitDir,
        ratio: f32,
        first: Box<TileNode>,
        second: Box<TileNode>,
    },
}

#[derive(Debug, Clone)]
pub struct TileDivider {
    pub path: Vec<u8>,
    pub dir: SplitDir,
    pub rect: Rect,
    pub avail: f32,
    pub first_size: f32,
}

/// Where a hidden group of tiles sat: beside which tiles, on which side and at what share.
/// Showing it again wraps those same tiles in the current tree, so rearrangements made while
/// it was hidden are kept and nothing else moves.
#[derive(Debug, Clone)]
pub struct TileSlot {
    group: TileNode,
    dir: SplitDir,
    ratio: f32,
    group_first: bool,
    sibling: Vec<TileKind>,
    /// Tiles that were hidden too at the time. They may come back between the group and its
    /// neighbours, so the group goes around them instead of squeezing in next to one tile.
    absent: Vec<TileKind>,
}

#[derive(Clone)]
enum TermProj {
    Leaf,
    Split(SplitDir, Box<TermProj>, Box<TermProj>),
}

impl TileNode {
    pub fn contains(&self, target: &TileKind) -> bool {
        match self {
            Self::Leaf(k) => k == target,
            Self::Split { first, second, .. } => first.contains(target) || second.contains(target),
        }
    }

    /// Number of leaves (tiles of any kind) in the tree.
    pub fn leaf_kinds_len(&self) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Split { first, second, .. } => first.leaf_kinds_len() + second.leaf_kinds_len(),
        }
    }

    /// Every tile kind in the tree, in order.
    pub fn leaves(&self) -> Vec<TileKind> {
        let mut out = Vec::new();
        self.collect_leaves(&mut out);
        out
    }

    fn collect_leaves(&self, out: &mut Vec<TileKind>) {
        match self {
            Self::Leaf(k) => out.push(*k),
            Self::Split { first, second, .. } => {
                first.collect_leaves(out);
                second.collect_leaves(out);
            }
        }
    }

    pub fn terminal_pane_ids(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.collect_terminal_ids(&mut out);
        out
    }

    fn collect_terminal_ids(&self, out: &mut Vec<PaneId>) {
        match self {
            Self::Leaf(TileKind::Terminal(pid)) => out.push(*pid),
            Self::Leaf(_) => {}
            Self::Split { first, second, .. } => {
                first.collect_terminal_ids(out);
                second.collect_terminal_ids(out);
            }
        }
    }

    pub fn terminal_count(&self) -> usize {
        match self {
            Self::Leaf(TileKind::Terminal(_)) => 1,
            Self::Leaf(_) => 0,
            Self::Split { first, second, .. } => {
                first.terminal_count() + second.terminal_count()
            }
        }
    }

    pub fn first_terminal(&self) -> Option<PaneId> {
        match self {
            Self::Leaf(TileKind::Terminal(pid)) => Some(*pid),
            Self::Leaf(_) => None,
            Self::Split { first, second, .. } => first.first_terminal().or_else(|| second.first_terminal()),
        }
    }

    fn terminal_projection(&self) -> Option<TermProj> {
        match self {
            Self::Leaf(TileKind::Terminal(_)) => Some(TermProj::Leaf),
            Self::Leaf(_) => None,
            Self::Split { dir, first, second, .. } => {
                match (first.terminal_projection(), second.terminal_projection()) {
                    (Some(a), Some(b)) => Some(TermProj::Split(*dir, Box::new(a), Box::new(b))),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                }
            }
        }
    }

    pub fn current_terminal_preset(&self) -> LayoutPreset {
        match self.terminal_projection() {
            None | Some(TermProj::Leaf) => LayoutPreset::Single,
            Some(TermProj::Split(SplitDir::Horizontal, a, b)) => {
                if matches!(*a, TermProj::Leaf) && matches!(*b, TermProj::Leaf) {
                    LayoutPreset::TwoCols
                } else {
                    LayoutPreset::FourGrid
                }
            }
            Some(TermProj::Split(SplitDir::Vertical, a, b)) => {
                if matches!(*a, TermProj::Leaf) && matches!(*b, TermProj::Leaf) {
                    LayoutPreset::TwoRows
                } else {
                    LayoutPreset::FourGrid
                }
            }
        }
    }

    pub fn split_tile(
        &mut self,
        target: &TileKind,
        dir: SplitDir,
        new_tile: TileKind,
        place_first: bool,
        ratio: f32,
    ) -> bool {
        match self {
            Self::Leaf(k) if k == target => {
                let existing = Box::new(Self::Leaf(*k));
                let added = Box::new(Self::Leaf(new_tile));
                let (first, second) = if place_first {
                    (added, existing)
                } else {
                    (existing, added)
                };
                *self = Self::Split {
                    dir,
                    ratio: ratio.clamp(0.12, 0.88),
                    first,
                    second,
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.split_tile(target, dir, new_tile, place_first, ratio)
                    || second.split_tile(target, dir, new_tile, place_first, ratio)
            }
        }
    }

    /// Splits the smallest subtree that holds every terminal, so a new tile
    /// (the editor) becomes a full-height column beside the terminal group
    /// rather than squeezing in next to a single pane.
    pub fn split_terminal_group(&mut self, dir: SplitDir, new_tile: TileKind, place_first: bool, ratio: f32) -> bool {
        let total = self.terminal_count();
        if total == 0 {
            return false;
        }
        fn rec(node: &mut TileNode, total: usize, dir: SplitDir, new_tile: TileKind, place_first: bool, ratio: f32) {
            if let TileNode::Split { first, second, .. } = node {
                if first.terminal_count() == total {
                    return rec(first, total, dir, new_tile, place_first, ratio);
                }
                if second.terminal_count() == total {
                    return rec(second, total, dir, new_tile, place_first, ratio);
                }
            }
            node.dock_at_root(dir, new_tile, place_first, ratio);
        }
        rec(self, total, dir, new_tile, place_first, ratio);
        true
    }

    /// A copy of the tree with only its terminals (other tiles pruned, their splits collapsed).
    pub fn terminals_only(&self) -> Option<TileNode> {
        match self {
            Self::Leaf(TileKind::Terminal(_)) => Some(self.clone()),
            Self::Leaf(_) => None,
            Self::Split { dir, ratio, first, second } => match (first.terminals_only(), second.terminals_only()) {
                (Some(a), Some(b)) => Some(Self::Split { dir: *dir, ratio: *ratio, first: Box::new(a), second: Box::new(b) }),
                (a, b) => a.or(b),
            },
        }
    }

    /// Puts a whole group of tiles beside the terminal group (used to join two tabs).
    pub fn attach_beside_terminals(&mut self, group: TileNode, dir: SplitDir, ratio: f32) {
        let total = self.terminal_count();
        fn rec(node: &mut TileNode, total: usize, group: TileNode, dir: SplitDir, ratio: f32) {
            if total > 0
                && let TileNode::Split { first, second, .. } = node
            {
                if first.terminal_count() == total {
                    return rec(first, total, group, dir, ratio);
                }
                if second.terminal_count() == total {
                    return rec(second, total, group, dir, ratio);
                }
            }
            let current = std::mem::replace(node, TileNode::Leaf(TileKind::Editor));
            *node = TileNode::Split {
                dir,
                ratio: ratio.clamp(0.12, 0.88),
                first: Box::new(current),
                second: Box::new(group),
            };
        }
        rec(self, total, group, dir, ratio);
    }

    pub fn dock_at_root(&mut self, dir: SplitDir, new_tile: TileKind, place_first: bool, ratio: f32) {
        let placeholder = Self::Leaf(TileKind::Editor);
        let current = std::mem::replace(self, placeholder);
        let added = Self::Leaf(new_tile);
        let (first, second) = if place_first {
            (added, current)
        } else {
            (current, added)
        };
        *self = Self::Split {
            dir,
            ratio: if new_tile == TileKind::Files && dir == SplitDir::Horizontal {
                ratio.clamp(0.01, 0.99)
            } else { ratio.clamp(0.12, 0.88) },
            first: Box::new(first),
            second: Box::new(second),
        };
    }

    /// Removes `target` and collapses its parent split. Returns `true` only if root itself matched.
    pub fn remove_tile(&mut self, target: &TileKind) -> bool {
        match self {
            Self::Leaf(k) => k == target,
            Self::Split { first, second, .. } => {
                if matches!(first.as_ref(), Self::Leaf(k) if k == target) {
                    *self = (**second).clone();
                    return false;
                }
                if matches!(second.as_ref(), Self::Leaf(k) if k == target) {
                    *self = (**first).clone();
                    return false;
                }
                let _ = first.remove_tile(target);
                let _ = second.remove_tile(target);
                false
            }
        }
    }

    fn node_at(&self, path: &[u8]) -> &TileNode {
        path.iter().fold(self, |node, &step| match node {
            Self::Split { first, second, .. } => if step == 0 { first } else { second },
            Self::Leaf(_) => node,
        })
    }

    fn node_at_mut(&mut self, path: &[u8]) -> &mut TileNode {
        let mut node = self;
        for &step in path {
            node = match node {
                Self::Split { first, second, .. } => if step == 0 { first } else { second },
                Self::Leaf(_) => return node,
            };
        }
        node
    }

    fn path_to(&self, target: &TileKind) -> Option<Vec<u8>> {
        match self {
            Self::Leaf(k) => (k == target).then(Vec::new),
            Self::Split { first, second, .. } => [first, second].into_iter().enumerate().find_map(|(i, child)| {
                child.path_to(target).map(|mut p| {
                    p.insert(0, i as u8);
                    p
                })
            }),
        }
    }

    /// Removes `target` together with the neighbours in `members` that share its subtree
    /// (both editor groups, say) and returns where they were. `None` when the group is the
    /// whole tree or `target` isn't in it; then nothing changes. `absent` lists the tiles
    /// already hidden.
    pub fn take_group(&mut self, target: TileKind, members: &[TileKind], absent: &[TileKind]) -> Option<TileSlot> {
        let mut path = self.path_to(&target)?;
        while let Some((_, parent)) = path.split_last()
            && self.node_at(parent).leaves().iter().all(|k| members.contains(k))
        {
            path.pop();
        }
        let (&side, parent_path) = path.split_last()?;
        let parent = self.node_at_mut(parent_path);
        let Self::Split { dir, ratio, first, second } = parent else { return None };
        let (group, sibling) = if side == 0 { (first, second) } else { (second, first) };
        let slot = TileSlot { group: (**group).clone(), dir: *dir, ratio: *ratio, group_first: side == 0, sibling: sibling.leaves(), absent: absent.to_vec() };
        let rest = (**sibling).clone();
        *parent = rest;
        Some(slot)
    }

    /// Puts a group taken by `take_group` back beside what is left of its old neighbours: the
    /// largest subtree around them that holds only those neighbours and tiles hidden at the
    /// time, else the smallest one that holds them. Tiles of the group shown elsewhere
    /// meanwhile stay there.
    /// Returns `false` (and changes nothing) when none of the neighbours is left.
    pub fn restore_group(&mut self, slot: TileSlot) -> bool {
        let mut group = slot.group;
        for kind in group.leaves() {
            if self.contains(&kind) && group.remove_tile(&kind) {
                return false;
            }
        }
        let anchors: Vec<TileKind> = slot.sibling.iter().filter(|k| self.contains(k)).copied().collect();
        if anchors.is_empty() {
            return false;
        }
        let mut path = Vec::new();
        while let Self::Split { first, second, .. } = self.node_at(&path) {
            if anchors.iter().all(|k| first.contains(k)) {
                path.push(0);
            } else if anchors.iter().all(|k| second.contains(k)) {
                path.push(1);
            } else {
                break;
            }
        }
        let allowed = |k: &TileKind| slot.sibling.contains(k) || slot.absent.contains(k);
        let depth = (0..=path.len()).find(|&d| self.node_at(&path[..d]).leaves().iter().all(allowed)).unwrap_or(path.len());
        let node = self.node_at_mut(&path[..depth]);
        let current = std::mem::replace(node, Self::Leaf(TileKind::Editor));
        let (first, second) = if slot.group_first { (group, current) } else { (current, group) };
        *node = Self::Split { dir: slot.dir, ratio: slot.ratio, first: Box::new(first), second: Box::new(second) };
        true
    }

    /// A copy with only the tiles `keep` accepts; a split left with one side collapses.
    pub fn pruned(&self, keep: &dyn Fn(&TileKind) -> bool) -> Option<TileNode> {
        match self {
            Self::Leaf(k) => keep(k).then(|| self.clone()),
            Self::Split { dir, ratio, first, second } => match (first.pruned(keep), second.pruned(keep)) {
                (Some(a), Some(b)) => Some(Self::Split { dir: *dir, ratio: *ratio, first: Box::new(a), second: Box::new(b) }),
                (a, b) => a.or(b),
            },
        }
    }

    /// Same tiles in the same arrangement, whatever the sizes.
    pub fn same_shape(&self, other: &TileNode) -> bool {
        match (self, other) {
            (Self::Leaf(a), Self::Leaf(b)) => a == b,
            (Self::Split { dir: d1, first: f1, second: s1, .. }, Self::Split { dir: d2, first: f2, second: s2, .. }) => {
                d1 == d2 && f1.same_shape(f2) && s1.same_shape(s2)
            }
            _ => false,
        }
    }

    /// `self` holds the tiles of `shown` (what `pruned(keep)` gives) and more: give the
    /// splits they share the sizes `shown` has now.
    pub fn take_ratios(&mut self, shown: &TileNode, keep: &dyn Fn(&TileKind) -> bool) {
        if let Self::Split { ratio, first, second, .. } = self {
            let has = |n: &TileNode| n.leaves().iter().any(keep);
            match (has(first), has(second), shown) {
                (true, true, Self::Split { ratio: r, first: sf, second: ss, .. }) => {
                    *ratio = *r;
                    first.take_ratios(sf, keep);
                    second.take_ratios(ss, keep);
                }
                (true, false, _) => first.take_ratios(shown, keep),
                (false, true, _) => second.take_ratios(shown, keep),
                _ => {}
            }
        }
    }

    pub fn swap_tiles(&mut self, a: &TileKind, b: &TileKind) -> bool {
        if a == b || !self.contains(a) || !self.contains(b) {
            return false;
        }
        fn rewrite(node: &mut TileNode, a: TileKind, b: TileKind) {
            match node {
                TileNode::Leaf(k) => {
                    if *k == a {
                        *k = b;
                    } else if *k == b {
                        *k = a;
                    }
                }
                TileNode::Split { first, second, .. } => {
                    rewrite(first, a, b);
                    rewrite(second, a, b);
                }
            }
        }
        rewrite(self, *a, *b);
        true
    }

    pub fn move_tile(&mut self, dragged: &TileKind, drop: &DropTarget, default_ratio: f32) -> bool {
        if !self.contains(dragged) {
            return false;
        }
        match *drop {
            DropTarget::OnTile {
                target,
                zone: DropZone::Swap,
            } => self.swap_tiles(dragged, &target),
            DropTarget::OnTile { target, zone } => {
                if target == *dragged || !self.contains(&target) {
                    return false;
                }
                let (dir, place_first) = match zone {
                    DropZone::Left => (SplitDir::Horizontal, true),
                    DropZone::Right => (SplitDir::Horizontal, false),
                    DropZone::Top => (SplitDir::Vertical, true),
                    DropZone::Bottom => (SplitDir::Vertical, false),
                    DropZone::Swap => unreachable!(),
                };
                let backup = self.clone();
                if self.remove_tile(dragged) {
                    *self = backup;
                    return false;
                }
                let ratio = drop_ratio(*dragged, target, dir, place_first);
                if !self.split_tile(&target, dir, *dragged, place_first, ratio) {
                    *self = backup;
                    return false;
                }
                true
            }
            DropTarget::WorkspaceEdge(zone) => {
                if matches!(self, Self::Leaf(_)) || matches!(zone, DropZone::Swap) {
                    return false;
                }
                let backup = self.clone();
                if self.remove_tile(dragged) {
                    *self = backup;
                    return false;
                }
                let r = default_ratio.clamp(if *dragged == TileKind::Files { 0.01 } else { 0.15 }, 0.45);
                match zone {
                    DropZone::Left => self.dock_at_root(SplitDir::Horizontal, *dragged, true, r),
                    DropZone::Right => {
                        self.dock_at_root(SplitDir::Horizontal, *dragged, false, 1.0 - r)
                    }
                    DropZone::Top => self.dock_at_root(SplitDir::Vertical, *dragged, true, r),
                    DropZone::Bottom => {
                        self.dock_at_root(SplitDir::Vertical, *dragged, false, 1.0 - r)
                    }
                    DropZone::Swap => unreachable!(),
                }
                true
            }
        }
    }

    pub fn equalize_ratios(&mut self) {
        if let Self::Split {
            ratio,
            first,
            second,
            ..
        } = self
        {
            let first_side = matches!(first.as_ref(), Self::Leaf(TileKind::Sessions | TileKind::Files));
            let second_side = matches!(second.as_ref(), Self::Leaf(TileKind::Sessions | TileKind::Files));
            *ratio = if first_side && !second_side {
                0.24
            } else if second_side && !first_side {
                0.76
            } else {
                0.5
            };
            first.equalize_ratios();
            second.equalize_ratios();
        }
    }

    /// When the workspace changes size (window resize, a panel toggled), keep
    /// Sessions / Files at the pixel size the user gave them and let terminals
    /// and the editor absorb the difference, instead of scaling everything.
    pub fn keep_side_sizes(&mut self, old: Rect, new: Rect, gap: f32) {
        let Self::Split { dir, ratio, first, second } = self else {
            return;
        };
        let extent = |r: Rect| match dir {
            SplitDir::Horizontal => r.width(),
            SplitDir::Vertical => r.height(),
        };
        let (old_avail, new_avail) = ((extent(old) - gap).max(20.0), (extent(new) - gap).max(20.0));
        let old_first = split_first_size(first, second, *dir, old_avail, *ratio, gap);
        let side = |n: &TileNode| matches!(n, Self::Leaf(TileKind::Sessions | TileKind::Files));
        if (old_avail - new_avail).abs() > 0.5 {
            let px = if side(first) && !side(second) {
                Some(old_first)
            } else if side(second) && !side(first) {
                Some(new_avail - (old_avail - old_first))
            } else {
                None
            };
            if let Some(px) = px {
                *ratio = (px / new_avail).clamp(0.01, 0.99);
            }
        }
        let new_first = split_first_size(first, second, *dir, new_avail, *ratio, gap);
        let parts = |r: Rect, f: f32| match dir {
            SplitDir::Horizontal => (
                Rect::from_min_size(r.min, Vec2::new(f, r.height())),
                Rect::from_min_max(Pos2::new(r.min.x + f + gap, r.min.y), r.max),
            ),
            SplitDir::Vertical => (
                Rect::from_min_size(r.min, Vec2::new(r.width(), f)),
                Rect::from_min_max(Pos2::new(r.min.x, r.min.y + f + gap), r.max),
            ),
        };
        let (o1, o2) = parts(old, old_first);
        let (n1, n2) = parts(new, new_first);
        first.keep_side_sizes(o1, n1, gap);
        second.keep_side_sizes(o2, n2, gap);
    }

    pub fn set_ratio_by_path(&mut self, path: &[u8], new_ratio: f32) {
        let mut cur = self;
        for &step in path {
            match cur {
                Self::Split { first, second, .. } => {
                    cur = if step == 0 { first } else { second };
                }
                Self::Leaf(_) => return,
            }
        }
        if let Self::Split { ratio, dir, first, second } = cur {
            // A percentage floor alone makes Files hundreds of pixels wider on large monitors.
            let files = |n: &TileNode| *dir == SplitDir::Horizontal && matches!(n, Self::Leaf(TileKind::Files));
            *ratio = new_ratio.clamp(if files(first) { 0.01 } else { 0.12 }, if files(second) { 0.99 } else { 0.88 });
        }
    }

    pub fn compute_layout(
        &self,
        rect: Rect,
        gap: f32,
        leaves: &mut Vec<(TileKind, Rect)>,
        dividers: &mut Vec<TileDivider>,
    ) {
        let mut path = Vec::new();
        self.layout_rec(rect, gap, &mut path, leaves, dividers);
    }

    fn layout_rec(
        &self,
        rect: Rect,
        gap: f32,
        path: &mut Vec<u8>,
        leaves: &mut Vec<(TileKind, Rect)>,
        dividers: &mut Vec<TileDivider>,
    ) {
        match self {
            Self::Leaf(kind) => {
                leaves.push((*kind, rect));
            }
            Self::Split {
                dir,
                ratio,
                first,
                second,
            } => {
                match dir {
                    SplitDir::Horizontal => {
                        let avail = (rect.width() - gap).max(20.0);
                        let first_w = split_first_size(first, second, *dir, avail, *ratio, gap);
                        let r1 = Rect::from_min_size(rect.min, Vec2::new(first_w, rect.height()));
                        let div_rect = Rect::from_min_size(
                            Pos2::new(r1.max.x, rect.min.y),
                            Vec2::new(gap, rect.height()),
                        );
                        let r2 = Rect::from_min_max(
                            Pos2::new(div_rect.max.x, rect.min.y),
                            rect.max,
                        );
                        dividers.push(TileDivider {
                            path: path.clone(),
                            dir: *dir,
                            rect: div_rect,
                            avail,
                            first_size: first_w,
                        });
                        path.push(0);
                        first.layout_rec(r1, gap, path, leaves, dividers);
                        path.pop();
                        path.push(1);
                        second.layout_rec(r2, gap, path, leaves, dividers);
                        path.pop();
                    }
                    SplitDir::Vertical => {
                        let avail = (rect.height() - gap).max(20.0);
                        let first_h = split_first_size(first, second, *dir, avail, *ratio, gap);
                        let r1 = Rect::from_min_size(rect.min, Vec2::new(rect.width(), first_h));
                        let div_rect = Rect::from_min_size(
                            Pos2::new(rect.min.x, r1.max.y),
                            Vec2::new(rect.width(), gap),
                        );
                        let r2 = Rect::from_min_max(
                            Pos2::new(rect.min.x, div_rect.max.y),
                            rect.max,
                        );
                        dividers.push(TileDivider {
                            path: path.clone(),
                            dir: *dir,
                            rect: div_rect,
                            avail,
                            first_size: first_h,
                        });
                        path.push(0);
                        first.layout_rec(r1, gap, path, leaves, dividers);
                        path.pop();
                        path.push(1);
                        second.layout_rec(r2, gap, path, leaves, dividers);
                        path.pop();
                    }
                }
            }
        }
    }
}

impl TileKind {
    /// Smallest useful extent of this tile along `dir` (width for horizontal
    /// splits, height for vertical ones). Below this the content stops working:
    /// the Files table loses its columns, the editor its gutter + a few words.
    fn min_extent(self, dir: SplitDir) -> f32 {
        match (self, dir) {
            (Self::Terminal(_), SplitDir::Horizontal) => 200.0,
            (Self::Terminal(_), SplitDir::Vertical) => 96.0,
            (Self::Editor | Self::EditorSide, SplitDir::Horizontal) => 320.0,
            (Self::Editor | Self::EditorSide, SplitDir::Vertical) => 140.0,
            (Self::Sessions, SplitDir::Horizontal) => 200.0,
            (Self::Sessions, SplitDir::Vertical) => 140.0,
            (Self::Files, SplitDir::Horizontal) => MIN_FILES_WIDTH,
            (Self::Files, SplitDir::Vertical) => 160.0,
        }
    }

    /// Largest extent worth giving this tile; past it the space is better spent
    /// on terminals / the editor. Lists (Sessions, Files) only cap their width.
    fn max_extent(self, dir: SplitDir) -> f32 {
        match (self, dir) {
            (Self::Sessions, SplitDir::Horizontal) => 360.0,
            (Self::Files, SplitDir::Horizontal) => 620.0,
            _ => f32::INFINITY,
        }
    }
}

impl TileNode {
    /// Minimum extent of the whole subtree along `dir`.
    fn min_extent(&self, dir: SplitDir, gap: f32) -> f32 {
        match self {
            Self::Leaf(k) => k.min_extent(dir),
            Self::Split { dir: d, first, second, .. } if *d == dir => {
                first.min_extent(dir, gap) + gap + second.min_extent(dir, gap)
            }
            Self::Split { first, second, .. } => {
                first.min_extent(dir, gap).max(second.min_extent(dir, gap))
            }
        }
    }

    /// Maximum useful extent of the subtree along `dir` (∞ when any part of it
    /// can absorb more space).
    fn max_extent(&self, dir: SplitDir, gap: f32) -> f32 {
        match self {
            Self::Leaf(k) => k.max_extent(dir),
            Self::Split { dir: d, first, second, .. } if *d == dir => {
                first.max_extent(dir, gap) + gap + second.max_extent(dir, gap)
            }
            Self::Split { first, second, .. } => {
                first.max_extent(dir, gap).max(second.max_extent(dir, gap))
            }
        }
    }
}

/// Initial share for a tile dropped next to `target`: lists take a slim strip
/// beside a terminal / the editor (and vice versa); equal kinds split evenly.
/// Layout limits then refine it to the per-kind pixel bounds.
fn drop_ratio(dragged: TileKind, target: TileKind, dir: SplitDir, dragged_first: bool) -> f32 {
    let list = |k: TileKind| matches!(k, TileKind::Sessions | TileKind::Files);
    let dragged_share = match (dir, list(dragged), list(target)) {
        (SplitDir::Horizontal, true, false) => 0.28,
        (SplitDir::Horizontal, false, true) => 0.72,
        (SplitDir::Vertical, true, false) => 0.4,
        (SplitDir::Vertical, false, true) => 0.6,
        _ => 0.5,
    };
    if dragged_first { dragged_share } else { 1.0 - dragged_share }
}

/// Size of the first child of a split: the stored ratio, bounded so neither side
/// drops below its content minimum and list tiles don't hog width that a
/// terminal or the editor could use. When the space can't satisfy both
/// minimums, it is shared in proportion to them.
fn split_first_size(
    first: &TileNode,
    second: &TileNode,
    dir: SplitDir,
    avail: f32,
    ratio: f32,
    gap: f32,
) -> f32 {
    let (min1, min2) = (first.min_extent(dir, gap), second.min_extent(dir, gap));
    let (max1, max2) = (first.max_extent(dir, gap), second.max_extent(dir, gap));
    let want = avail * ratio;
    if min1 + min2 > avail {
        return avail * min1 / (min1 + min2);
    }
    let lo = min1.max(avail - max2);
    let hi = (avail - min2).min(max1);
    if lo <= hi {
        want.clamp(lo, hi)
    } else {
        // Both sides are capped and can't fill the space: honour the minimums only.
        want.clamp(min1, avail - min2)
    }
}

/// Resolves which tile drop zone or outer workspace edge corresponds to pointer position `ptr`.
/// Returns `(DropTarget, preview_rect)`.
pub fn resolve_drop_target(
    body: Rect,
    leaves: &[(TileKind, Rect)],
    dragged: &TileKind,
    ptr: Pos2,
) -> Option<(DropTarget, Rect)> {
    if !body.expand(8.0).contains(ptr) || leaves.len() <= 1 {
        return None;
    }

    // Outer workspace edges allow docking any tile full-height or full-width at the perimeter.
    const EDGE_BAND: f32 = 24.0;
    let d_left = (ptr.x - body.left()).abs();
    let d_right = (body.right() - ptr.x).abs();
    let d_top = (ptr.y - body.top()).abs();
    let d_bot = (body.bottom() - ptr.y).abs();
    let min_edge = d_left.min(d_right).min(d_top).min(d_bot);
    if min_edge <= EDGE_BAND {
        let strip_w = (body.width() * 0.26).clamp(160.0, body.width() * 0.42);
        let strip_h = (body.height() * 0.28).clamp(140.0, body.height() * 0.42);
        let (zone, preview) = if (min_edge - d_left).abs() < 0.1 {
            (
                DropZone::Left,
                Rect::from_min_size(body.min, Vec2::new(strip_w, body.height())),
            )
        } else if (min_edge - d_right).abs() < 0.1 {
            (
                DropZone::Right,
                Rect::from_min_max(
                    Pos2::new(body.right() - strip_w, body.top()),
                    body.max,
                ),
            )
        } else if (min_edge - d_top).abs() < 0.1 {
            (
                DropZone::Top,
                Rect::from_min_size(body.min, Vec2::new(body.width(), strip_h)),
            )
        } else {
            (
                DropZone::Bottom,
                Rect::from_min_max(
                    Pos2::new(body.left(), body.bottom() - strip_h),
                    body.max,
                ),
            )
        };
        return Some((DropTarget::WorkspaceEdge(zone), preview));
    }

    // Otherwise check leaf tiles under the pointer.
    let (target, r) = leaves
        .iter()
        .find(|(k, rect)| k != dragged && rect.contains(ptr))?;
    let r = *r;
    let fx = ((ptr.x - r.left()) / r.width().max(1.0)).clamp(0.0, 1.0);
    let fy = ((ptr.y - r.top()) / r.height().max(1.0)).clamp(0.0, 1.0);
    const ZONE_MARGIN: f32 = 0.26;
    let candidates = [
        (fx, DropZone::Left),
        (1.0 - fx, DropZone::Right),
        (fy, DropZone::Top),
        (1.0 - fy, DropZone::Bottom),
    ];
    let best = candidates
        .into_iter()
        .filter(|(dist, _)| *dist < ZONE_MARGIN)
        .min_by(|(a, _), (b, _)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let zone = best.map(|(_, z)| z).unwrap_or(DropZone::Swap);
    let preview = match zone {
        DropZone::Left => Rect::from_min_max(
            r.min,
            Pos2::new((r.center().x - crate::columns::gap() * 0.5).max(r.left() + 20.0), r.bottom()),
        ),
        DropZone::Right => Rect::from_min_max(
            Pos2::new((r.center().x + crate::columns::gap() * 0.5).min(r.right() - 20.0), r.top()),
            r.max,
        ),
        DropZone::Top => Rect::from_min_max(
            r.min,
            Pos2::new(r.right(), (r.center().y - crate::columns::gap() * 0.5).max(r.top() + 20.0)),
        ),
        DropZone::Bottom => Rect::from_min_max(
            Pos2::new(r.left(), (r.center().y + crate::columns::gap() * 0.5).min(r.bottom() - 20.0)),
            r.max,
        ),
        DropZone::Swap => r,
    };
    Some((
        DropTarget::OnTile {
            target: *target,
            zone,
        },
        preview,
    ))
}

/// Finds the nearest neighboring tile in direction `(dx, dy)` (`-1`/`0`/`1`).
pub fn spatial_neighbor(
    leaves: &[(TileKind, Rect)],
    from: &TileKind,
    dx: i32,
    dy: i32,
) -> Option<TileKind> {
    let (_, src) = leaves.iter().find(|(k, _)| k == from)?;
    let sc = src.center();
    let mut best: Option<(f32, TileKind)> = None;
    for (cand, r) in leaves {
        if cand == from {
            continue;
        }
        let cc = r.center();
        let valid = match (dx, dy) {
            (-1, 0) => cc.x < sc.x - 4.0,
            (1, 0) => cc.x > sc.x + 4.0,
            (0, -1) => cc.y < sc.y - 4.0,
            (0, 1) => cc.y > sc.y + 4.0,
            _ => false,
        };
        if !valid {
            continue;
        }
        let score = if dx != 0 {
            let primary = if dx < 0 {
                (src.left() - r.right()).max(0.0)
            } else {
                (r.left() - src.right()).max(0.0)
            };
            primary + (cc.y - sc.y).abs() * 0.45
        } else {
            let primary = if dy < 0 {
                (src.top() - r.bottom()).max(0.0)
            } else {
                (r.top() - src.bottom()).max(0.0)
            };
            primary + (cc.x - sc.x).abs() * 0.45
        };
        if best.is_none_or(|(b, _)| score < b) {
            best = Some((score, *cand));
        }
    }
    best.map(|(_, k)| k)
}

#[cfg(test)]
mod tests {
    use crate::columns::GAP;
    use super::*;

    fn body() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))
    }

    #[test]
    fn list_tiles_keep_their_pixel_width_when_the_window_resizes() {
        let rect = |w: f32| Rect::from_min_size(Pos2::ZERO, Vec2::new(w, 800.0));
        let width = |root: &TileNode, w: f32, kind: TileKind| {
            let mut leaves = Vec::new();
            root.compute_layout(rect(w), GAP, &mut leaves, &mut Vec::new());
            leaves.iter().find(|(k, _)| *k == kind).unwrap().1.width()
        };
        let mut root = TileNode::Leaf(TileKind::Terminal(1));
        root.dock_at_root(SplitDir::Horizontal, TileKind::Sessions, true, 0.2);
        root.dock_at_root(SplitDir::Horizontal, TileKind::Files, false, 0.7);
        let (s0, f0) = (width(&root, 1400.0, TileKind::Sessions), width(&root, 1400.0, TileKind::Files));
        let t0 = width(&root, 1400.0, TileKind::Terminal(1));
        root.keep_side_sizes(rect(1400.0), rect(1800.0), GAP);
        assert!((width(&root, 1800.0, TileKind::Sessions) - s0).abs() < 1.0);
        assert!((width(&root, 1800.0, TileKind::Files) - f0).abs() < 1.0);
        assert!(width(&root, 1800.0, TileKind::Terminal(1)) > t0 + 390.0);
    }

    #[test]
    fn dropping_a_list_beside_a_terminal_gives_it_a_slim_strip() {
        let mut root = TileNode::Leaf(TileKind::Terminal(1));
        root.dock_at_root(SplitDir::Horizontal, TileKind::Files, false, 0.5);
        root.split_tile(&TileKind::Terminal(1), SplitDir::Vertical, TileKind::Terminal(2), false, 0.5);
        assert!(root.move_tile(
            &TileKind::Files,
            &DropTarget::OnTile { target: TileKind::Terminal(2), zone: DropZone::Left },
            0.3,
        ));
        let mut leaves = Vec::new();
        root.compute_layout(body(), GAP, &mut leaves, &mut Vec::new());
        let get = |k: TileKind| leaves.iter().find(|(x, _)| *x == k).unwrap().1;
        assert!(get(TileKind::Files).width() < get(TileKind::Terminal(2)).width());
    }

    #[test]
    fn hidden_tiles_come_back_beside_the_same_tiles_and_keep_later_changes() {
        let t = |n| TileNode::Leaf(TileKind::Terminal(n));
        let split = |dir, ratio, a, b| TileNode::Split { dir, ratio, first: Box::new(a), second: Box::new(b) };
        // Files under terminal 1, the editor right of both terminals.
        let files_under = split(SplitDir::Vertical, 0.7, t(1), TileNode::Leaf(TileKind::Files));
        let mut root = split(SplitDir::Horizontal, 0.6, split(SplitDir::Horizontal, 0.5, files_under, t(2)), TileNode::Leaf(TileKind::Editor));
        let before = format!("{root:?}");
        let slot = root.take_group(TileKind::Files, &[TileKind::Files], &[]).unwrap();
        assert!(!root.contains(&TileKind::Files));
        assert!(root.restore_group(slot));
        assert_eq!(format!("{root:?}"), before, "nothing changed meanwhile: the same tree");

        // Hidden, then the terminals are swapped: Files returns under terminal 1, now on the right.
        let slot = root.take_group(TileKind::Files, &[TileKind::Files], &[]).unwrap();
        assert!(root.swap_tiles(&TileKind::Terminal(1), &TileKind::Terminal(2)));
        let editor = root.take_group(TileKind::Editor, &[TileKind::Editor, TileKind::EditorSide], &[]).unwrap();
        assert!(root.restore_group(slot));
        let mut leaves = Vec::new();
        root.compute_layout(Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0)), GAP, &mut leaves, &mut Vec::new());
        let rect = |k| leaves.iter().find(|(kind, _)| *kind == k).unwrap().1;
        let (files, term1) = (rect(TileKind::Files), rect(TileKind::Terminal(1)));
        assert!(files.top() > term1.bottom() && (files.left() - term1.left()).abs() < 0.5 && term1.left() > rect(TileKind::Terminal(2)).right());
        assert!(root.restore_group(editor));
        assert!(root.contains(&TileKind::Editor));

        // Its neighbours closed: nothing to stand beside, so the caller docks it as usual.
        let mut alone = split(SplitDir::Horizontal, 0.5, t(1), TileNode::Leaf(TileKind::Sessions));
        let slot = alone.take_group(TileKind::Sessions, &[TileKind::Sessions], &[]).unwrap();
        alone = t(3);
        assert!(!alone.restore_group(slot));
        assert!(TileNode::Leaf(TileKind::Files).take_group(TileKind::Files, &[TileKind::Files], &[]).is_none());
    }

    #[test]
    fn hiding_the_editor_takes_the_side_editor_only_when_they_are_together() {
        let ed = TileNode::Split { dir: SplitDir::Vertical, ratio: 0.4, first: Box::new(TileNode::Leaf(TileKind::Editor)), second: Box::new(TileNode::Leaf(TileKind::EditorSide)) };
        let mut root = TileNode::Split { dir: SplitDir::Horizontal, ratio: 0.5, first: Box::new(TileNode::Leaf(TileKind::Terminal(1))), second: Box::new(ed) };
        let members = [TileKind::Editor, TileKind::EditorSide];
        let slot = root.take_group(TileKind::Editor, &members, &[]).unwrap();
        assert_eq!(root.leaves(), vec![TileKind::Terminal(1)]);
        assert!(root.restore_group(slot));
        assert_eq!(root.leaves(), vec![TileKind::Terminal(1), TileKind::Editor, TileKind::EditorSide]);
        // The side editor moved next to the terminal: hiding the editor leaves it there.
        let side = root.take_group(TileKind::EditorSide, &[TileKind::EditorSide], &[]).unwrap();
        assert!(root.split_tile(&TileKind::Terminal(1), SplitDir::Vertical, TileKind::EditorSide, false, 0.5));
        drop(side);
        let _ = root.take_group(TileKind::Editor, &members, &[]).unwrap();
        assert!(root.contains(&TileKind::EditorSide));
    }

    #[test]
    fn files_can_shrink_on_either_side_of_a_wide_window() {
        for left in [false, true] {
            let mut root = TileNode::Leaf(TileKind::Terminal(1));
            root.dock_at_root(SplitDir::Horizontal, TileKind::Files, left, 0.5);
            root.set_ratio_by_path(&[], if left { 0.0 } else { 1.0 });
            let mut leaves = Vec::new();
            root.compute_layout(Rect::from_min_size(Pos2::ZERO, Vec2::new(3840.0, 1200.0)), GAP, &mut leaves, &mut Vec::new());
            let files = leaves.iter().find(|(k, _)| *k == TileKind::Files).unwrap().1;
            assert!((files.width() - MIN_FILES_WIDTH).abs() < 0.5);
        }
    }

    #[test]
    fn tiles_respect_per_kind_min_and_max_widths() {
        let width_of = |root: &TileNode, w: f32, kind: TileKind| {
            let mut leaves = Vec::new();
            root.compute_layout(
                Rect::from_min_size(Pos2::ZERO, Vec2::new(w, 800.0)),
                GAP,
                &mut leaves,
                &mut Vec::new(),
            );
            leaves.iter().find(|(k, _)| *k == kind).unwrap().1.width()
        };
        let mut root = TileNode::Leaf(TileKind::Terminal(1));
        root.dock_at_root(SplitDir::Horizontal, TileKind::Sessions, true, 0.25);
        // Wide window: Sessions stops at its cap instead of taking 25 %.
        assert!((width_of(&root, 3000.0, TileKind::Sessions) - 360.0).abs() < 0.5);
        // Dragged nearly shut: still keeps its minimum.
        root.set_ratio_by_path(&[], 0.12);
        assert!(width_of(&root, 1200.0, TileKind::Sessions) >= 200.0 - 0.5);
        // Too small for both minimums: shared proportionally, nothing negative.
        let w = width_of(&root, 300.0, TileKind::Sessions);
        assert!(w > 0.0 && w < 300.0);
    }

    #[test]
    fn compute_layout_splits_with_exact_gap_and_no_overlap() {
        let mut root = TileNode::Leaf(TileKind::Terminal(1));
        assert!(root.split_tile(
            &TileKind::Terminal(1),
            SplitDir::Vertical,
            TileKind::Terminal(2),
            false,
            0.5
        ));
        root.dock_at_root(SplitDir::Horizontal, TileKind::Sessions, true, 0.25);
        root.dock_at_root(SplitDir::Horizontal, TileKind::Files, false, 0.75);

        let mut leaves = Vec::new();
        let mut divs = Vec::new();
        root.compute_layout(body(), GAP, &mut leaves, &mut divs);
        assert_eq!(leaves.len(), 4);
        assert_eq!(divs.len(), 3);

        // Two vertical stacked terminals are separated by GAP (12 px) and share left/right bounds.
        let t1 = leaves.iter().find(|(k, _)| *k == TileKind::Terminal(1)).unwrap().1;
        let t2 = leaves.iter().find(|(k, _)| *k == TileKind::Terminal(2)).unwrap().1;
        assert!((t1.left() - t2.left()).abs() < 0.01);
        assert!((t1.right() - t2.right()).abs() < 0.01);
        assert!((t2.top() - t1.bottom() - GAP).abs() < 0.5);
    }

    #[test]
    fn move_tile_splits_swaps_and_docks_without_losing_tiles() {
        let mut root = TileNode::Leaf(TileKind::Terminal(1));
        root.split_tile(
            &TileKind::Terminal(1),
            SplitDir::Horizontal,
            TileKind::Editor,
            false,
            0.5,
        );
        root.split_tile(
            &TileKind::Editor,
            SplitDir::Vertical,
            TileKind::Files,
            false,
            0.5,
        );

        // Swap Terminal(1) and Editor
        assert!(root.move_tile(
            &TileKind::Terminal(1),
            &DropTarget::OnTile {
                target: TileKind::Editor,
                zone: DropZone::Swap,
            },
            0.25,
        ));
        let mut leaves = Vec::new();
        let mut divs = Vec::new();
        root.compute_layout(body(), GAP, &mut leaves, &mut divs);
        let t1 = leaves.iter().find(|(k, _)| *k == TileKind::Terminal(1)).unwrap().1;
        let ed = leaves.iter().find(|(k, _)| *k == TileKind::Editor).unwrap().1;
        assert!(ed.left() < t1.left());

        // Move Files to left workspace edge
        assert!(root.move_tile(
            &TileKind::Files,
            &DropTarget::WorkspaceEdge(DropZone::Left),
            0.25,
        ));
        leaves.clear();
        divs.clear();
        root.compute_layout(body(), GAP, &mut leaves, &mut divs);
        assert_eq!(leaves.len(), 3);
        let fl = leaves.iter().find(|(k, _)| *k == TileKind::Files).unwrap().1;
        assert_eq!(fl.left(), 0.0);
        assert!((fl.height() - 800.0).abs() < 0.1);
    }

    #[test]
    fn resolve_drop_target_and_spatial_neighbor_work() {
        let mut root = TileNode::Leaf(TileKind::Terminal(1));
        root.split_tile(
            &TileKind::Terminal(1),
            SplitDir::Horizontal,
            TileKind::Editor,
            false,
            0.5,
        );
        let mut leaves = Vec::new();
        let mut divs = Vec::new();
        root.compute_layout(body(), GAP, &mut leaves, &mut divs);

        let (t, _) = resolve_drop_target(
            body(),
            &leaves,
            &TileKind::Terminal(1),
            Pos2::new(900.0, 400.0),
        )
        .unwrap();
        assert_eq!(
            t,
            DropTarget::OnTile {
                target: TileKind::Editor,
                zone: DropZone::Swap,
            }
        );

        let (edge, _) = resolve_drop_target(
            body(),
            &leaves,
            &TileKind::Terminal(1),
            Pos2::new(1194.0, 400.0),
        )
        .unwrap();
        assert_eq!(edge, DropTarget::WorkspaceEdge(DropZone::Right));

        assert_eq!(
            spatial_neighbor(&leaves, &TileKind::Terminal(1), 1, 0),
            Some(TileKind::Editor)
        );
        assert_eq!(
            spatial_neighbor(&leaves, &TileKind::Editor, -1, 0),
            Some(TileKind::Terminal(1))
        );
    }

    #[test]
    fn current_terminal_preset_ignores_surrounding_side_tiles() {
        let mut root = TileNode::Leaf(TileKind::Terminal(1));
        root.split_tile(
            &TileKind::Terminal(1),
            SplitDir::Vertical,
            TileKind::Terminal(2),
            false,
            0.5,
        );
        root.dock_at_root(SplitDir::Horizontal, TileKind::Sessions, true, 0.22);
        root.dock_at_root(SplitDir::Horizontal, TileKind::Files, false, 0.78);
        assert_eq!(root.current_terminal_preset(), LayoutPreset::TwoRows);
    }

    #[test]
    fn leaf_count_includes_every_tile_kind() {
        let t = TileNode::Split {
            dir: SplitDir::Horizontal,
            ratio: 0.3,
            first: Box::new(TileNode::Leaf(TileKind::Sessions)),
            second: Box::new(TileNode::Split {
                dir: SplitDir::Vertical,
                ratio: 0.5,
                first: Box::new(TileNode::Leaf(TileKind::Terminal(1))),
                second: Box::new(TileNode::Leaf(TileKind::Editor)),
            }),
        };
        assert_eq!(t.leaf_kinds_len(), 3);
        assert_eq!(TileNode::Leaf(TileKind::Files).leaf_kinds_len(), 1);
    }

    #[test]
    fn joining_tabs_puts_the_other_terminals_beside_the_terminal_group() {
        // Sessions | (T1 / T2)  joined with  (T3 | Files)
        let mut a = TileNode::Split {
            dir: SplitDir::Horizontal,
            ratio: 0.2,
            first: Box::new(TileNode::Leaf(TileKind::Sessions)),
            second: Box::new(TileNode::Split {
                dir: SplitDir::Vertical,
                ratio: 0.5,
                first: Box::new(TileNode::Leaf(TileKind::Terminal(1))),
                second: Box::new(TileNode::Leaf(TileKind::Terminal(2))),
            }),
        };
        let b = TileNode::Split {
            dir: SplitDir::Horizontal,
            ratio: 0.7,
            first: Box::new(TileNode::Leaf(TileKind::Terminal(3))),
            second: Box::new(TileNode::Leaf(TileKind::Files)),
        };
        let group = b.terminals_only().unwrap();
        assert!(matches!(group, TileNode::Leaf(TileKind::Terminal(3))));
        a.attach_beside_terminals(group, SplitDir::Horizontal, 0.66);
        assert_eq!(a.terminal_count(), 3);
        // Sessions stays the outer column; the terminals share the rest.
        let TileNode::Split { first, second, .. } = &a else { panic!() };
        assert!(matches!(first.as_ref(), TileNode::Leaf(TileKind::Sessions)));
        assert_eq!(second.terminal_count(), 3);
        assert!(!a.contains(&TileKind::Files));
    }
}
