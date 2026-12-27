//! Drawing new rectangles, ellipses and lines, without any window code.
//! While the mouse is down, the new shape is only a preview; on release it is
//! added to the page as one undo step.
//!
//! - Start and end points snap to the page and to other objects (7 px or 1 mm,
//!   whichever is larger), otherwise to whole millimetres. Ctrl: no snapping.
//! - Shift: a square or circle; a line at 0, 45 or 90 degrees.
//! - Alt: the start point is the center (rectangles and ellipses).
//! - A click without dragging makes a 50 x 50 mm shape (a 50 mm line) there.

use document::units::Step;
use crate::snap::{self, Guide, Targets};
use document::edit::{Command, Parent};
use document::history::History;
use document::model::{
    BoxShape, Color, Document, Id, Object, ObjectKind, PathShape, Point, Segment, Stroke, Style,
};
use document::units::Length;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Rectangle,
    Ellipse,
    Line,
    /// A text frame: a click makes one that grows with the text (auto
    /// width); a drag sets its width and it grows downward (auto height).
    Text,
}

/// One line of new text (12 pt at 120%), in points.
const ONE_LINE_PT: f64 = 14.4;

/// A new, empty text frame (Source Sans 3 Regular 12 pt, black, left).
fn text_frame(x: Length, y: Length, width: Length, sizing: document::text::TextSizing) -> ObjectKind {
    use document::text::{CharStyle, ParagraphStyle, Story, TextFrame};
    ObjectKind::Text(TextFrame { flow: Default::default(), turn: Default::default(),
        x,
        y,
        width,
        height: Length::from_units(0),
        sizing,
        valign: document::text::VerticalAlign::Top, trim: Default::default(),
        story: Story::plain("", CharStyle::standard(), ParagraphStyle::standard()),
    })
}

/// New shapes: light gray, no outline. New lines: black, 0.35 mm (the round mm
/// value closest to 1 pt; also a standard technical-pen width).
const NEW_FILL: Color = Color { r: 217, g: 217, b: 217 };
const NEW_LINE: Color = Color { r: 0, g: 0, b: 0 };
const NEW_LINE_WIDTH_MM: f64 = 0.35;
/// What a click without dragging makes.
const CLICK_SIZE_MM: f64 = 50.0;

/// Keys held while drawing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Keys {
    /// Square, circle, or a line at 0/45/90 degrees.
    pub shift: bool,
    /// From the center.
    pub alt: bool,
    /// No snapping, no rounding.
    pub ctrl: bool,
}

#[derive(Debug)]
struct Drawing {
    page: usize,
    targets: Targets,
    /// The snapped start point.
    start: (Length, Length),
    /// Where the mouse went down, in points (to tell a click from a drag).
    pressed_at: (f64, f64),
    dragged: bool,
    /// The snapped end point.
    end: (Length, Length),
    keys: Keys,
    /// Red lines for the start point, shown until the mouse moves.
    start_guides: Vec<Guide>,
}

#[derive(Debug)]
pub struct DrawTool {
    pub shape: Shape,
    drawing: Option<Drawing>,
    /// Without a snap, points land on whole steps of this size (from the
    /// document's unit: 1 mm, 1 pt or 1/16 in).
    pub step: Step,
    /// Which layout aids (margins, bleed, guides) it snaps to: the shown ones.
    pub aids: snap::AidSnap,
}

fn pt(v: f64) -> Length {
    Length::from_pt(v)
}

impl DrawTool {
    pub fn new(shape: Shape) -> Self {
        DrawTool {
            shape,
            drawing: None,
            step: Step::from(Length::from_units(Length::UNITS_PER_MM)),
            aids: snap::AidSnap::default(),
        }
    }

    pub fn is_drawing(&self) -> bool {
        self.drawing.is_some()
    }

