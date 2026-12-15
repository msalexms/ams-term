use ams_core::SessionId;

pub type PaneId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDir {
    Horizontal, // side by side (left | right)
    Vertical,   // stacked (top / bottom)
}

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

    /// Removes `target_pane` and collapses its parent split. Returns `true` if the node itself was removed.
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
        divider_color: egui::Color32,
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
                let divider_thickness = 4.0;
                *salt += 1;
                let id = ui.make_persistent_id(("ams_split_div", *salt));

                match dir {
                    SplitDir::Horizontal => {
                        let avail = (rect.width() - divider_thickness).max(80.0);
                        let first_w = (avail * *ratio).clamp(40.0, avail - 40.0);
                        let r1 = egui::Rect::from_min_size(
                            rect.min,
                            egui::vec2(first_w, rect.height()),
                        );
                        let div_rect = egui::Rect::from_min_size(
                            egui::pos2(r1.max.x, rect.min.y),
                            egui::vec2(divider_thickness, rect.height()),
                        );
                        let r2 = egui::Rect::from_min_max(
                            egui::pos2(div_rect.max.x, rect.min.y),
                            rect.max,
                        );

                        let resp = ui.interact(div_rect, id, egui::Sense::drag());
                        if resp.hovered() || resp.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        }
                        if resp.dragged() {
                            let new_w = (first_w + resp.drag_delta().x).clamp(40.0, avail - 40.0);
                            *ratio = new_w / avail;
                        }
                        let color = if resp.hovered() || resp.dragged() {
                            ui.visuals().selection.stroke.color
                        } else {
                            divider_color
                        };
                        ui.painter().rect_filled(div_rect.shrink2(egui::vec2(1.0, 0.0)), 0.0, color);

                        first.layout_leaves(ui, r1, divider_color, out, salt);
                        second.layout_leaves(ui, r2, divider_color, out, salt);
                    }
                    SplitDir::Vertical => {
                        let avail = (rect.height() - divider_thickness).max(80.0);
                        let first_h = (avail * *ratio).clamp(40.0, avail - 40.0);
                        let r1 = egui::Rect::from_min_size(
                            rect.min,
                            egui::vec2(rect.width(), first_h),
                        );
                        let div_rect = egui::Rect::from_min_size(
                            egui::pos2(rect.min.x, r1.max.y),
                            egui::vec2(rect.width(), divider_thickness),
                        );
                        let r2 = egui::Rect::from_min_max(
                            egui::pos2(rect.min.x, div_rect.max.y),
                            rect.max,
                        );

                        let resp = ui.interact(div_rect, id, egui::Sense::drag());
                        if resp.hovered() || resp.dragged() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                        }
                        if resp.dragged() {
                            let new_h = (first_h + resp.drag_delta().y).clamp(40.0, avail - 40.0);
                            *ratio = new_h / avail;
                        }
                        let color = if resp.hovered() || resp.dragged() {
                            ui.visuals().selection.stroke.color
                        } else {
                            divider_color
                        };
                        ui.painter().rect_filled(div_rect.shrink2(egui::vec2(0.0, 1.0)), 0.0, color);

                        first.layout_leaves(ui, r1, divider_color, out, salt);
                        second.layout_leaves(ui, r2, divider_color, out, salt);
                    }
                }
            }
        }
    }
}
