//! Linking text frames on the canvas (Step 22): the small mark at the bottom
//! right of a text frame, choosing or drawing the frame its text goes on in,
//! the lines to the frames before and after, and the dashed line round the
//! space an object with text wrap keeps free. The rules are in
//! `editor::flow`.

use crate::App;
use document::model::{Id, ObjectKind};
use editor::draw::{DrawTool, Shape};
use editor::flow::{self, LinkMark};
use render::LinkSign;
use ui::tr;
use winit::cursor::CursorIcon;

/// The mark's middle: this far from the frame's bottom right corner.
const FROM_CORNER_PX: f64 = 18.0;
/// Frames narrower than this on the screen show no mark.
const NARROWEST_PX: f64 = 44.0;
/// A press this close to the mark's middle is on it.
const REACH_PX: f64 = 9.0;

/// One mark: its frame, its middle in the current page's points, what it says.
type Mark = (Id, (f64, f64), LinkMark);

impl App {
    /// The marks shown now: the selected text frame's, and the red ones of
    /// linked texts that are too long.
    fn link_marks(&self) -> Vec<Mark> {
        let doc = &self.session.doc;
        let mut out: Vec<Mark> = Vec::new();
        if !flow::can_link(doc) || self.canvas.draw.is_some() || self.canvas.tool.is_moving() {
            return out;
        }
        let add = |id: Id, out: &mut Vec<Mark>, wanted: &dyn Fn(LinkMark) -> bool| {
            if out.iter().any(|m| m.0 == id) {
                return;
            }
            if let Some(sign) = flow::mark_of(doc, id).filter(|s| wanted(*s)) {
                if let Some(at) = self.mark_place(id) {
                    out.push((id, at, sign));
                }
            }
        };
        if let Some(from) = self.canvas.linking {
            add(from, &mut out, &|_| true);
        }
        if let [id] = self.canvas.tool.selection.ids[..] {
            let typing = self.is_editing_text();
            add(id, &mut out, &|s| !typing || s == LinkMark::TooLong);
        }
        for page in self.pages_in_view() {
            document::model::for_each_object(&doc.pages[page].objects, &mut |o| {
                if let ObjectKind::Text(t) = &o.kind {
                    if !o.hidden && t.flow.placed().is_some_and(|p| p.too_long) {
                        add(o.id, &mut out, &|s| s == LinkMark::TooLong);
                    }
                }
            });
        }
        out
    }

    /// A frame's corners in the current page's points.
    fn frame_corners(&self, id: Id) -> Option<[(f64, f64); 4]> {
        let doc = &self.session.doc;
        let (dx, dy) = self.offset_of(doc, document::pages::page_of_object(doc, id)?);
        Some(flow::corners(doc, id)?.map(|(x, y)| (x + dx, y + dy)))
    }

    fn mark_place(&self, id: Id) -> Option<(f64, f64)> {
        let [_, _, right, left] = self.frame_corners(id)?;
        let long = (left.0 - right.0).hypot(left.1 - right.1);
        if long < self.px_to_pt(NARROWEST_PX) {
            return None;
        }
        let t = self.px_to_pt(FROM_CORNER_PX) / long;
        Some((right.0 + (left.0 - right.0) * t, right.1 + (left.1 - right.1) * t))
    }

    fn mark_at(&self, at: (f64, f64)) -> Option<Id> {
        let reach = self.px_to_pt(REACH_PX);
        self.link_marks().into_iter().find(|(_, (x, y), _)| (at.0 - x).abs() <= reach && (at.1 - y).abs() <= reach).map(|m| m.0)
    }

    /// The marks, lines and dashed outlines for the overlay.
    pub fn link_overlay(&self, overlay: &mut render::Overlay) {
        let doc = &self.session.doc;
        let sign = |s: LinkMark| match s {
            LinkMark::End => LinkSign::Empty,
            LinkMark::GoesOn => LinkSign::Arrow,
            LinkMark::TooLong => LinkSign::TooLong,
        };
        overlay.link_marks = self.link_marks().into_iter().map(|(_, (x, y), s)| (x, y, sign(s))).collect();
        let still = !self.canvas.tool.is_moving() && self.canvas.draw.is_none() && !self.is_editing_text();
        if let ([id], true) = (&self.canvas.tool.selection.ids[..], still) {
            let (before, after) = flow::neighbours(doc, *id);
            let line = |from: Id, to: Id| Some((self.frame_corners(from)?[2], self.frame_corners(to)?[0]));
            overlay.link_lines.extend(before.and_then(|b| line(b, *id)));
            overlay.link_lines.extend(after.and_then(|a| line(*id, a)));
        }
        if self.is_editing_text() {
            return;
        }
        for o in self.canvas.tool.selected(doc) {
            if let Some(area) = o.wrap.as_ref().and_then(|w| document::wrap::area(doc, o, w)) {
                overlay.wrap_outlines.push(area.outline());
            }
        }
    }

