//! The right panel's parts for running text (Step 22): columns, extra pages
//! and links of a text frame (inside the Text section), and the Text wrap
//! section of any object. What they do is in `editor::flow`.

use crate::App;
use document::units::Length;
use document::wrap::{WrapKind, WrapSide};
use editor::flow::{self, WrapChange};
use editor::input::parse_length_at;
use editor::text_style::{FrameChange, TextProps, Value};
use ui::{icon, tr, ChoiceOption, Control, Icon};

// Control ids (1600 and up).
const FLOW_SECTION: u32 = 1600;
const COLUMNS: u32 = 1601;
const GAP: u32 = 1602;
const IGNORE: u32 = 1603;
const ADD_PAGES: u32 = 1604;
const UNLINK: u32 = 1605;
const STORY: u32 = 1606;
const WRAP_SECTION: u32 = 1610;
const WRAP_KIND: u32 = 1611;
const WRAP_SIDE: u32 = 1612;
const WRAP_ALL: u32 = 1613;
/// Top, right, bottom, left: 1614 + i.
const WRAP_DISTANCE: u32 = 1614;
const WRAP_APART: u32 = 1618;
const WRAP_SOLID: u32 = 1619;
const WRAP_WHITE: u32 = 1620;

const ROW: f64 = 32.0;
const FIELD_H: f64 = 26.0;
/// A label drag: one step per this many pixels.
const SCRUB_PX: f64 = 4.0;
const KINDS: [Option<WrapKind>; 4] = [None, Some(WrapKind::Box), Some(WrapKind::Shape), Some(WrapKind::Jump)];
const SIDES: [WrapSide; 4] = [WrapSide::Both, WrapSide::Left, WrapSide::Right, WrapSide::Wider];

const ALL_FRAMES: u32 = 1607;

pub fn is_flow_id(id: u32) -> bool {
    (1600..1650).contains(&id)
}

fn texts(names: &[String]) -> Vec<ChoiceOption> {
    names.iter().map(|t| ChoiceOption { icon: None, text: Some(t.clone()), tip: String::new() }).collect()
}

fn row(left: f64, right: f64, y: f64) -> [f64; 4] {
    [left, y + (ROW - FIELD_H) / 2.0, right, y + (ROW + FIELD_H) / 2.0]
}

/// The two halves of a row: where the second starts, how wide one is.
fn halves(r: [f64; 4]) -> (f64, f64) {
    let half = (r[2] - r[0] - 8.0) / 2.0;
    (r[0] + half + 8.0, half)
}

impl App {
    /// The one text the selection belongs to (its first frame).
    pub fn one_story(&self) -> Option<document::model::Id> {
        if let Some(e) = &self.typing.edit {
            return Some(e.id);
        }
        match editor::text_style::text_frames(&self.session.doc, &self.canvas.tool.selection.ids)[..] {
            [id] => Some(id),
            _ => None,
        }
    }

    /// Does a selected frame take its size from itself, not from its text
    /// (columns or linked)?
    pub fn own_size_frame(&self) -> bool {
        let doc = &self.session.doc;
        let frames = editor::text_style::selected_frames(doc, &self.canvas.tool.selection.ids);
        frames.iter().any(|id| document::flow::is_linked(doc, *id) || document::flow::text_frame(doc, *id).is_some_and(|t| t.flow.columns > 1))
    }

    /// Do columns and the like change on all pages of the text?
    pub fn all_frames(&self) -> bool {
        let doc = &self.session.doc;
        let Some(id) = self.one_story() else { return false };
        self.right.all_frames.filter(|c| c.0 == id).map_or_else(|| flow::adds_pages(doc, id), |c| c.1)
    }

    /// The selected linked frame as it is now, when a change of its place or
    /// size is to be made on all pages of its text.
    pub fn frame_before(&self) -> Option<flow::FrameBefore> {
        flow::frame_before(&self.session.doc, &self.canvas.tool.selection.ids).filter(|_| self.all_frames())
    }

    /// The other frames of the text follow a change of one (part of its undo step).
    pub fn follow_frame(&mut self, before: &flow::FrameBefore) {
        let session = &mut self.session;
        if flow::follow_frame(&mut session.doc, &mut session.history, before) {
            self.changed();
        }
    }

