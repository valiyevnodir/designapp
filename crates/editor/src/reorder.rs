//! Dragging an item of an auto layout frame: it floats under the mouse while an
//! invisible placeholder of the same size holds its slot, so the other items
//! make room. Over an auto layout frame the slot moves there (the nearest
//! place in reading order); outside any, there is no slot and the item will
//! land where it is dropped, next to the frame it came from. One undo step.
//!
//! While dragging, the document holds the placeholder instead of the item;
//! on release (or Esc) it is put back exactly as it was, and the real change
//! is then made as one command.

use document::units::Step;
use crate::select::round_to_step;
use document::bounds::{bounds, Bounds};
use document::edit::{locate, Command, Parent};
use document::history::History;
use document::model::{Document, Id, Object, ObjectKind, Style};
use document::units::Length;

#[derive(Debug, Clone, PartialEq)]
pub struct Reorder {
    /// The dragged item as it was.
    item: Object,
    /// Where it was: its parent and place.
    home: (Parent, usize),
    start: (f64, f64),
    start_bounds: Bounds,
    /// The invisible stand-in holding the slot.
    placeholder: Object,
    /// Where the placeholder is now, if anywhere.
    slot: Option<(Parent, usize)>,
    /// How far the item has floated (for drawing it, and for dropping it).
    moved: (Length, Length),
    /// It came out of an auto layout frame (otherwise from a page or group).
    from_frame: bool,
}

fn pt(v: f64) -> Length {
    Length::from_pt(v)
}

/// The auto layout frame `id` is in, if it is in one.
pub fn layout_parent(doc: &Document, id: Id) -> Option<Id> {
    match locate(doc, id)? {
        (Parent::Group(p), _) => match &doc.find_object(p)?.kind {
            ObjectKind::Frame(f) if f.layout.is_some() => Some(p),
            _ => None,
        },
        _ => None,
    }
}

/// The deepest auto layout frame whose box holds the point.
pub fn frame_at(objects: &[Object], at: (f64, f64)) -> Option<Id> {
    frame_near(objects, at, true, 0.0)
}

/// Like `frame_at`, but a point up to `margin` points outside a frame counts
/// as over it (easier to drop into).
pub fn frame_near_at(objects: &[Object], at: (f64, f64), margin: f64) -> Option<Id> {
    frame_near(objects, at, true, margin)
}

/// The deepest frame (with auto layout only, if `layout_only`) whose box
/// holds the point.
pub fn frame_under(objects: &[Object], at: (f64, f64), layout_only: bool) -> Option<Id> {
    frame_near(objects, at, layout_only, 0.0)
}

fn frame_near(objects: &[Object], at: (f64, f64), layout_only: bool, m: f64) -> Option<Id> {
    for o in objects.iter().rev() {
        if let ObjectKind::Frame(f) = &o.kind {
            let inside = bounds(o).is_some_and(|b| {
                at.0 >= b.left.to_pt() - m
                    && at.0 <= b.right.to_pt() + m
                    && at.1 >= b.top.to_pt() - m
                    && at.1 <= b.bottom.to_pt() + m
            });
            if inside {
                return frame_near(&f.children, at, layout_only, m)
                    .or_else(|| (!layout_only || f.layout.is_some()).then_some(o.id));
            }
        }
        if let ObjectKind::Group(g) = &o.kind {
            if let Some(found) = frame_near(&g.children, at, layout_only, m) {
                return Some(found);
            }
        }
    }
    None
}

/// Where in the frame's contents the point belongs: the number of items
/// (not counting the placeholder) that come before the mouse in reading order.
/// An item comes before the mouse once the mouse has passed its middle (in a
/// row: to its right; in a column: below it; in a grid: a row above, or the
/// same row and to its right). Because the placeholder has the item's size,
/// this settles instead of flipping back and forth.
fn index_at(doc: &Document, frame: Id, skip: Id, at: (f64, f64)) -> usize {
    let Some(o) = doc.find_object(frame) else { return 0 };
    let direction = match &o.kind {
        ObjectKind::Frame(f) => f.layout.map(|l| l.direction),
        _ => None,
    };
    o.children()
        .iter()
        .filter(|c| c.id != skip)
        .filter_map(bounds)
        .filter(|b| {
            let (mx, my) = ((b.left.to_pt() + b.right.to_pt()) / 2.0, (b.top.to_pt() + b.bottom.to_pt()) / 2.0);
            match direction {
                Some(document::model::Direction::Column) => at.1 > my,
                Some(document::model::Direction::Grid { .. }) => {
                    at.1 > b.bottom.to_pt() || (at.1 >= b.top.to_pt() && at.0 > mx)
                }
                _ => at.0 > mx,
            }
        })
        .count()
}

