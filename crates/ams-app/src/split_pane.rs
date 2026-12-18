#[cfg(test)]
use ams_core::SessionId;

pub type PaneId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDir {
    Horizontal, // side by side (left | right)
    Vertical,   // stacked (top / bottom)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutPreset {
    Single,
    TwoCols,
    TwoRows,
    FourGrid,
}

#[cfg(test)]
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum PaneNode {
    Leaf {
        id: PaneId,
        session_id: Option<SessionId>,
    },
    Split {
        dir: SplitDir,
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

#[cfg(test)]
#[allow(dead_code)]
impl PaneNode {
    pub fn single(id: PaneId, session_id: Option<SessionId>) -> Self {
        Self::Leaf { id, session_id }
    }

    pub fn collect_session_ids(&self, out: &mut Vec<SessionId>) {
        match self {
            Self::Leaf { session_id, .. } => {
                if let Some(sid) = session_id {
                    out.push(sid.clone());
                }
            }
            Self::Split { first, second, .. } => {
                first.collect_session_ids(out);
                second.collect_session_ids(out);
            }
        }
    }

    pub fn collect_leaves(&self, out: &mut Vec<(PaneId, Option<SessionId>)>) {
        match self {
            Self::Leaf { id, session_id } => out.push((*id, session_id.clone())),
            Self::Split { first, second, .. } => {
                first.collect_leaves(out);
                second.collect_leaves(out);
            }
        }
    }

    pub fn pane_of_session(&self, sid: &str) -> Option<PaneId> {
        match self {
            Self::Leaf { id, session_id } => {
                (session_id.as_deref() == Some(sid)).then_some(*id)
            }
            Self::Split { first, second, .. } => first
                .pane_of_session(sid)
                .or_else(|| second.pane_of_session(sid)),
        }
    }

    pub fn find_session(&self, target_pane: PaneId) -> Option<SessionId> {
        match self {
            Self::Leaf { id, session_id } => {
                if *id == target_pane {
                    session_id.clone()
                } else {
                    None
                }
            }
            Self::Split { first, second, .. } => first
                .find_session(target_pane)
                .or_else(|| second.find_session(target_pane)),
        }
    }

    pub fn first_pane_id(&self) -> PaneId {
        match self {
            Self::Leaf { id, .. } => *id,
            Self::Split { first, .. } => first.first_pane_id(),
        }
    }

    pub fn current_preset(&self) -> LayoutPreset {
        match self {
            Self::Leaf { .. } => LayoutPreset::Single,
            Self::Split {
                dir: SplitDir::Horizontal,
                first,
                second,
                ..
            } => {
                if matches!(first.as_ref(), Self::Leaf { .. })
                    && matches!(second.as_ref(), Self::Leaf { .. })
                {
                    LayoutPreset::TwoCols
                } else {
                    LayoutPreset::FourGrid
                }
            }
            Self::Split {
                dir: SplitDir::Vertical,
                first,
                second,
                ..
            } => {
                if matches!(first.as_ref(), Self::Leaf { .. })
                    && matches!(second.as_ref(), Self::Leaf { .. })
                {
                    LayoutPreset::TwoRows
                } else {
                    LayoutPreset::FourGrid
                }
            }
        }
    }

    pub fn split_pane(
        &mut self,
        target_pane: PaneId,
        dir: SplitDir,
        new_pane_id: PaneId,
        new_session_id: Option<SessionId>,
    ) -> bool {
        match self {
            Self::Leaf { id, session_id } if *id == target_pane => {
                let existing = Self::Leaf {
                    id: *id,
                    session_id: session_id.clone(),
                };
                let added = Self::Leaf {
                    id: new_pane_id,
                    session_id: new_session_id,
                };
                *self = Self::Split {
                    dir,
                    ratio: 0.5,
                    first: Box::new(existing),
                    second: Box::new(added),
                };
                true
            }
            Self::Leaf { .. } => false,
            Self::Split { first, second, .. } => {
                first.split_pane(target_pane, dir, new_pane_id, new_session_id.clone())
                    || second.split_pane(target_pane, dir, new_pane_id, new_session_id)
            }
        }
    }

    /// Reorganizes panes according to a preset, keeping existing sessions in order and returning
    /// `(newly_allocated_pane_ids, removed_session_ids)`.
    pub fn apply_preset(
        &mut self,
        preset: LayoutPreset,
        active_pane: PaneId,
        alloc_id: &mut dyn FnMut() -> PaneId,
    ) -> (Vec<PaneId>, Vec<SessionId>, PaneId) {
        let mut leaves = Vec::new();
        self.collect_leaves(&mut leaves);

        // Move active pane's session to front so Single always preserves what the user was typing in
        if let Some(pos) = leaves.iter().position(|(pid, _)| *pid == active_pane)
            && pos != 0
        {
            leaves.swap(0, pos);
        }

        let target_count = match preset {
            LayoutPreset::Single => 1,
            LayoutPreset::TwoCols | LayoutPreset::TwoRows => 2,
            LayoutPreset::FourGrid => 4,
        };

        let mut removed_sessions = Vec::new();
        while leaves.len() > target_count {
            if let Some((_, Some(sid))) = leaves.pop() {
                removed_sessions.push(sid);
            }
        }

        let mut need_spawn = Vec::new();
        while leaves.len() < target_count {
            let pid = alloc_id();
            leaves.push((pid, None));
            need_spawn.push(pid);
        }

        let focus_pane = leaves[0].0;

        *self = match preset {
            LayoutPreset::Single => {
                let (pid, sid) = leaves.remove(0);
                Self::Leaf {
                    id: pid,
                    session_id: sid,
                }
            }
            LayoutPreset::TwoCols => {
                let (p0, s0) = leaves.remove(0);
                let (p1, s1) = leaves.remove(0);
                Self::Split {
                    dir: SplitDir::Horizontal,
                    ratio: 0.5,
                    first: Box::new(Self::Leaf {
                        id: p0,
                        session_id: s0,
                    }),
                    second: Box::new(Self::Leaf {
                        id: p1,
                        session_id: s1,
                    }),
                }
            }
            LayoutPreset::TwoRows => {
                let (p0, s0) = leaves.remove(0);
                let (p1, s1) = leaves.remove(0);
                Self::Split {
                    dir: SplitDir::Vertical,
                    ratio: 0.5,
                    first: Box::new(Self::Leaf {
                        id: p0,
                        session_id: s0,
                    }),
                    second: Box::new(Self::Leaf {
                        id: p1,
                        session_id: s1,
                    }),
                }
            }
            LayoutPreset::FourGrid => {
                let (p0, s0) = leaves.remove(0);
                let (p1, s1) = leaves.remove(0);
                let (p2, s2) = leaves.remove(0);
                let (p3, s3) = leaves.remove(0);
                let top = Self::Split {
                    dir: SplitDir::Horizontal,
                    ratio: 0.5,
                    first: Box::new(Self::Leaf {
                        id: p0,
                        session_id: s0,
                    }),
                    second: Box::new(Self::Leaf {
                        id: p1,
                        session_id: s1,
                    }),
                };
                let bottom = Self::Split {
                    dir: SplitDir::Horizontal,
                    ratio: 0.5,
                    first: Box::new(Self::Leaf {
                        id: p2,
                        session_id: s2,
                    }),
                    second: Box::new(Self::Leaf {
                        id: p3,
                        session_id: s3,
                    }),
                };
                Self::Split {
                    dir: SplitDir::Vertical,
                    ratio: 0.5,
                    first: Box::new(top),
                    second: Box::new(bottom),
                }
            }
        };

        (need_spawn, removed_sessions, focus_pane)
    }

    /// Removes `target_pane` and collapses its parent split. Returns `true` if the root itself matched.
    pub fn close_pane(&mut self, target_pane: PaneId) -> bool {
        match self {
            Self::Leaf { id, .. } => *id == target_pane,
            Self::Split { first, second, .. } => {
                if let Self::Leaf { id, .. } = first.as_ref()
                    && *id == target_pane
                {
                    *self = (**second).clone();
                    return false;
                }
                if let Self::Leaf { id, .. } = second.as_ref()
                    && *id == target_pane
                {
                    *self = (**first).clone();
                    return false;
                }
                let _ = first.close_pane(target_pane);
                let _ = second.close_pane(target_pane);
                false
            }
        }
    }

    pub fn leaf_count(&self) -> usize {
        match self {
            Self::Leaf { .. } => 1,
            Self::Split { first, second, .. } => first.leaf_count() + second.leaf_count(),
        }
    }

    /// Computes layout rects for each leaf pane and handles interactive split dividers.
    pub fn layout_leaves(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        _divider_color: egui::Color32,
        accent_color: egui::Color32,
        out: &mut Vec<(PaneId, Option<SessionId>, egui::Rect)>,
        salt: &mut u64,
    ) {
        match self {
            Self::Leaf { id, session_id } => {
                out.push((*id, session_id.clone(), rect));
            }
            Self::Split {
                dir,
                ratio,
                first,
                second,
            } => {
                let divider_thickness = crate::columns::gap();
                *salt += 1;
                let id = ui.make_persistent_id(("ams_split_div", *salt));

                match dir {
                    SplitDir::Horizontal => {
                        let avail = (rect.width() - divider_thickness).max(80.0);
                        let first_w = (avail * *ratio).clamp(40.0, avail - 40.0);
                        let r1 =
                            egui::Rect::from_min_size(rect.min, egui::vec2(first_w, rect.height()));
                        let div_rect = egui::Rect::from_min_size(
                            egui::pos2(r1.max.x, rect.min.y),
                            egui::vec2(divider_thickness, rect.height()),
                        );
                        let r2 = egui::Rect::from_min_max(
                            egui::pos2(div_rect.max.x, rect.min.y),
                            rect.max,
                        );

                        let resp = ui.interact(div_rect, id, egui::Sense::click_and_drag());
                        if resp.hovered() || resp.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                            ui.painter().rect_filled(
                                egui::Rect::from_center_size(div_rect.center(), egui::vec2(3.0, 44.0)),
                                egui::CornerRadius::same(2),
                                accent_color.gamma_multiply(0.85),
                            );
                        }
                        if resp.double_clicked() {
                            *ratio = 0.5;
                        } else if resp.dragged() {
                            let new_w = (first_w + resp.drag_delta().x).clamp(40.0, avail - 40.0);
                            *ratio = new_w / avail;
                        }

                        first.layout_leaves(ui, r1, _divider_color, accent_color, out, salt);
                        second.layout_leaves(ui, r2, _divider_color, accent_color, out, salt);
                    }
                    SplitDir::Vertical => {
                        let avail = (rect.height() - divider_thickness).max(80.0);
                        let first_h = (avail * *ratio).clamp(40.0, avail - 40.0);
                        let r1 =
                            egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), first_h));
                        let div_rect = egui::Rect::from_min_size(
                            egui::pos2(rect.min.x, r1.max.y),
                            egui::vec2(rect.width(), divider_thickness),
                        );
                        let r2 = egui::Rect::from_min_max(
                            egui::pos2(rect.min.x, div_rect.max.y),
                            rect.max,
                        );

                        let resp = ui.interact(div_rect, id, egui::Sense::click_and_drag());
                        if resp.hovered() || resp.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                            ui.painter().rect_filled(
                                egui::Rect::from_center_size(div_rect.center(), egui::vec2(44.0, 3.0)),
                                egui::CornerRadius::same(2),
                                accent_color.gamma_multiply(0.85),
                            );
                        }
                        if resp.double_clicked() {
                            *ratio = 0.5;
                        } else if resp.dragged() {
                            let new_h = (first_h + resp.drag_delta().y).clamp(40.0, avail - 40.0);
                            *ratio = new_h / avail;
                        }

                        first.layout_leaves(ui, r1, _divider_color, accent_color, out, salt);
                        second.layout_leaves(ui, r2, _divider_color, accent_color, out, salt);
                    }
                }
            }
        }
    }
}
