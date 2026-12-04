//! Moving and scaling a picture inside its shape (Step 15b; owner: the ONLY
//! way to do it is a double-click on the picture, like Figma). The whole
//! picture shows, faded where the shape cuts it off, with its own blue box
//! and four corner handles. Dragging it moves it; a corner scales it with its
//! proportions kept (never stretched). Its edges and middle are pulled onto
//! the shape's edges and middle (red lines; not with Ctrl). Each drag is one
//! undo step; the picture becomes "placed by hand" (Crop). Enter, Esc or a
//! press outside the picture and the shape ends it.

use document::edit::Command;
use document::model::{Id, Object};
use winit::cursor::CursorIcon;

use crate::canvas::Held;
use crate::App;

/// The picture being adjusted.
#[derive(Debug, Clone)]
pub struct Adjust {
    pub id: Id,
    drag: Option<AdjustDrag>,
    /// Red lines of the last snap: (vertical?, at, from, to), points.
    lines: Vec<(bool, f64, f64, f64)>,
}

#[derive(Debug, Clone)]
struct AdjustDrag {
    /// None = moving; Some(k) = scaling from corner k (0 top-left, 1
    /// top-right, 2 bottom-right, 3 bottom-left).
    corner: Option<usize>,
    start: (f64, f64),
    picture: [f64; 4],
    original: Object,
    changed: bool,
}

fn corners(r: [f64; 4]) -> [(f64, f64); 4] {
    [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])]
}

impl App {
    /// The picture's object and its place, while adjusting.
    fn adjusted(&self) -> Option<(Object, [f64; 4])> {
        let a = self.canvas.adjust.as_ref()?;
        let o = self.session.doc.find_object(a.id)?.clone();
        let r = editor::images::picture_rect(&self.session.doc, &o)?;
        Some((o, r))
    }

    /// A double-click on a selected shape with a picture: adjust it.
    pub fn adjust_double_click(&mut self, at: (f64, f64)) -> bool {
        let doc = &self.session.doc;
        let [id] = self.canvas.tool.selection.ids[..] else { return false };
        let Some(o) = doc.find_object(id) else { return false };
        // A frame with contents: the double-click goes into the frame.
        if editor::images::image_fill(o).is_none() || !o.children().is_empty() {
            return false;
        }
        // Not yet for turned or mirrored shapes (Step 16 later).
        if !document::turn::turn_of(&o.kind).is_none() || editor::rotate::is_turned(o) {
            return false;
        }
        let Some(b) = editor::images::shape_box(o) else { return false };
        let inside = at.0 >= b.left.to_pt() && at.0 <= b.right.to_pt() && at.1 >= b.top.to_pt() && at.1 <= b.bottom.to_pt();
        if !inside {
            return false;
        }
        self.canvas.adjust = Some(Adjust { id, drag: None, lines: Vec::new() });
        self.update_overlay();
        true
    }

    pub fn end_adjust(&mut self) {
        if self.canvas.adjust.take().is_some() {
            self.update_overlay();
        }
    }

    /// A press while adjusting: on a corner handle (scale), on the picture
    /// or the shape (move), else adjusting ends (false: the press goes on as
    /// usual).
    pub fn adjust_press(&mut self, at: (f64, f64)) -> bool {
        let Some((object, r)) = self.adjusted() else {
            self.end_adjust();
            return false;
        };
        let tol = self.tolerance() * 1.5;
        let corner = corners(r).iter().position(|c| (c.0 - at.0).abs() <= tol && (c.1 - at.1).abs() <= tol);
        let in_picture = at.0 >= r[0].min(r[2]) && at.0 <= r[0].max(r[2]) && at.1 >= r[1].min(r[3]) && at.1 <= r[1].max(r[3]);
        let in_shape = editor::images::shape_box(&object).is_some_and(|b| at.0 >= b.left.to_pt() && at.0 <= b.right.to_pt() && at.1 >= b.top.to_pt() && at.1 <= b.bottom.to_pt());
        if corner.is_none() && !in_picture && !in_shape {
            self.end_adjust();
            return false;
        }
        if let Some(a) = self.canvas.adjust.as_mut() {
            a.drag = Some(AdjustDrag { corner, start: at, picture: r, original: object, changed: false });
        }
        self.canvas.held = Some(Held::Picture);
        true
    }

