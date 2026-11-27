//! Spacing handles on the canvas (owner, 24 Nov 2026): the gaps between
//! selected objects in a row or column, and an auto layout frame's gaps and
//! padding, are marked in pink; the mouse over a gap fills it and shows its
//! size; dragging it changes all gaps equally (or the frame's gap or that
//! padding side). A drag is one undo step.

use crate::canvas::Held;
use crate::App;
use document::edit::Command;
use document::units::Length;
use editor::props::{self, Change, LayoutChange};
use editor::spacing::{self, Axis, GapKind, Spacing};
use winit::cursor::CursorIcon;

/// Gaps thinner than this (window pixels) are still easy to grab.
const MIN_GRAB_PX: f64 = 8.0;
/// Padding can be grabbed this far into the frame (past the edge, which resizes).
const PADDING_GRAB_PX: f64 = 14.0;

/// A gap being dragged.
#[derive(Debug, Clone)]
pub struct GapDrag {
    pub index: usize,
    pub spacing: Spacing,
    /// Where the drag started (along the gap's axis, page points).
    start: f64,
    /// The last change of this drag is in the history (the next replaces it).
    live: bool,
}

impl App {
    /// The gaps of the selection, when they can be dragged now.
    pub fn selection_spacing(&self) -> Option<Spacing> {
        if self.canvas.draw.is_some() || self.is_editing_text() || self.canvas.tool.is_moving() {
            return None;
        }
        spacing::of_selection(&self.session.doc, &self.canvas.tool.selection.ids)
    }

    /// The gap under a page point: between objects first, then padding.
    pub fn spacing_gap_at(&self, sp: &Spacing, at: (f64, f64)) -> Option<usize> {
        let grow = self.px_to_pt(MIN_GRAB_PX) / 2.0;
        // An object inside the frame under the point keeps its clicks.
        let on_item = sp.frame.and_then(|f| self.session.doc.find_object(f)).is_some_and(|f| {
            editor::hit::top_most(f.children(), at.0, at.1, 0.0).is_some()
        });
        // A gap between neighbours is grabbed at its marks (one between each
        // pair of objects facing each other); thin or overlapping ones (a
        // negative gap) only in a narrow band around their middle.
        let on_mark = |g: &editor::spacing::Gap| {
            g.marks.iter().any(|m| {
                let m = &m.rect;
                let (mut l, mut t, mut r, mut b) = (m.left.to_pt(), m.top.to_pt(), m.right.to_pt(), m.bottom.to_pt());
                let thin = g.size.to_pt() < 2.0 * grow;
                match g.axis {
                    Axis::Row if thin => {
                        let c = (l + r) / 2.0;
                        (l, r) = (c - grow, c + grow);
                    }
                    Axis::Column if thin => {
                        let c = (t + b) / 2.0;
                        (t, b) = (c - grow, c + grow);
                    }
                    _ => {}
                }
                at.0 >= l && at.0 <= r && at.1 >= t && at.1 <= b
            })
        };
        let hit = |i: usize| {
            let g = &sp.gaps[i];
            let (mut l, mut t, mut r, mut b) = (g.rect.left.to_pt(), g.rect.top.to_pt(), g.rect.right.to_pt(), g.rect.bottom.to_pt());
            match g.kind {
                GapKind::Between => return on_mark(g),
                // Padding grows inwards only (the frame's edge resizes it),
                // and only where no object is.
                GapKind::Padding(side) => {
                    if on_item {
                        return false;
                    }
                    let min = self.px_to_pt(PADDING_GRAB_PX);
                    match side {
                        0 => b = b.max(t + min),
                        1 => l = l.min(r - min),
                        2 => t = t.min(b - min),
                        _ => r = r.max(l + min),
                    }
                }
            }
            at.0 >= l && at.0 <= r && at.1 >= t && at.1 <= b
        };
        let between = (0..sp.gaps.len()).filter(|&i| sp.gaps[i].kind == GapKind::Between);
        let padding = (0..sp.gaps.len()).filter(|&i| sp.gaps[i].kind != GapKind::Between);
        between.chain(padding).find(|&i| hit(i))
    }

    /// The pointer for a gap: left-right or up-down.
    pub fn gap_cursor(sp: &Spacing, index: usize) -> CursorIcon {
        match sp.gaps[index].axis {
            Axis::Row => CursorIcon::ColResize,
            Axis::Column => CursorIcon::RowResize,
        }
    }

    /// A press on a gap starts dragging it. True if there was one.
    pub fn gap_press(&mut self, at: (f64, f64)) -> bool {
        let Some(sp) = self.selection_spacing() else { return false };
        let Some(index) = self.spacing_gap_at(&sp, at) else { return false };
        let start = match sp.gaps[index].axis {
            Axis::Row => at.0,
            Axis::Column => at.1,
        };
        self.canvas.gap = Some(GapDrag { index, spacing: sp, start, live: false });
        self.canvas.held = Some(Held::Gap);
        self.update_overlay();
        true
    }