    /// "Columns and pages" of the Text section, from `y` down.
    pub fn text_flow_controls(&self, c: &mut Vec<Control>, mut y: f64, left: f64, right: f64, p: &TextProps) -> f64 {
        let doc = &self.session.doc;
        let story = self.one_story();
        let linked = story.is_some_and(|id| document::flow::is_linked(doc, id));
        let open = self.right.flow_open || linked || p.columns != Value::Same(1) || p.ignore_wrap != Value::Same(false);
        c.push(Control::Section { id: FLOW_SECTION, rect: [left - 4.0, y + 2.0, right, y + ROW - 2.0], text: tr!("flow-section"), open });
        y += ROW;
        if !open {
            return y;
        }
        if story.is_some_and(|id| document::flow::chain_of(doc, id).len() > 1) {
            c.push(Control::Toggle { id: ALL_FRAMES, rect: row(left, right, y), label: tr!("flow-all-frames"), on: self.all_frames() });
            y += ROW;
        }
        let unit = doc.unit();
        let r = row(left, right, y);
        let (x1, half) = halves(r);
        let columns = p.columns.same().map_or(tr!("mixed"), |n| n.to_string());
        c.push(Control::Field { id: COLUMNS, rect: [r[0] + 64.0, r[1], r[0] + half, r[3]], text: columns, label: Some((tr!("grid-columns"), [r[0], r[1], r[0] + 62.0, r[3]])), scrub: true });
        if p.columns != Value::Same(1) {
            let gap = p.gap.same().map_or(tr!("mixed"), |l| unit.format(*l));
            c.push(Control::Field { id: GAP, rect: [x1 + 40.0, r[1], r[2], r[3]], text: gap, label: Some((tr!("flow-gap"), [x1, r[1], x1 + 38.0, r[3]])), scrub: true });
        }
        y += ROW;
        if let (Some(id), true) = (story, flow::can_link(doc)) {
            c.push(Control::Toggle { id: ADD_PAGES, rect: row(left, right, y), label: tr!("flow-add-pages"), on: flow::adds_pages(doc, id) });
            y += ROW;
        }
        c.push(Control::Toggle { id: IGNORE, rect: row(left, right, y), label: tr!("flow-ignore-wrap"), on: p.ignore_wrap == Value::Same(true) });
        y += ROW;
        let one = self.shown_frame().is_some_and(|id| document::flow::chain_of(doc, id).len() > 1);
        if one {
            c.push(Control::Button { id: UNLINK, rect: row(left, right, y), text: tr!("flow-unlink") });
            y += ROW;
        }
        if story.is_some() {
            c.push(Control::Button { id: STORY, rect: row(left, right, y), text: tr!("flow-story") });
            y += ROW;
        }
        y
    }

    /// The one selected text frame (the one with the cursor).
    fn shown_frame(&self) -> Option<document::model::Id> {
        match self.canvas.tool.selection.ids[..] {
            [id] => document::flow::text_frame(&self.session.doc, id).map(|_| id),
            _ => None,
        }
    }