    pub fn adjust_drag(&mut self, at: (f64, f64)) {
        let snap = if self.canvas.ctrl { 0.0 } else { self.snap_distance().to_pt() };
        let Some(a) = self.canvas.adjust.as_mut() else { return };
        let Some(d) = a.drag.as_mut() else { return };
        let Some(b) = editor::images::shape_box(&d.original) else { return };
        let shape = [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
        let xs = [shape[0], (shape[0] + shape[2]) / 2.0, shape[2]];
        let ys = [shape[1], (shape[1] + shape[3]) / 2.0, shape[3]];
        let p = d.picture;
        let mut lines = Vec::new();
        let new = match d.corner {
            None => {
                let (mut dx, mut dy) = (at.0 - d.start.0, at.1 - d.start.1);
                // The picture's left, middle and right onto the shape's.
                let best = |own: [f64; 3], targets: [f64; 3], shift: f64| {
                    let mut found: Option<(f64, f64)> = None;
                    for o in own {
                        for t in targets {
                            let gap = t - (o + shift);
                            if gap.abs() <= snap && found.is_none_or(|f| gap.abs() < f.0.abs()) {
                                found = Some((gap, t));
                            }
                        }
                    }
                    found
                };
                if let Some((gap, t)) = best([p[0], (p[0] + p[2]) / 2.0, p[2]], xs, dx) {
                    dx += gap;
                    lines.push((true, t, shape[1].min(p[1] + dy), shape[3].max(p[3] + dy)));
                }
                if let Some((gap, t)) = best([p[1], (p[1] + p[3]) / 2.0, p[3]], ys, dy) {
                    dy += gap;
                    lines.push((false, t, shape[0].min(p[0] + dx), shape[2].max(p[2] + dx)));
                }
                [p[0] + dx, p[1] + dy, p[2] + dx, p[3] + dy]
            }
            Some(k) => {
                // The opposite corner stays; the picture keeps its proportions.
                let fixed = corners(p)[(k + 2) % 4];
                let (w0, h0) = ((p[2] - p[0]).abs().max(1e-6), (p[3] - p[1]).abs().max(1e-6));
                let mut s = ((at.0 - fixed.0).abs() / w0).max((at.1 - fixed.1).abs() / h0).max(2.0 / w0.min(h0));
                let sx = if k == 1 || k == 2 { 1.0 } else { -1.0 };
                let sy = if k >= 2 { 1.0 } else { -1.0 };
                // The moving corner onto a shape edge (x first, then y).
                let x = fixed.0 + sx * w0 * s;
                let y = fixed.1 + sy * h0 * s;
                if let Some(t) = xs.iter().copied().filter(|t| (t - x).abs() <= snap && (t - fixed.0) * sx > 0.0).min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs())) {
                    s = (t - fixed.0).abs() / w0;
                    lines.push((true, t, shape[1], shape[3]));
                } else if let Some(t) = ys.iter().copied().filter(|t| (t - y).abs() <= snap && (t - fixed.1) * sy > 0.0).min_by(|a, b| (a - y).abs().total_cmp(&(b - y).abs())) {
                    s = (t - fixed.1).abs() / h0;
                    lines.push((false, t, shape[0], shape[2]));
                }
                let (x, y) = (fixed.0 + sx * w0 * s, fixed.1 + sy * h0 * s);
                [fixed.0.min(x), fixed.1.min(y), fixed.0.max(x), fixed.1.max(y)]
            }
        };
        a.lines = lines;
        let Some(object) = editor::images::cropped(&d.original, b, new) else { return };
        d.changed = object != d.original;
        let _ = Command::Replace { object }.apply(&mut self.session.doc);
        self.session.mark_changed();
        self.update_overlay();
    }

    pub fn adjust_release(&mut self) {
        let Some(a) = self.canvas.adjust.as_mut() else { return };
        a.lines.clear();
        let Some(d) = a.drag.take() else { return };
        if d.changed {
            // The reverse: the shape as it was (the drag changed it live).
            self.session.history.record_done(Command::Replace { object: d.original });
            self.changed();
        }
        self.update_overlay();
    }

    /// The marks while adjusting: the picture's box and corner handles, the
    /// faded picture, red snap lines.
    pub fn adjust_overlay(&mut self, overlay: &mut render::Overlay) {
        let selected = self.canvas.tool.selection.ids.clone();
        let Some((object, r)) = self.adjusted().filter(|(o, _)| selected == [o.id]) else {
            self.canvas.adjust = None;
            return;
        };
        overlay.selected = vec![[r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]];
        overlay.handles = corners(r).iter().map(|c| [c.0, c.1]).collect();
        overlay.hover = None;
        overlay.picture_ghost = Some(object.kind);
        if let Some(a) = &self.canvas.adjust {
            overlay.guides = a.lines.clone();
        }
    }

    /// The pointer over the picture while adjusting.
    pub fn adjust_cursor(&self, at: (f64, f64)) -> Option<CursorIcon> {
        let (_, r) = self.adjusted()?;
        let tol = self.tolerance() * 1.5;
        if let Some(k) = corners(r).iter().position(|c| (c.0 - at.0).abs() <= tol && (c.1 - at.1).abs() <= tol) {
            return Some(if k % 2 == 0 { CursorIcon::NwseResize } else { CursorIcon::NeswResize });
        }
        let inside = at.0 >= r[0] && at.0 <= r[2] && at.1 >= r[1] && at.1 <= r[3];
        inside.then_some(CursorIcon::Move)
    }
}