impl Reorder {
    /// Start dragging `id` from `at`. An item of an auto layout frame leaves a
    /// placeholder in its slot; any other object just floats.
    pub fn start(doc: &mut Document, id: Id, at: (f64, f64)) -> Option<Reorder> {
        let from_frame = layout_parent(doc, id).is_some();
        let item = doc.find_object(id)?.clone();
        let home = locate(doc, id)?;
        let start_bounds = bounds(&item)?;
        let placeholder = Object::new(
            doc.new_id(),
            ObjectKind::Rect(document::model::BoxShape { turn: Default::default(),
                x: start_bounds.left,
                y: start_bounds.top,
                width: start_bounds.width(),
                height: start_bounds.height(),
                corner: Default::default(),
                style: Style { fill: None, stroke: None, image: None },
            }),
        );
        Command::Delete { id }.apply(doc).ok()?;
        if from_frame {
            Command::Insert { parent: home.0, index: home.1, object: placeholder.clone() }
                .apply(doc)
                .ok()?;
        }
        Some(Reorder {
            item,
            home,
            start: at,
            start_bounds,
            placeholder,
            slot: from_frame.then_some(home),
            moved: (Length::default(), Length::default()),
            from_frame,
        })
    }

    /// Did the item come out of an auto layout frame?
    pub fn from_frame(&self) -> bool {
        self.from_frame
    }

    /// Is it over an auto layout frame now (with a slot waiting)?
    pub fn has_slot(&self) -> bool {
        self.slot.is_some()
    }

    /// Where the drag started.
    pub fn start_point(&self) -> (f64, f64) {
        self.start
    }

    /// The dragged item's ID.
    pub fn item_id(&self) -> Id {
        self.item.id
    }

    /// The mouse moved to `at`.
    pub fn update(&mut self, doc: &mut Document, page: usize, at: (f64, f64)) {
        self.update_near(doc, page, at, 0.0);
    }

    /// Like `update`; within `margin` points of a frame counts as over it.
    pub fn update_near(&mut self, doc: &mut Document, page: usize, at: (f64, f64), margin: f64) {
        self.moved = (pt(at.0) - pt(self.start.0), pt(at.1) - pt(self.start.1));
        let objects = doc.pages.get(page).map_or(&[][..], |p| &p.objects);
        let target = frame_near_at(objects, at, margin).map(|frame| {
            (Parent::Group(frame), index_at(doc, frame, self.placeholder.id, at))
        });
        if target == self.slot {
            return;
        }
        if self.slot.is_some() {
            let _ = Command::Delete { id: self.placeholder.id }.apply(doc);
        }
        if let Some((parent, index)) = target {
            let _ = Command::Insert { parent, index, object: self.placeholder.clone() }.apply(doc);
        }
        self.slot = target;
    }

    /// The floating item where it is now (for drawing).
    pub fn floating(&self) -> Object {
        let mut o = self.item.clone();
        crate::props::translate_object(&mut o, self.moved.0, self.moved.1);
        o
    }

    /// The placeholder's box (where the item will land), if it has a slot.
    pub fn slot_box(&self, doc: &Document) -> Option<Bounds> {
        self.slot?;
        doc.find_object(self.placeholder.id).and_then(bounds)
    }

    /// Put everything back as it was before the drag.
    pub fn cancel(self, doc: &mut Document) {
        if self.slot.is_some() {
            let _ = Command::Delete { id: self.placeholder.id }.apply(doc);
        }
        let _ = Command::Insert { parent: self.home.0, index: self.home.1, object: self.item }.apply(doc);
    }