    /// The mouse went down at `at` (page points).
    pub fn press(
        &mut self,
        doc: &Document,
        page: usize,
        at: (f64, f64),
        snap_distance: Length,
        keys: Keys,
    ) {
        let mut targets = snap::targets_with(doc, page, &[], self.aids);
        // Drawn inside a frame, its contents are the neighbours (an auto
        // layout frame places the new shape itself: none).
        let objects = doc.pages.get(page).map_or(&[][..], |p| &p.objects);
        let frame = crate::reorder::frame_under(objects, at, false).and_then(|f| doc.find_object(f));
        if let Some(ObjectKind::Frame(f)) = frame.map(|o| &o.kind) {
            targets.siblings = match f.layout {
                Some(_) => Vec::new(),
                None => f.children.iter().filter_map(crate::hit::bounds).collect(),
            };
        }
        let (start, guides) = snap::snap_point((pt(at.0), pt(at.1)), &targets, snap_distance, keys.ctrl, self.step);
        self.drawing = Some(Drawing {
            page,
            targets,
            start,
            pressed_at: at,
            dragged: false,
            end: start,
            keys,
            start_guides: guides,
        });
    }

    /// The mouse moved with the button down. `threshold` (points) tells a click
    /// from a drag.
    pub fn drag(&mut self, at: (f64, f64), threshold: f64, snap_distance: Length, keys: Keys) {
        let Some(d) = &mut self.drawing else {
            return;
        };
        if !d.dragged && (at.0 - d.pressed_at.0).hypot(at.1 - d.pressed_at.1) < threshold {
            return;
        }
        d.dragged = true;
        d.keys = keys;
        let to = (pt(at.0), pt(at.1));
        // Also where a gap to a neighbour becomes equal to another gap.
        let mut targets = std::borrow::Cow::Borrowed(&d.targets);
        if self.shape != Shape::Line && !keys.ctrl && !d.targets.siblings.is_empty() {
            let from = if keys.alt { (d.start.0 + d.start.0 - to.0, d.start.1 + d.start.1 - to.1) } else { d.start };
            let m = crate::hit::Bounds::from_corners(from, to);
            let line = |at: Length| snap::Line { at, from: at, to: at };
            let t = targets.to_mut();
            let xs = snap::spacing_edges(&m, &d.targets.siblings, true, to.0 >= d.start.0, !keys.alt);
            let ys = snap::spacing_edges(&m, &d.targets.siblings, false, to.1 >= d.start.1, !keys.alt);
            t.xs.extend(xs.into_iter().map(line));
            t.ys.extend(ys.into_iter().map(line));
        }
        let (end, _) = snap::snap_point(to, &targets, snap_distance, keys.ctrl, self.step);
        d.end = end;
    }