    /// The Text wrap section, from `y` down.
    pub fn wrap_controls(&self, c: &mut Vec<Control>, mut y: f64, left: f64, right: f64) -> f64 {
        let doc = &self.session.doc;
        let ids = &self.canvas.tool.selection.ids;
        if !ids.iter().any(|id| doc.find_object(*id).is_some()) {
            return y;
        }
        let open = !self.settings.folded_sections.iter().any(|s| s == "wrap");
        c.push(Control::Section { id: WRAP_SECTION, rect: [left - 4.0, y + 2.0, right, y + ROW - 2.0], text: tr!("wrap-section"), open });
        y += ROW;
        if !open {
            return y + 4.0;
        }
        let now = flow::wrap_of(doc, ids);
        let kinds = texts(&[tr!("wrap-off"), tr!("wrap-box"), tr!("wrap-shape"), tr!("wrap-jump")]);
        let selected = now.and_then(|w| KINDS.iter().position(|k| *k == w.map(|w| w.kind)));
        c.push(Control::Choice { id: WRAP_KIND, rect: row(left, right, y), options: kinds, selected });
        y += ROW;
        let Some(Some(w)) = now else { return y + 4.0 };
        if w.kind != WrapKind::Jump {
            let sides = texts(&[tr!("wrap-both"), tr!("wrap-left"), tr!("wrap-right"), tr!("wrap-wider")]);
            c.push(Control::Choice { id: WRAP_SIDE, rect: row(left, right, y), options: sides, selected: SIDES.iter().position(|s| *s == w.side) });
            y += ROW;
        }
        let unit = doc.unit();
        let field = |id: u32, label: String, x0: f64, x1: f64, l: Length, y: f64, c: &mut Vec<Control>| {
            let r = row(left, right, y);
            c.push(Control::Field { id, rect: [x0 + 56.0, r[1], x1, r[3]], text: unit.format(l), label: Some((label, [x0, r[1], x0 + 54.0, r[3]])), scrub: true });
        };
        let r = row(left, right, y);
        let (x1, half) = halves([r[0], r[1], r[2] - 30.0, r[3]]);
        let differ = w.distance.iter().any(|d| *d != w.distance[0]);
        let apart = w.kind != WrapKind::Shape && (self.right.wrap_apart || differ);
        if w.kind != WrapKind::Shape {
            c.push(Control::IconButton { id: WRAP_APART, rect: [right - 26.0, r[1], right, r[3]], icon: icon(if apart { Icon::Unlink } else { Icon::Link }), active: !apart, tip: tr!("wrap-same") });
        }
        if apart {
            field(WRAP_DISTANCE, tr!("text-top"), left, left + half, w.distance[0], y, c);
            field(WRAP_DISTANCE + 2, tr!("text-bottom"), x1, right - 30.0, w.distance[2], y, c);
            y += ROW;
            if w.kind != WrapKind::Jump {
                field(WRAP_DISTANCE + 3, tr!("para-left"), left, left + half, w.distance[3], y, c);
                field(WRAP_DISTANCE + 1, tr!("para-right"), x1, right - 30.0, w.distance[1], y, c);
                y += ROW;
            }
        } else {
            field(WRAP_ALL, tr!("wrap-distance"), left, left + half, w.distance[0], y, c);
            y += ROW;
        }
        // Photos: what counts as empty.
        if w.kind == WrapKind::Shape && ids.iter().filter_map(|id| doc.find_object(*id)).any(document::wrap::has_picture) {
            let r = row(left, right, y);
            let label = tr!("wrap-solid", percent = w.solid as u32);
            c.push(Control::Note { rect: [left, y, left + 128.0, y + ROW], text: label, dim: true });
            c.push(Control::Slider { id: WRAP_SOLID, rect: [left + 134.0, r[1], right - 6.0, r[3]], min: 1.0, max: 99.0, value: Some(w.solid as f64) });
            y += ROW;
            c.push(Control::Toggle { id: WRAP_WHITE, rect: row(left, right, y), label: tr!("wrap-white"), on: w.skip_white });
            y += ROW;
        }
        for line in crate::text_panel::wrap(&tr!("wrap-note"), right - left) {
            c.push(Control::Note { rect: [left, y, right, y + 20.0], text: line, dim: true });
            y += 20.0;
        }
        y + 4.0
    }

    // --- Changes ----------------------------------------------------------------

    /// A text wrap change (`live`: one of a drag, the drag is one undo step).
    fn set_wrap(&mut self, change: WrapChange, live: bool) {
        let ids = self.canvas.tool.selection.ids.clone();
        let session = &mut self.session;
        let join = live && self.right.wrap_step.is_some() && self.right.wrap_step == session.history.latest_step();
        if flow::change_wrap(&mut session.doc, &mut session.history, &ids, change, join) {
            self.right.wrap_step = if live { self.session.history.latest_step() } else { None };
            self.changed();
        }
        self.update_overlay();
    }

    fn distance_change(id: u32, l: Length) -> Option<WrapChange> {
        match id {
            WRAP_ALL => Some(WrapChange::AllDistances(l)),
            WRAP_DISTANCE..WRAP_APART => Some(WrapChange::Distance((id - WRAP_DISTANCE) as usize, l)),
            _ => None,
        }
    }

    fn change_frames(&mut self, change: FrameChange, live: bool) {
        self.style_text(crate::text_panel::TextWhat::Frames(change), live);
    }

    pub fn flow_commit(&mut self, id: u32, text: &str) {
        if id == COLUMNS {
            if let Some(n) = editor::input::parse_number(text).filter(|n| *n >= 1.0) {
                self.change_frames(FrameChange::Columns(n.min(1000.0) as u32), false);
            }
            return;
        }
        let Ok(l) = parse_length_at(text, self.session.doc.unit(), self.session.doc.density()) else { return };
        if id == GAP {
            self.change_frames(FrameChange::Gap(l), false);
        } else if let Some(change) = Self::distance_change(id, l) {
            self.set_wrap(change, false);
        }
    }