    /// Drop the item: into its slot, or (without one) where it is, next to
    /// the frame it came from, on whole steps. One undo step. Returns true if
    /// anything changed.
    pub fn finish(self, doc: &mut Document, history: &mut History, step: Step) -> bool {
        let slot = self.slot;
        let id = self.item.id;
        let home = self.home;
        let (moved, start_bounds) = (self.moved, self.start_bounds);
        let item = self.item.clone();
        let self_from_frame = self.from_frame;
        self.cancel(doc);
        let (parent, index, object) = match slot {
            Some((parent, index)) if (parent, index) == home => return false,
            Some((parent, index)) => (parent, index, item),
            None => {
                // Out of a frame: next to (just above) the frame it came from;
                // otherwise back in its own place. Either way, where dropped.
                let (parent, index) = match (self_from_frame, home.0) {
                    (true, Parent::Group(frame)) => match locate(doc, frame) {
                        Some((parent, frame_index)) => (parent, frame_index + 1),
                        None => return false,
                    },
                    _ => home,
                };
                let mut o = item;
                let left = round_to_step(start_bounds.left + moved.0, step);
                let top = round_to_step(start_bounds.top + moved.1, step);
                crate::props::translate_object(&mut o, left - start_bounds.left, top - start_bounds.top);
                // The item leaves its place first, so the other places stay the same.
                (parent, index, o)
            }
        };
        let command = Command::Batch(vec![Command::Delete { id }, Command::Insert { parent, index, object }]);
        history.execute(doc, command).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::model::{
        BoxShape, Color, Corner, Direction, Frame, ItemAlign, Layout, Padding, Sizing,
    };

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn p(x: f64, y: f64) -> (f64, f64) {
        (mm(x).to_pt(), mm(y).to_pt())
    }

    /// A row frame at (10, 10), no padding, with three 10 mm squares 5 mm
    /// apart: x 10..20, 25..35 and 40..50.
    fn setup() -> (Document, Id, Vec<Id>) {
        let mut doc = Document::new();
        let ids: Vec<Id> = (0..3).map(|_| doc.new_id()).collect();
        let frame_id = doc.new_id();
        let children = ids
            .iter()
            .map(|id| {
                Object::new(
                    *id,
                    ObjectKind::Rect(BoxShape { turn: Default::default(),
                        x: mm(0.0),
                        y: mm(0.0),
                        width: mm(10.0),
                        height: mm(10.0),
                        corner: Corner::default(),
                        style: Style::fill(Color { r: 0, g: 0, b: 0 }),
                    }),
                )
            })
            .collect();
        doc.add_page(mm(210.0), mm(297.0)).objects.push(Object::new(
            frame_id,
            ObjectKind::Frame(Frame { turn: Default::default(),
                x: mm(10.0),
                y: mm(10.0),
                width: mm(10.0),
                height: mm(10.0),
                corner: Corner::default(),
                style: Style { fill: None, stroke: None, image: None },
                layout: Some(Layout {
                    direction: Direction::Row,
                    wrap: false,
                    gap: mm(5.0),
                    gap_cross: mm(0.0),
                    padding: Padding::default(),
                    auto_gap: false,
                    align_x: ItemAlign::Start,
                    align_y: ItemAlign::Start,
                    width: Sizing::Hug,
                    height: Sizing::Hug,
                }),
                children,
            }),
        ));
        document::layout::relayout(&mut doc);
        (doc, frame_id, ids)
    }

    fn order(doc: &Document, frame: Id) -> Vec<Id> {
        doc.find_object(frame).unwrap().children().iter().map(|c| c.id).collect()
    }

    #[test]
    fn dragging_the_first_item_past_the_last_reorders_as_one_step() {
        let (mut doc, frame, ids) = setup();
        let start = doc.clone();
        let mut h = History::new();
        let mut r = Reorder::start(&mut doc, ids[0], p(15.0, 15.0)).unwrap();
        r.update(&mut doc, 0, p(48.0, 15.0));
        assert!(r.slot_box(&doc).is_some());
        assert!(r.finish(&mut doc, &mut h, mm(1.0).into()));
        assert_eq!(order(&doc, frame), vec![ids[1], ids[2], ids[0]]);
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.pages, start.pages);
    }

    #[test]
    fn dropping_outside_takes_the_item_out_of_the_frame() {
        let (mut doc, frame, ids) = setup();
        let mut h = History::new();
        let mut r = Reorder::start(&mut doc, ids[1], p(30.0, 15.0)).unwrap();
        r.update(&mut doc, 0, p(30.3, 80.0));
        assert!(r.slot_box(&doc).is_none(), "outside any frame: no slot");
        assert!(r.finish(&mut doc, &mut h, mm(1.0).into()));
        assert_eq!(order(&doc, frame), vec![ids[0], ids[2]]);
        let b = bounds(doc.find_object(ids[1]).unwrap()).unwrap();
        assert_eq!((b.left, b.top), (mm(25.0), mm(75.0)), "where it was dropped, on whole mm");
        assert_eq!(doc.pages[0].objects.last().unwrap().id, ids[1], "next to the frame");
    }