    /// The shape as it would be made now (for the preview), or None.
    pub fn preview(&self) -> Option<ObjectKind> {
        let d = self.drawing.as_ref()?;
        if !d.dragged {
            return None;
        }
        let kind = self.kind_for(d.start, d.end, d.keys)?;
        // A new text frame is still empty: show it as a thin box (at least
        // one line high: 12 pt at 120%).
        if let ObjectKind::Text(t) = &kind {
            return Some(ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: t.x,
                y: t.y,
                width: t.width,
                height: if t.sizing == document::text::TextSizing::Fixed { t.height } else { Length::from_pt(ONE_LINE_PT) },
                corner: document::model::Corner::default(),
                style: Style {
                    fill: None,
                    stroke: Some(Stroke { color: Color { r: 24, g: 119, b: 242 }, width: Length::from_pt(0.5), join: document::model::Join::Sharp, ..Default::default() }),
                    image: None,
                },
            }));
        }
        Some(kind)
    }

    /// The red snap lines to show now. Before the mouse moves: the start point's.
    /// While drawing: every edge or middle of the new shape that lines up with
    /// the page or another object, each line spanning the whole new shape and
    /// the objects on it (so start and end lines look the same).
    pub fn guides(&self) -> Vec<Guide> {
        let Some(d) = &self.drawing else {
            return Vec::new();
        };
        if d.keys.ctrl && d.dragged {
            return Vec::new();
        }
        match self.preview().and_then(|kind| crate::hit::geometry_bounds(&kind)) {
            Some(b) => snap::guides(&b, &d.targets),
            None => d.start_guides.clone(),
        }
    }

    /// The equal gaps to show while drawing.
    pub fn equal_gaps(&self) -> Vec<snap::EqualGap> {
        let Some(d) = self.drawing.as_ref().filter(|d| !d.keys.ctrl && self.shape != Shape::Line) else {
            return Vec::new();
        };
        let drawn = self.preview().and_then(|kind| crate::hit::geometry_bounds(&kind));
        drawn.map_or(Vec::new(), |b| snap::equal_gaps(&b, &d.targets.siblings))
    }

    /// Esc: stop without making anything.
    pub fn cancel(&mut self) {
        self.drawing = None;
    }

    /// The button was released: add the shape to the page as one undo step.
    /// Returns its ID, or None if nothing was made (zero size).
    pub fn release(&mut self, doc: &mut Document, history: &mut History) -> Option<Id> {
        let d = self.drawing.take()?;
        let mut kind = if d.dragged {
            self.kind_for(d.start, d.end, d.keys)?
        } else {
            self.click_shape(d.start)
        };
        // New text has the document's Normal style (Step 19c).
        if let ObjectKind::Text(t) = &mut kind {
            let look = document::styles::look(doc, document::styles::NORMAL);
            t.story = document::text::Story::plain("", look.chars, look.para);
        }
        let page = doc.pages.get(d.page)?;
        // Drawn inside a frame: it goes into that frame (on top of its contents;
        // an auto layout frame then places it). Otherwise onto the page.
        let (parent, index) = match crate::reorder::frame_under(&page.objects, d.pressed_at, false) {
            Some(frame) => (Parent::Group(frame), doc.find_object(frame)?.children().len()),
            None => (Parent::Page(page.id), page.objects.len()),
        };
        let id = doc.new_id();
        let command = Command::Insert {
            parent,
            index,
            object: Object::new(id, kind),
        };
        history.execute(doc, command).ok().map(|()| id)
    }

    /// The shape for a drag from `start` to `end`.
    fn kind_for(&self, start: (Length, Length), end: (Length, Length), keys: Keys) -> Option<ObjectKind> {
        let (mut dx, mut dy) = (end.0 - start.0, end.1 - start.1);
        if self.shape == Shape::Line {
            if keys.shift {
                (dx, dy) = constrain_angle(dx, dy);
            }
            if dx.units() == 0 && dy.units() == 0 {
                return None;
            }
            return Some(line(start, (start.0 + dx, start.1 + dy)));
        }
        if self.shape == Shape::Text {
            // The dragged box. Lower than one line: only the width counts
            // and the frame grows with its text; otherwise a box of that size
            // (text that does not fit spills out below it).
            let (sx, sy) = (Length::from_units(dx.units().abs()), Length::from_units(dy.units().abs()));
            let (left, width) = if keys.alt { (start.0 - sx, sx + sx) } else { (start.0.min(start.0 + dx), sx) };
            let (top, height) = if keys.alt { (start.1 - sy, sy + sy) } else { (start.1.min(start.1 + dy), sy) };
            if width.units() == 0 {
                return None;
            }
            if height < Length::from_pt(ONE_LINE_PT) {
                return Some(text_frame(left, top, width, document::text::TextSizing::AutoHeight));
            }
            let ObjectKind::Text(mut frame) = text_frame(left, top, width, document::text::TextSizing::Fixed) else { unreachable!() };
            frame.height = height;
            return Some(ObjectKind::Text(frame));
        }
        if keys.shift {
            // A square: the larger side, keeping the drag's direction.
            let side = dx.units().abs().max(dy.units().abs());
            let direction = |v: Length| if v.units() < 0 { -1 } else { 1 };
            dx = Length::from_units(side * direction(dx));
            dy = Length::from_units(side * direction(dy));
        }
        let (left, top, right, bottom) = if keys.alt {
            (start.0 - dx, start.1 - dy, start.0 + dx, start.1 + dy)
        } else {
            (start.0, start.1, start.0 + dx, start.1 + dy)
        };
        let shape = BoxShape { turn: Default::default(),
            x: left.min(right),
            y: top.min(bottom),
            width: Length::from_units((right - left).units().abs()),
            height: Length::from_units((bottom - top).units().abs()),
            corner: document::model::Corner::default(),
            style: Style::fill(NEW_FILL),
        };
        if shape.width.units() == 0 || shape.height.units() == 0 {
            return None;
        }
        Some(self.box_kind(shape))
    }

    fn box_kind(&self, shape: BoxShape) -> ObjectKind {
        match self.shape {
            Shape::Ellipse => ObjectKind::Ellipse(shape),
            _ => ObjectKind::Rect(shape),
        }
    }

    /// A click without dragging: 100 x 100 mm with its top-left corner at the
    /// point (a 100 mm line to the right).
    fn click_shape(&self, at: (Length, Length)) -> ObjectKind {
        if self.shape == Shape::Text {
            return text_frame(at.0, at.1, Length::from_units(0), document::text::TextSizing::AutoWidth);
        }
        let size = Length::from_mm(CLICK_SIZE_MM);
        if self.shape == Shape::Line {
            return line(at, (at.0 + size, at.1));
        }
        self.box_kind(BoxShape { turn: Default::default(),
            x: at.0,
            y: at.1,
            width: size,
            height: size,
            corner: document::model::Corner::default(),
            style: Style::fill(NEW_FILL),
        })
    }
}