    pub fn flow_scrub_start(&mut self, id: u32) {
        let props = editor::text_style::read(&self.session.doc, &self.canvas.tool.selection.ids, self.typing.edit.as_ref());
        let wrap = flow::wrap_of(&self.session.doc, &self.canvas.tool.selection.ids).flatten();
        let start = match id {
            COLUMNS => props.and_then(|p| p.columns.same().map(|n| *n as i64)).unwrap_or(1),
            GAP => props.and_then(|p| p.gap.same().map(|l| l.units())).unwrap_or(0),
            _ => wrap.map_or(0, |w| w.distance[id.checked_sub(WRAP_DISTANCE).map_or(0, |i| (i as usize).min(3))].units()),
        };
        self.right.flow_scrub = Some(start);
        self.right.text_step = None;
        self.right.wrap_step = None;
        document::text::keep_shaped(true);
        self.begin_endless_drag();
    }

    pub fn flow_scrub(&mut self, id: u32, dx: f64) {
        let Some(start) = self.right.flow_scrub else { return };
        if id == COLUMNS {
            let n = (start + (dx / (2.0 * SCRUB_PX)).round() as i64).clamp(1, document::flow::MAX_COLUMNS as i64);
            self.change_frames(FrameChange::Columns(n as u32), true);
            return;
        }
        let (fine, normal, big) = self.session.doc.unit().nudges();
        let step = if self.canvas.shift { big } else if self.canvas.ctrl { fine } else { normal };
        let l = Length::from_units((start + step.units() * (dx / SCRUB_PX).round() as i64).max(0));
        if id == GAP {
            self.change_frames(FrameChange::Gap(l), true);
        } else if let Some(change) = Self::distance_change(id, l) {
            self.set_wrap(change, true);
        }
    }

    pub fn flow_scrub_end(&mut self) {
        self.right.flow_scrub = None;
        document::text::keep_shaped(false);
        self.right.text_step = None;
        self.right.wrap_step = None;
        self.end_endless_drag();
    }

    pub fn flow_slide(&mut self, value: f64) {
        self.set_wrap(WrapChange::Solid(value.round() as u8), true);
    }

    pub fn flow_choose(&mut self, id: u32, i: usize) {
        match id {
            WRAP_KIND => {
                if let Some(k) = KINDS.get(i) {
                    self.set_wrap(WrapChange::Kind(*k), false);
                }
            }
            WRAP_SIDE => {
                if let Some(s) = SIDES.get(i) {
                    self.set_wrap(WrapChange::Side(*s), false);
                }
            }
            _ => {}
        }
    }

    pub fn flow_click(&mut self, id: u32) {
        let doc = &self.session.doc;
        let wrap = flow::wrap_of(doc, &self.canvas.tool.selection.ids).flatten();
        let command = match id {
            STORY => {
                self.toggle_story_editor();
                None
            }
            FLOW_SECTION => {
                self.right.flow_open = !self.right.flow_open;
                None
            }
            WRAP_SECTION => {
                let folded = &mut self.settings.folded_sections;
                match folded.iter().position(|s| s == "wrap") {
                    Some(i) => {
                        folded.remove(i);
                    }
                    None => folded.push("wrap".into()),
                }
                if let Err(e) = self.settings.save() {
                    eprintln!("Could not save the settings: {e}");
                }
                None
            }
            WRAP_APART => {
                let Some(w) = wrap else { return };
                let differ = w.distance.iter().any(|d| *d != w.distance[0]);
                if self.right.wrap_apart || differ {
                    self.right.wrap_apart = false;
                    self.set_wrap(WrapChange::AllDistances(w.distance[0]), false);
                } else {
                    self.right.wrap_apart = true;
                }
                None
            }
            WRAP_WHITE => {
                if let Some(w) = wrap {
                    self.set_wrap(WrapChange::SkipWhite(!w.skip_white), false);
                }
                None
            }
            IGNORE => {
                let props = editor::text_style::read(doc, &self.canvas.tool.selection.ids, self.typing.edit.as_ref());
                if let Some(p) = props {
                    self.change_frames(FrameChange::IgnoreWrap(p.ignore_wrap != Value::Same(true)), false);
                }
                None
            }
            ALL_FRAMES => {
                self.right.all_frames = self.one_story().map(|id| (id, !self.all_frames()));
                None
            }
            ADD_PAGES => self.one_story().and_then(|s| flow::set_adds_pages(doc, s, !flow::adds_pages(doc, s))),
            UNLINK => self.shown_frame().and_then(|f| flow::unlink(doc, f)),
            _ => None,
        };
        if let Some(c) = command {
            // (Unlinked while typing: the text may live in another frame now.)
            if id == UNLINK {
                self.finish_text_edit();
            }
            let session = &mut self.session;
            if session.history.execute(&mut session.doc, c).is_ok() {
                if let Some(e) = self.typing.edit.as_mut() {
                    e.refresh(&self.session.doc);
                }
                self.changed();
            }
        }
        self.update_overlay();
    }
}