    /// The mouse moved while a gap is held: the new size, rounded to whole
    /// steps of the unit (Ctrl: free).
    pub fn gap_drag(&mut self, at: (f64, f64)) {
        let Some(drag) = self.canvas.gap.clone() else { return };
        let g = drag.spacing.gaps[drag.index].clone();
        let now = match g.axis {
            Axis::Row => at.0,
            Axis::Column => at.1,
        };
        let mut size = Length::from_pt(g.size.to_pt() + g.sign() * (now - drag.start));
        if !self.canvas.ctrl {
            size = editor::select::round_to_step(size, self.session.doc.display_unit.step());
        }
        // Gaps between objects may go below zero (they overlap); padding not.
        if g.kind != GapKind::Between {
            size = size.max(Length::from_units(0));
        }
        let mut live = drag.live;
        self.set_gap_live(&drag.spacing, g.kind, g.axis, size, &mut live);
        if let Some(d) = self.canvas.gap.as_mut() {
            d.live = live;
        }
        self.update_overlay();
    }

    /// Let go: the drag is one undo step (already in the history).
    pub fn gap_release(&mut self) {
        if self.canvas.gap.take().is_some_and(|d| d.live) {
            self.changed();
        }
        self.update_overlay();
    }

    /// Esc while dragging a gap: put it back.
    pub fn gap_cancel(&mut self) -> bool {
        let Some(drag) = self.canvas.gap.take() else { return false };
        if drag.live {
            let session = &mut self.session;
            let _ = session.history.undo(&mut session.doc);
            session.mark_changed();
        }
        self.canvas.held = None;
        self.update_overlay();
        true
    }

    /// Change a gap as a live step: the previous live change (if `live`) is
    /// taken back first, so a whole drag is one undo step.
    pub fn set_gap_live(&mut self, sp: &Spacing, kind: GapKind, axis: Axis, size: Length, live: &mut bool) {
        let session = &mut self.session;
        if *live {
            let _ = session.history.undo(&mut session.doc);
            *live = false;
        }
        let done = match (sp.frame, kind) {
            (Some(frame), kind) => {
                // Along the frame's direction = `gap`, across it = `gap_cross`
                // (a grid: between columns = `gap`, between rows = `gap_cross`).
                let along = match session.doc.find_object(frame).map(|o| &o.kind) {
                    Some(document::model::ObjectKind::Frame(f)) => match f.layout.map(|l| l.direction) {
                        Some(document::model::Direction::Column) => Axis::Column,
                        _ => Axis::Row,
                    },
                    _ => Axis::Row,
                };
                let change = match kind {
                    GapKind::Between if axis == along => LayoutChange::Gap(size),
                    GapKind::Between => LayoutChange::GapCross(size),
                    GapKind::Padding(side) => LayoutChange::Padding(side, size),
                };
                props::apply(&mut session.doc, &mut session.history, &[frame], Default::default(), Change::Layout(change)).unwrap_or(false)
            }
            (None, _) => {
                // Measured again: the last live change was just taken back.
                let fresh = spacing::of_selection(&session.doc, &sp.ids()).unwrap_or_else(|| sp.clone());
                spacing::set_gap(&fresh, axis, size).is_some_and(|c: Command| session.history.execute(&mut session.doc, c).is_ok())
            }
        };
        if done {
            *live = true;
            session.mark_changed();
        }
    }

    /// The pink marks (and the size of the gap under the mouse or held).
    pub fn spacing_overlay(&self, overlay: &mut render::Overlay) {
        let (sp, active) = match (&self.canvas.gap, self.selection_spacing()) {
            (Some(d), _) => (Some(d.spacing.clone()), Some(d.index)),
            (None, Some(sp)) => {
                let hot = self.page_point(self.pointer.0, self.pointer.1).and_then(|at| self.spacing_gap_at(&sp, at));
                (Some(sp), hot)
            }
            (None, None) => (None, None),
        };
        let Some(sp) = sp else { return };
        // While dragging, show the gaps as they are now.
        let sp = if self.canvas.gap.is_some() {
            let now = match sp.frame {
                Some(f) => spacing::of_selection(&self.session.doc, &[f]),
                None => spacing::of_selection(&self.session.doc, &self.canvas.tool.selection.ids),
            };
            now.unwrap_or(sp)
        } else {
            sp
        };
        let unit = self.session.doc.display_unit;
        for (i, g) in sp.gaps.iter().enumerate() {
            let hot = active == Some(i);
            // Padding marks only show when the mouse is on them.
            if g.kind != GapKind::Between && !hot {
                continue;
            }
            let upright = g.axis == Axis::Row;
            for m in &g.marks {
                let r = [m.rect.left.to_pt(), m.rect.top.to_pt(), m.rect.right.to_pt(), m.rect.bottom.to_pt()];
                overlay.spacing.push((r, hot, upright));
                // The gap under the mouse shows every pair's own distance
                // (all the same once the layout is even).
                if hot {
                    overlay.labels.push(((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0, unit.format(m.size)));
                }
            }
        }
    }
}