fn line(from: (Length, Length), to: (Length, Length)) -> ObjectKind {
    ObjectKind::Path(PathShape { turn: Default::default(),
        segments: vec![
            Segment::Move { to: Point { x: from.0, y: from.1 } },
            Segment::Line { to: Point { x: to.0, y: to.1 } },
        ],
        style: Style {
            fill: None,
            stroke: Some(Stroke {
                color: NEW_LINE,
                width: Length::from_mm(NEW_LINE_WIDTH_MM),
                join: document::model::Join::Sharp, ..Default::default()
            }),
            image: None,
        },
    })
}

/// The nearest of 0, 45 and 90 degrees (and their opposites). At 45 degrees
/// both distances are equal, so the line stays exact.
fn constrain_angle(dx: Length, dy: Length) -> (Length, Length) {
    let (ax, ay) = (dx.units().abs(), dy.units().abs());
    let zero = Length::from_units(0);
    // tan(22.5 degrees) is about 0.4142: below it horizontal, above 1/0.4142 vertical.
    if (ay as f64) < (ax as f64) * 0.414_213_562 {
        (dx, zero)
    } else if (ax as f64) < (ay as f64) * 0.414_213_562 {
        (zero, dy)
    } else {
        let side = ax.max(ay);
        (
            Length::from_units(side * dx.units().signum()),
            Length::from_units(side * dy.units().signum()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hit;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn p(x: f64, y: f64) -> (f64, f64) {
        (mm(x).to_pt(), mm(y).to_pt())
    }

    const SNAP: Length = Length::from_units(360_000); // 1 mm
    const THRESHOLD: f64 = 1.0;

    fn blank() -> Document {
        let mut doc = Document::new();
        doc.add_page(mm(210.0), mm(297.0));
        doc
    }

    fn draw(doc: &mut Document, shape: Shape, from: (f64, f64), to: (f64, f64), keys: Keys) -> Option<Object> {
        let mut h = History::new();
        let mut tool = DrawTool::new(shape);
        tool.press(doc, 0, from, SNAP, keys);
        tool.drag(to, THRESHOLD, SNAP, keys);
        let id = tool.release(doc, &mut h)?;
        doc.find_object(id).cloned()
    }

    /// The shape's geometry (lines have an outline, which makes the outer box bigger).
    fn bounds(o: &Object) -> (Length, Length, Length, Length) {
        let b = hit::geometry_bounds(&o.kind).unwrap();
        (b.left, b.top, b.width(), b.height())
    }

    #[test]
    fn a_rectangle_lands_on_whole_millimetres() {
        let mut doc = blank();
        let o = draw(&mut doc, Shape::Rectangle, p(20.3, 30.6), p(70.2, 60.4), Keys::default()).unwrap();
        assert_eq!(bounds(&o), (mm(20.0), mm(31.0), mm(50.0), mm(29.0)));
        assert!(matches!(o.kind, ObjectKind::Rect(ref b) if b.style.fill == Some(NEW_FILL)));
    }

    #[test]
    fn the_start_snaps_to_a_nearby_edge() {
        let mut doc = Document::sample(); // the rect's top edge is at y 217 mm
        let o = draw(&mut doc, Shape::Rectangle, p(130.4, 217.6), p(160.0, 240.0), Keys::default()).unwrap();
        assert_eq!(bounds(&o).1, mm(217.0));
    }

    #[test]
    fn drawing_stops_where_the_gaps_are_equal() {
        let mut doc = blank();
        draw(&mut doc, Shape::Rectangle, p(10.0, 50.0), p(30.0, 80.0), Keys::default()).unwrap();
        draw(&mut doc, Shape::Rectangle, p(90.0, 50.0), p(110.0, 80.0), Keys { ctrl: true, ..Keys::default() }).unwrap();
        // From 37 (a 7 mm gap): the right edge is pulled to 83.
        let mut tool = DrawTool::new(Shape::Rectangle);
        tool.press(&doc, 0, p(37.0, 55.0), SNAP, Keys::default());
        tool.drag(p(82.4, 72.0), THRESHOLD, SNAP, Keys::default());
        let gaps = tool.equal_gaps();
        assert_eq!(gaps.iter().map(|g| g.size).collect::<Vec<_>>(), vec![mm(7.0), mm(7.0)]);
        tool.drag(p(78.0, 72.0), THRESHOLD, SNAP, Keys::default());
        assert!(tool.equal_gaps().is_empty());
    }

    #[test]
    fn ctrl_draws_exactly_where_the_mouse_is() {
        let mut doc = blank();
        let keys = Keys { ctrl: true, ..Keys::default() };
        let o = draw(&mut doc, Shape::Rectangle, p(20.3, 30.6), p(70.2, 60.4), keys).unwrap();
        assert_eq!(bounds(&o).0, mm(20.3));
    }

    #[test]
    fn shift_makes_a_square_and_alt_draws_from_the_center() {
        let mut doc = blank();
        let shift = Keys { shift: true, ..Keys::default() };
        let o = draw(&mut doc, Shape::Ellipse, p(50.0, 50.0), p(90.0, 70.0), shift).unwrap();
        assert_eq!(bounds(&o), (mm(50.0), mm(50.0), mm(40.0), mm(40.0)));
        assert!(matches!(o.kind, ObjectKind::Ellipse(_)));
        let alt = Keys { alt: true, ..Keys::default() };
        let o = draw(&mut doc, Shape::Rectangle, p(100.0, 100.0), p(110.0, 120.0), alt).unwrap();
        assert_eq!(bounds(&o), (mm(90.0), mm(80.0), mm(20.0), mm(40.0)));
    }

    #[test]
    fn shift_keeps_lines_at_0_45_or_90_degrees() {
        let mut doc = blank();
        let shift = Keys { shift: true, ..Keys::default() };
        let o = draw(&mut doc, Shape::Line, p(10.0, 10.0), p(60.0, 13.0), shift).unwrap();
        assert_eq!(bounds(&o), (mm(10.0), mm(10.0), mm(50.0), mm(0.0)), "flat");
        let o = draw(&mut doc, Shape::Line, p(10.0, 10.0), p(50.0, 47.0), shift).unwrap();
        assert_eq!(bounds(&o), (mm(10.0), mm(10.0), mm(40.0), mm(40.0)), "45 degrees");
    }

    #[test]
    fn a_click_makes_a_50_mm_shape() {
        let mut doc = blank();
        let mut h = History::new();
        let mut tool = DrawTool::new(Shape::Rectangle);
        tool.press(&doc, 0, p(30.2, 40.0), SNAP, Keys::default());
        let id = tool.release(&mut doc, &mut h).unwrap();
        let o = doc.find_object(id).unwrap();
        assert_eq!(bounds(o), (mm(30.0), mm(40.0), mm(50.0), mm(50.0)));
    }

    #[test]
    fn a_new_shape_is_one_undo_step_on_top() {
        let mut doc = Document::sample();
        let start = doc.clone();
        let mut h = History::new();
        let mut tool = DrawTool::new(Shape::Rectangle);
        tool.press(&doc, 0, p(10.0, 150.0), SNAP, Keys::default());
        tool.drag(p(40.0, 170.0), THRESHOLD, SNAP, Keys::default());
        assert!(tool.preview().is_some());
        let id = tool.release(&mut doc, &mut h).unwrap();
        assert_eq!(doc.pages[0].objects.last().unwrap().id, id, "on top of the others");
        h.undo(&mut doc).unwrap();
        // The pages are back as they were; the ID counter stays higher (IDs are
        // never handed out twice).
        assert_eq!(doc.pages, start.pages);
    }

    #[test]
    fn a_zero_size_drag_makes_nothing() {
        let mut doc = blank();
        // Both ends round to the same millimetre column: no width.
        assert!(draw(&mut doc, Shape::Rectangle, p(20.1, 10.0), p(20.4, 60.0), Keys::default()).is_none());
        assert!(doc.pages[0].objects.is_empty());
    }

    #[test]
    fn escape_cancels() {
        let mut doc = blank();
        let mut h = History::new();
        let mut tool = DrawTool::new(Shape::Rectangle);
        tool.press(&doc, 0, p(10.0, 10.0), SNAP, Keys::default());
        tool.drag(p(40.0, 40.0), THRESHOLD, SNAP, Keys::default());
        tool.cancel();
        assert!(tool.release(&mut doc, &mut h).is_none());
        assert!(doc.pages[0].objects.is_empty());
    }

    #[test]
    fn start_point_lines_stay_while_drawing() {
        let mut doc = Document::sample(); // the rect's top edge is at y 217 mm
        let mut tool = DrawTool::new(Shape::Rectangle);
        tool.press(&doc, 0, p(150.0, 217.3), SNAP, Keys::default());
        assert!(tool.guides().iter().any(|g| !g.vertical && g.at == mm(217.0)));
        tool.drag(p(180.0, 260.0), THRESHOLD, SNAP, Keys::default());
        let top = tool
            .guides()
            .into_iter()
            .find(|g| !g.vertical && g.at == mm(217.0))
            .expect("still shown after moving away");
        // The new shape reaches x 180; the line spans from the rect (x 20) to it.
        assert_eq!((top.from, top.to), (mm(20.0), mm(180.0)));
        let mut h = History::new();
        tool.release(&mut doc, &mut h);
        assert!(tool.guides().is_empty(), "gone after release");
    }

    #[test]
    fn new_lines_are_0_35_mm() {
        let mut doc = blank();
        let o = draw(&mut doc, Shape::Line, p(10.0, 10.0), p(60.0, 10.0), Keys::default()).unwrap();
        let ObjectKind::Path(path) = &o.kind else { panic!("not a path") };
        assert_eq!(path.style.stroke.unwrap().width, mm(0.35));
    }

    #[test]
    fn the_text_tool_makes_auto_frames() {
        let mut doc = blank();
        let mut h = History::new();
        // A click: a frame that grows with its text, at the point.
        let mut tool = DrawTool::new(Shape::Text);
        tool.press(&doc, 0, p(20.0, 30.0), SNAP, Keys::default());
        let id = tool.release(&mut doc, &mut h).unwrap();
        let ObjectKind::Text(t) = &doc.find_object(id).unwrap().kind else { panic!() };
        assert_eq!((t.x, t.y, t.sizing), (mm(20.0), mm(30.0), document::text::TextSizing::AutoWidth));
        assert!(t.height > mm(4.0), "one empty line high");
        // A drag: a box of that size.
        let mut tool = DrawTool::new(Shape::Text);
        tool.press(&doc, 0, p(20.0, 60.0), SNAP, Keys::default());
        tool.drag(p(100.0, 90.0), THRESHOLD, SNAP, Keys::default());
        assert!(matches!(tool.preview(), Some(ObjectKind::Rect(_))));
        let id = tool.release(&mut doc, &mut h).unwrap();
        let ObjectKind::Text(t) = &doc.find_object(id).unwrap().kind else { panic!() };
        assert_eq!((t.width, t.height, t.sizing), (mm(80.0), mm(30.0), document::text::TextSizing::Fixed));
        // A nearly flat drag: that width, growing with the text.
        let mut tool = DrawTool::new(Shape::Text);
        tool.press(&doc, 0, p(20.0, 120.0), SNAP, Keys::default());
        tool.drag(p(100.0, 122.0), THRESHOLD, SNAP, Keys::default());
        let id = tool.release(&mut doc, &mut h).unwrap();
        let ObjectKind::Text(t) = &doc.find_object(id).unwrap().kind else { panic!() };
        assert_eq!((t.width, t.sizing), (mm(80.0), document::text::TextSizing::AutoHeight));
    }
}