    /// A press on a mark, or the press that says where the text goes on.
    /// True: used up. (False while linking: a new frame is being drawn.)
    pub fn link_press(&mut self) -> bool {
        let (wx, wy) = self.pointer;
        let Some(at) = self.page_point(wx, wy) else { return false };
        if let Some(id) = self.mark_at(at) {
            // On the mark of the frame being linked: never mind.
            if self.canvas.linking.take() != Some(id) {
                self.finish_text_edit();
                if self.session.doc.find_object(id).is_some() {
                    self.start_linking(id);
                }
            }
            self.update_overlay();
            return true;
        }
        let Some(from) = self.canvas.linking else { return false };
        if self.session.doc.find_object(from).is_none() {
            self.stop_linking();
            return false;
        }
        match self.link_target(wx, wy) {
            Some((page, to)) if flow::can_go_on_in(&self.session.doc, from, to) => {
                self.stop_linking();
                self.switch_page(page);
                let session = &mut self.session;
                let done = flow::link(&session.doc, from, to).is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok());
                self.canvas.tool.clear();
                self.canvas.tool.selection.ids = vec![to];
                self.set_cursor(CursorIcon::Default);
                if done {
                    self.changed();
                }
                self.update_overlay();
                true
            }
            Some((_, to)) => {
                self.stop_linking();
                self.set_cursor(CursorIcon::Default);
                let doc = &self.session.doc;
                if document::flow::head_of(doc, from) != document::flow::head_of(doc, to) {
                    let note = if editor::layers::is_locked(doc, to) { tr!("link-locked") } else { tr!("link-taken") };
                    self.toast(&note);
                }
                self.update_overlay();
                true
            }
            None => {
                self.canvas.draw = Some(DrawTool::new(Shape::Text));
                self.apply_aid_settings();
                false
            }
        }
    }

    /// The next click links nothing any more; the hint goes.
    pub fn stop_linking(&mut self) {
        if self.canvas.linking.take().is_some() {
            self.dialogs.toast = None;
        }
    }

    fn start_linking(&mut self, id: Id) {
        self.canvas.linking = Some(id);
        self.canvas.hovered = None;
        self.set_cursor(CursorIcon::Crosshair);
        self.toast(&tr!("link-hint"));
    }

    /// The text frame under a canvas point: its page and itself.
    fn link_target(&self, wx: f64, wy: f64) -> Option<(usize, Id)> {
        let doc = &self.session.doc;
        let (at, page) = (self.page_point(wx, wy)?, self.page_for_press(wx, wy)?);
        let (dx, dy) = document::pages::offset_between(doc, self.viewport.page, page);
        let at = (at.0 + dx.to_pt(), at.1 + dy.to_pt());
        editor::text_edit::text_frame_at(doc, page, at, self.tolerance()).map(|id| (page, id))
    }

    /// The mouse moved while linking or over a mark. True: the pointer is set.
    pub fn link_hover(&mut self, wx: f64, wy: f64) -> bool {
        if self.page_point(wx, wy).is_some_and(|at| self.mark_at(at).is_some()) {
            self.set_cursor(CursorIcon::Pointer);
            return true;
        }
        let Some(from) = self.canvas.linking else { return false };
        let to = self.link_target(wx, wy).map(|t| t.1).filter(|to| flow::can_go_on_in(&self.session.doc, from, *to));
        self.set_cursor(if to.is_some() { CursorIcon::Alias } else { CursorIcon::Crosshair });
        if self.canvas.hovered != to {
            self.canvas.hovered = to;
            self.update_overlay();
        }
        true
    }

    /// A frame drawn while linking: the text goes on in it (part of the
    /// same undo step).
    pub fn link_drawn(&mut self, from: Id, new: Id) {
        for step in [flow::fit_new_frame, flow::link] {
            let session = &mut self.session;
            if let Some(c) = step(&session.doc, from, new) {
                if let Err(e) = session.history.execute_joined(&mut session.doc, c) {
                    eprintln!("Not linked: {e}");
                }
            }
        }
        self.changed();
    }

    /// Text > Fill pages with text: a frame in the current page's margins,
    /// ready to type or paste a whole book into.
    pub fn fill_pages(&mut self) {
        self.set_tool(None);
        let page = self.viewport.page;
        let session = &mut self.session;
        let Some((command, id)) = flow::fill_pages(&mut session.doc, page) else {
            self.toast(&tr!("fill-pages-not"));
            return;
        };
        if session.history.execute(&mut session.doc, command).is_ok() {
            self.changed();
            self.begin_text_edit(id, 0, false);
        }
    }
}