    #[test]
    fn escape_puts_it_back() {
        let (mut doc, _, ids) = setup();
        let start = doc.clone();
        let mut r = Reorder::start(&mut doc, ids[0], p(15.0, 15.0)).unwrap();
        r.update(&mut doc, 0, p(48.0, 15.0));
        r.cancel(&mut doc);
        assert_eq!(doc.pages, start.pages);
    }

    #[test]
    fn clicks_go_into_the_frame_and_a_drag_reorders_the_item() {
        let (mut doc, frame, ids) = setup();
        let mut tool = crate::select::SelectTool::new();
        let mut h = History::new();
        // The first click selects the frame (owner, 24 Nov 2026) ...
        tool.press(&doc, 0, p(15.0, 15.0), 1.0, false, false);
        assert_eq!(tool.selection.ids, vec![frame], "the frame first");
        assert!(!tool.release_in(&mut doc, &mut h));
        // ... the next goes in and selects the item.
        tool.press(&doc, 0, p(15.0, 15.0), 1.0, false, false);
        assert_eq!(tool.selection.ids, vec![frame], "a drag would still move the frame");
        assert!(!tool.release_in(&mut doc, &mut h));
        assert_eq!(tool.selection.ids, vec![ids[0]], "the item");
        tool.press(&doc, 0, p(15.0, 15.0), 1.0, false, false);
        assert_eq!(tool.selection.ids, vec![ids[0]]);
        tool.drag(&mut doc, 0, p(48.0, 15.0), 1.0, mm(1.0), false);
        assert!(tool.reordering(&doc).is_some_and(|(_, slot)| slot.is_some()));
        assert!(tool.release_in(&mut doc, &mut h));
        assert_eq!(order(&doc, frame), vec![ids[1], ids[2], ids[0]]);
        assert_eq!(tool.selection.ids, vec![ids[0]], "still selected");
    }

    #[test]
    fn a_slow_drag_never_flips_back_and_forth() {
        let (mut doc, frame, ids) = setup();
        let mut r = Reorder::start(&mut doc, ids[0], p(15.0, 15.0)).unwrap();
        let mut last = 0usize;
        // From 15 to 49 mm: inside the frame (x 10..50) all the way.
        for k in 0..35 {
            r.update(&mut doc, 0, p(15.0 + k as f64, 15.0));
            let slot = doc.find_object(frame).unwrap().children().iter().position(|c| c.id == r.placeholder.id).unwrap();
            assert!(slot >= last, "went back at {k} mm");
            last = slot;
        }
        assert_eq!(last, 2, "ends at the last place");
    }

    #[test]
    fn an_object_from_the_page_can_be_dragged_into_a_frame() {
        let (mut doc, frame, _) = setup();
        let id = doc.new_id();
        doc.pages[0].objects.push(Object::new(
            id,
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: mm(100.0),
                y: mm(100.0),
                width: mm(10.0),
                height: mm(10.0),
                corner: Corner::default(),
                style: Style::fill(Color { r: 0, g: 0, b: 0 }),
            }),
        ));
        let mut tool = crate::select::SelectTool::new();
        let mut h = History::new();
        tool.press(&doc, 0, p(105.0, 105.0), 1.0, false, false);
        tool.drag(&mut doc, 0, p(60.0, 60.0), 1.0, mm(1.0), false);
        tool.drag(&mut doc, 0, p(48.0, 15.0), 1.0, mm(1.0), false);
        assert!(tool.release_in(&mut doc, &mut h));
        assert_eq!(order(&doc, frame).len(), 4, "it went into the frame");
        assert_eq!(order(&doc, frame)[3], id, "at the end, where it was dropped");
        h.undo(&mut doc).unwrap();
        assert_eq!(order(&doc, frame).len(), 3);
    }

    #[test]
    fn a_new_shape_drawn_inside_a_frame_goes_into_it() {
        let (mut doc, frame, _) = setup();
        let mut tool = crate::draw::DrawTool::new(crate::draw::Shape::Rectangle);
        let mut h = History::new();
        tool.press(&doc, 0, p(30.0, 15.0), mm(1.0), crate::draw::Keys::default());
        tool.release(&mut doc, &mut h).unwrap();
        assert_eq!(order(&doc, frame).len(), 4);
    }
}
