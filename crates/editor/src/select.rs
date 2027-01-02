//! Selecting and moving objects (Figma-style), without any window code.
//! The window passes page positions in PDF points, plus a tolerance in points
//! (a few screen pixels at the current zoom).
//!
//! - Click: select the top-most object. Shift+click: add or remove it.
//!   Ctrl+click: select the deepest shape under the mouse, even inside groups.
//! - Drag on empty space: a selection box; everything it touches is selected.
//! - Drag on an object: move the selection. It snaps to the page and to other
//!   objects (see `snap`); otherwise the reference point lands on whole
//!   millimetres. With Ctrl held it moves freely. The document changes live;
//!   release records one undo step, Esc puts everything back.
//! - Double-click a group: work inside it. Clicking outside it leaves it.

use document::units::Step;
use crate::hit::{self, Bounds};
use crate::draw::Keys;
use crate::snap::{self, Axis, EqualGap, Guide, RefPoint, Targets};
use document::edit::Command;
use document::history::History;
use document::model::{Document, Id, Object};
use document::units::Length;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// Selected objects, normally all at the same level of the tree.
    pub ids: Vec<Id>,
    /// The group being worked inside (after a double-click), if any.
    pub scope: Option<Id>,
}

#[derive(Debug, Clone, PartialEq)]
enum Gesture {
    Idle,
    /// The button is down but the mouse has not moved far enough to be a drag.
    Pressed {
        at: (f64, f64),
        on_selected_object: bool,
        shift: bool,
        before: Vec<Id>,
        /// A press on an object inside the selected frame: a click (no
        /// drag) goes in and selects that object; a drag moves the frame.
        enter: Option<(Id, Id)>,
    },
    Moving {
        start: (f64, f64),
        /// The selection's box when the drag started.
        start_bounds: Bounds,
        /// What it can snap to (worked out once, when the drag starts).
        targets: Targets,
        /// How far the objects have been moved so far.
        moved: (Length, Length),
        /// The lines it is snapped to right now.
        guides: Vec<Guide>,
        /// Gaps to its neighbours that are equal right now.
        gaps: Vec<EqualGap>,
        /// The diagonal guide it is snapped onto right now, if any.
        slant: Option<document::model::Slant>,
        /// ONE turned shape: its own corners, edge middles and middle at the
        /// start (these snap onto diagonal guides, so an edge at a guide's
        /// angle lands flat on it).
        points: Vec<(Length, Length)>,
        /// Alt+drag: copies are moved and the originals stay; the command
        /// that takes the copies away again, and the originals.
        copy: Option<Box<(Command, Vec<Id>)>>,
    },
    SelectionBox {
        start: (f64, f64),
        now: (f64, f64),
        shift: bool,
        before: Vec<Id>,
    },
    /// Dragging an item of an auto layout frame to another place.
    Reordering(Box<crate::reorder::Reorder>),
    /// Turning one shape with the mouse (just outside a corner).
    Rotating(Box<Rotating>),
    /// Dragging one of the eight handles on the selection's box.
    Resizing {
        handle: Handle,
        start: (f64, f64),
        /// The selection's box and its objects when the drag started.
        start_bounds: Bounds,
        originals: Vec<Object>,
        targets: Targets,
        changed: bool,
        guides: Vec<Guide>,
        gaps: Vec<EqualGap>,
        /// The diagonal guide the dragged handle is snapped onto, if any.
        slant: Option<document::model::Slant>,
        /// The shape was pulled to its picture's own proportions.
        ratio: bool,
        /// ONE turned shape: the drag works in its own upright space
        /// (`originals` then holds its upright copy).
        turned: Option<Box<TurnedResize>>,
    },
}

/// Turning one shape with the mouse round the reference point.
#[derive(Debug, Clone, PartialEq)]
struct Rotating {
    /// The selected objects as they were (one, or several turning as one).
    originals: Vec<Object>,
    /// The point it turns round (page points).
    pivot: (f64, f64),
    /// The mouse's direction from the pivot at the press (degrees,
    /// counter-clockwise), and the shape's angle then (several: 0, the
    /// angle shown is how far they turned).
    start_mouse: f64,
    start_angle: f64,
    /// Diagonal guides on the page: the angle is pulled to theirs.
    slants: Vec<document::model::Slant>,
    /// The angle now (degrees) and the guide it is pulled to, if any.
    angle: f64,
    guide: Option<document::model::Slant>,
    changed: bool,
}

/// The rotate zone: from this far outside a corner of the blue box ...
pub const ROTATE_ZONE_FROM_PX: f64 = 4.0;
/// ... to this far (window pixels; owner, 2 Dec 2026).
pub const ROTATE_ZONE_TO_PX: f64 = 20.0;
/// A turn is pulled to a diagonal guide's angle (or square to it) this close
/// (degrees).
const GUIDE_ANGLE_PULL: f64 = 2.0;

/// Resizing one turned shape along its own sides.
#[derive(Debug, Clone, PartialEq)]
struct TurnedResize {
    /// The shape as it was (put back by Esc, recorded for undo).
    real: Object,
    /// Its own space to the page, in points.
    matrix: kurbo::Affine,
    /// Its own space (to turn the resized copy back).
    own: crate::rotate::Own,
}

/// The one selected object, when it is turned or mirrored (its numbers and
/// handles then follow its own box).
fn turned_one<'a>(selected: &[&'a Object]) -> Option<&'a Object> {
    match selected {
        [o] if crate::rotate::own(o).is_some() => Some(o),
        _ => None,
    }
}

/// The eight handles on the selection's box: corners and edge middles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

/// Nothing gets smaller than this by dragging a handle (it does not flip).
const MIN_SIZE_MM: f64 = 0.1;

impl Handle {
    pub const ALL: [Handle; 8] = [
        Handle::TopLeft,
        Handle::Top,
        Handle::TopRight,
        Handle::Right,
        Handle::BottomRight,
        Handle::Bottom,
        Handle::BottomLeft,
        Handle::Left,
    ];

    /// Which edges it moves: x (-1 left, 0 none, 1 right), y (-1 top, 1 bottom).
    pub fn moves(self) -> (i8, i8) {
        match self {
            Handle::TopLeft => (-1, -1),
            Handle::Top => (0, -1),
            Handle::TopRight => (1, -1),
            Handle::Right => (1, 0),
            Handle::BottomRight => (1, 1),
            Handle::Bottom => (0, 1),
            Handle::BottomLeft => (-1, 1),
            Handle::Left => (-1, 0),
        }
    }

    /// Where it sits on a box.
    pub fn position(self, b: &Bounds) -> (Length, Length) {
        let mid = |a: Length, z: Length| Length::from_units((a.units() + z.units()).div_euclid(2));
        let (mx, my) = self.moves();
        let x = match mx {
            -1 => b.left,
            1 => b.right,
            _ => mid(b.left, b.right),
        };
        let y = match my {
            -1 => b.top,
            1 => b.bottom,
            _ => mid(b.top, b.bottom),
        };
        (x, y)
    }

    /// The mouse pointer shape over this handle (standard cursor names).
    pub fn cursor(self) -> &'static str {
        match self {
            Handle::TopLeft | Handle::BottomRight => "nwse-resize",
            Handle::TopRight | Handle::BottomLeft => "nesw-resize",
            Handle::Top | Handle::Bottom => "ns-resize",
            Handle::Left | Handle::Right => "ew-resize",
        }
    }
}

/// How a dragged edge snaps.
struct EdgeSnap<'a> {
    lines: &'a [snap::Line],
    distance: Length,
    /// Ctrl: no snapping, no rounding.
    free: bool,
    /// The middle stays: the other edge moves the opposite way.
    centered: bool,
    snapping: bool,
    step: Step,
}

/// One axis of a handle drag: the new low and high edges.
fn resize_axis(lo: Length, hi: Length, side: i8, raw: Length, how: &EdgeSnap) -> (Length, Length) {
    let EdgeSnap { lines, distance, free, centered, snapping, step } = *how;
    if side == 0 {
        return (lo, hi);
    }
    let min = Length::from_mm(MIN_SIZE_MM);
    let dragged = if side < 0 { lo } else { hi };
    let mut edge = dragged + raw;
    if !free {
        edge = snap::snap_value(edge, lines, distance, snapping, step);
    }
    if centered {
        // From the center: the other edge moves the opposite way.
        let twice_center = lo.units() + hi.units();
        let half = ((edge.units() * 2 - twice_center).abs() / 2).max(min.units() / 2);
        let (l, h) = (
            Length::from_units((twice_center - 2 * half).div_euclid(2)),
            Length::from_units((twice_center + 2 * half).div_euclid(2)),
        );
        return (l, h);
    }
    if side < 0 {
        (edge.min(hi - min), hi)
    } else {
        (lo, edge.max(lo + min))
    }
}

/// Two edges set `size` apart; `stays`: 0 the low edge stays, 1 the middle,
/// 2 the high edge.
fn sized(lo: Length, hi: Length, stays: usize, size: Length) -> (Length, Length) {
    match stays {
        0 => (lo, lo + size),
        1 => {
            let twice = lo.units() + hi.units();
            let low = Length::from_units((twice - size.units()).div_euclid(2));
            (low, low + size)
        }
        _ => (hi - size, hi),
    }
}

/// The corners, edge middles and middle of ONE selected turned shape's own
/// box, as they lie on the page (none otherwise).
fn turned_points(selected: &[&Object]) -> Vec<(Length, Length)> {
    let Some(o) = turned_one(selected) else { return Vec::new() };
    let (Some(b), Some(m)) = (crate::rotate::own_outer(o), crate::rotate::own(o).map(|w| w.matrix)) else { return Vec::new() };
    let mid = |a: Length, z: Length| Length::from_units((a.units() + z.units()).div_euclid(2));
    let xs = [b.left, mid(b.left, b.right), b.right];
    let ys = [b.top, mid(b.top, b.bottom), b.bottom];
    xs.iter()
        .flat_map(|x| ys.iter().map(move |y| (*x, *y)))
        .map(|(x, y)| {
            let p = m * kurbo::Point::new(x.units() as f64, y.units() as f64);
            (Length::from_units(p.x.round() as i64), Length::from_units(p.y.round() as i64))
        })
        .collect()
}

/// Snapping while resizing ONE turned shape in its own space: the dragged
/// corner (or the dragged edge's corners and middle, sliding along the
/// shape's own direction) snaps to the page's straight lines and onto
/// diagonal guides. `edges` (own space) are changed; returns the red lines
/// and the diagonal guide, or None when nothing was close.
fn turned_snap(
    m: kurbo::Affine,
    edges: &mut (Length, Length, Length, Length),
    (mx, my): (i8, i8),
    centered: (bool, bool),
    targets: &snap::Targets,
    distance: Length,
) -> Option<(Vec<Guide>, Option<document::model::Slant>)> {
    let inv = m.inverse();
    let (left, right, top, bottom) = *edges;
    let page = |x: Length, y: Length| m * kurbo::Point::new(x.to_pt(), y.to_pt());
    let lines_at = |q: kurbo::Point| {
        let point = Bounds { left: pt(q.x), top: pt(q.y), right: pt(q.x), bottom: pt(q.y) };
        snap::guides(&point, targets).into_iter().fold(Vec::new(), |mut acc: Vec<Guide>, g| {
            if !acc.contains(&g) {
                acc.push(g);
            }
            acc
        })
    };
    // Moves one edge (from the middle: the other one the opposite way).
    let set = |lo: &mut Length, hi: &mut Length, side: i8, both: bool, to: Length| {
        if side < 0 {
            let d = to - *lo;
            *lo = to;
            if both {
                *hi = *hi - d;
            }
        } else {
            let d = to - *hi;
            *hi = to;
            if both {
                *lo = *lo - d;
            }
        }
    };
    if mx != 0 && my != 0 {
        // A corner: free in both directions, it snaps like a point.
        let cx = if mx < 0 { left } else { right };
        let cy = if my < 0 { top } else { bottom };
        let p = page(cx, cy);
        let start = (pt(p.x), pt(p.y));
        let ((sx, sy), _) = snap::snap_point(start, targets, distance, false, Step::from(Length::from_units(1)));
        if (sx, sy) == start {
            return None;
        }
        let q = kurbo::Point::new(sx.to_pt(), sy.to_pt());
        let local = inv * q;
        let (mut l, mut r, mut t, mut b) = *edges;
        set(&mut l, &mut r, mx, centered.0, pt(local.x));
        set(&mut t, &mut b, my, centered.1, pt(local.y));
        let min = Length::from_mm(MIN_SIZE_MM);
        if r - l < min || b - t < min {
            return None;
        }
        *edges = (l, r, t, b);
        let guides = lines_at(q);
        let slant = if guides.is_empty() { snap::onto_slant(start, false, false, &targets.slants, distance).map(|(_, s)| s) } else { None };
        return Some((guides, slant));
    }
    // An edge: it slides along the shape's own direction.
    let horizontal = mx != 0;
    let side = if horizontal { mx } else { my };
    let origin = m * kurbo::Point::ZERO;
    let axis = if horizontal { m * kurbo::Point::new(1.0, 0.0) } else { m * kurbo::Point::new(0.0, 1.0) };
    let d = axis - origin;
    let points: Vec<kurbo::Point> = if horizontal {
        let x = if mx < 0 { left } else { right };
        let mid = Length::from_units((top.units() + bottom.units()).div_euclid(2));
        vec![page(x, top), page(x, mid), page(x, bottom)]
    } else {
        let y = if my < 0 { top } else { bottom };
        let mid = Length::from_units((left.units() + right.units()).div_euclid(2));
        vec![page(left, y), page(mid, y), page(right, y)]
    };
    let limit = distance.to_pt();
    let mut best: Option<(f64, Option<document::model::Slant>, kurbo::Point)> = None;
    let mut consider = |t: f64, s: Option<document::model::Slant>, q: kurbo::Point| {
        if t.is_finite() && t.abs() <= limit && best.as_ref().is_none_or(|(b, _, _)| t.abs() < b.abs()) {
            best = Some((t, s, q + d * t));
        }
    };
    for q in &points {
        if d.x.abs() > 1e-9 {
            for l in &targets.xs {
                consider((l.at.to_pt() - q.x) / d.x, None, *q);
            }
        }
        if d.y.abs() > 1e-9 {
            for l in &targets.ys {
                consider((l.at.to_pt() - q.y) / d.y, None, *q);
            }
        }
        // Diagonal guides: where the point meets the guide's line (an edge at
        // the guide's angle lands flat on it).
        for s in &targets.slants {
            let (gx, gy) = s.direction();
            let n = kurbo::Vec2::new(-gy, gx);
            let along = n.dot(d);
            if along.abs() > 1e-9 {
                let o = kurbo::Point::new(s.x.to_pt(), s.y.to_pt());
                consider(n.dot(o - *q) / along, Some(*s), *q);
            }
        }
    }
    let (t, slant, landed) = best?;
    let (mut l, mut r, mut tp, mut b) = *edges;
    if horizontal {
        let now = if side < 0 { l } else { r };
        set(&mut l, &mut r, side, centered.0, now + pt(t));
    } else {
        let now = if side < 0 { tp } else { b };
        set(&mut tp, &mut b, side, centered.1, now + pt(t));
    }
    let min = Length::from_mm(MIN_SIZE_MM);
    if r - l < min || b - tp < min {
        return None;
    }
    *edges = (l, r, tp, b);
    let guides = if slant.is_some() { Vec::new() } else { lines_at(landed) };
    Some((guides, slant))
}

#[derive(Debug)]
pub struct SelectTool {
    pub selection: Selection,
    gesture: Gesture,
    /// The point of the selection that the numbers and mm rounding refer to.
    pub reference: RefPoint,
    /// Snap to the page and other objects while dragging.
    pub snapping: bool,
    /// Without a snap, the reference point lands on whole steps of this size
    /// (from the document's unit: 1 mm, 1 pt or 1/16 in).
    pub step: Step,
    /// How far the last drag or arrow key moved the selection (for Ctrl+D,
    /// which repeats the move of a duplicate).
    pub last_move: Option<(Length, Length)>,
    /// After an Alt+drag: the copies and how far from the originals (so
    /// Ctrl+D repeats it).
    pub duplicated: Option<(Vec<Id>, Length, Length)>,
    /// Which layout aids (margins, bleed, guides) it snaps to: the shown ones.
    pub aids: snap::AidSnap,
    /// How far several selected objects were turned as one since they were
    /// selected (Figma: the selection's angle; 0 turns them back): the
    /// selection it belongs to and the angle (1/1000 degree).
    whole_turn: (Vec<Id>, i64),
    /// More to line up with (the other pages and what is on them) while a
    /// selection across pages is worked with (`across`).
    pub more: Vec<Bounds>,
}

impl Default for SelectTool {
    fn default() -> Self {
        SelectTool {
            selection: Selection::default(),
            gesture: Gesture::Idle,
            reference: RefPoint::default(),
            snapping: true,
            step: Step::from(Length::from_units(Length::UNITS_PER_MM)),
            last_move: None,
            duplicated: None,
            aids: snap::AidSnap::default(),
            whole_turn: (Vec::new(), 0),
            more: Vec::new(),
        }
    }
}

/// The item inside a frame under the point, if there is one (a click on a
/// selected frame goes into it, one level per click; owner, 24 Nov 2026).
fn item_in_frame(object: &Object, at: (f64, f64), tol: f64) -> Option<Id> {
    match &object.kind {
        document::model::ObjectKind::Frame(f) => hit::top_most(&f.children, at.0, at.1, tol).map(|o| o.id),
        _ => None,
    }
}

/// The deepest shape under the point (inside groups too), and the group it is in.
fn deepest(objects: &[Object], at: (f64, f64), tol: f64, parent: Option<Id>) -> Option<(Id, Option<Id>)> {
    let object = hit::top_most(objects, at.0, at.1, tol)?;
    if object.children().is_empty() {
        return Some((object.id, parent));
    }
    deepest(object.children(), at, tol, Some(object.id))
}

/// Round to the nearest whole millimetre (halves round up).
pub fn round_to_mm(l: Length) -> Length {
    round_to_step(l, Step::from(Length::from_units(Length::UNITS_PER_MM)))
}

/// Round to the nearest whole step (1 mm, 1 pt, 1/16 in; halves round up).
pub fn round_to_step(l: Length, step: Step) -> Length {
    step.round(l)
}

fn pt(v: f64) -> Length {
    Length::from_pt(v)
}

impl SelectTool {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget the selection (for example when another page is shown).
    pub fn clear(&mut self) {
        self.selection = Selection::default();
        self.gesture = Gesture::Idle;
    }

    fn targets(&self, doc: &Document, page: usize) -> Targets {
        let mut t = snap::targets_with(doc, page, &self.selection.ids, self.aids);
        t.add_more(&self.more);
        t
    }

    /// A press somewhere in the selection, wherever its objects are: a drag
    /// moves all of it.
    pub fn press_selection(&mut self, at: (f64, f64)) {
        self.gesture = Gesture::Pressed { at, on_selected_object: true, shift: false, before: Vec::new(), enter: None };
    }

    /// A press on empty space with Shift: a box that adds.
    pub fn press_empty(&mut self, at: (f64, f64)) {
        self.gesture = Gesture::Pressed { at, on_selected_object: false, shift: true, before: self.selection.ids.clone(), enter: None };
    }

    /// The objects that can be picked right now: inside the entered group, or
    /// directly on the page.
    fn level<'a>(&self, doc: &'a Document, page: usize) -> &'a [Object] {
        if let Some(scope) = self.selection.scope {
            // Inside a locked group nothing can be clicked (a click leaves it).
            if crate::layers::is_locked(doc, scope) {
                return &[];
            }
            if let Some(group) = doc.find_object(scope) {
                return group.children();
            }
        }
        doc.pages.get(page).map_or(&[], |p| &p.objects)
    }

    /// The object under the point at the current level. Clicking outside the
    /// entered group leaves it.
    fn pick(&mut self, doc: &Document, page: usize, at: (f64, f64), tol: f64) -> Option<Id> {
        if let Some(found) = hit::top_most(self.level(doc, page), at.0, at.1, tol) {
            return Some(found.id);
        }
        if self.selection.scope.take().is_some() {
            self.selection.ids.clear();
            return hit::top_most(self.level(doc, page), at.0, at.1, tol).map(|o| o.id);
        }
        None
    }

    /// The selection's blue box when it is ONE turned object: the four
    /// corners of its own box as they lie on the page (points).
    pub fn turned_box(&self, doc: &Document) -> Option<[(f64, f64); 4]> {
        let selected = self.selected(doc);
        let o = turned_one(&selected)?;
        let pt = Length::from_units(1).to_pt();
        Some(crate::rotate::own_corners(o)?.map(|(x, y)| (x * pt, y * pt)))
    }

    /// The corner whose rotate zone is under the point (`px`: points per
    /// window pixel): just outside a corner of ONE selected shape that can
    /// turn (groups and several objects: Step 16c).
    pub fn rotate_zone_at(&self, doc: &Document, at: (f64, f64), px: f64) -> Option<Handle> {
        if !matches!(self.gesture, Gesture::Idle) || self.locked(doc) {
            return None;
        }
        let selected = self.selected(doc);
        if selected.is_empty() || !selected.iter().all(|o| crate::rotate::can_turn(o)) || self.handle_at(doc, at, px * 6.0).is_some() {
            return None;
        }
        // One turned object: in its own space (turning keeps distances);
        // otherwise the blue box around the selection.
        let (b, p) = match turned_one(&selected).and_then(crate::rotate::own) {
            Some(w) => {
                let q = crate::rotate::in_points(w.matrix).inverse() * kurbo::Point::new(at.0, at.1);
                (hit::bounds(&w.local)?, (q.x, q.y))
            }
            None => (hit::bounds_of_all(selected.iter().copied())?, at),
        };
        let (l, t, r, bt) = (b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt());
        let inside = p.0 >= l && p.0 <= r && p.1 >= t && p.1 <= bt;
        if inside {
            return None;
        }
        let corners = [(Handle::TopLeft, l, t, -1.0, -1.0), (Handle::TopRight, r, t, 1.0, -1.0), (Handle::BottomRight, r, bt, 1.0, 1.0), (Handle::BottomLeft, l, bt, -1.0, 1.0)];
        corners.into_iter().find_map(|(h, cx, cy, sx, sy)| {
            // How far outside the corner, along each side (negative: inside).
            let (ox, oy) = ((p.0 - cx) * sx, (p.1 - cy) * sy);
            let out = ox.max(0.0).hypot(oy.max(0.0));
            let near = ox > -ROTATE_ZONE_FROM_PX * px && oy > -ROTATE_ZONE_FROM_PX * px;
            (near && out <= ROTATE_ZONE_TO_PX * px).then_some(h)
        })
    }

    /// Start turning the selected shape when the point is in a rotate zone
    /// (`px`: points per window pixel). Returns true if it started.
    pub fn press_rotate(&mut self, doc: &Document, page: usize, at: (f64, f64), px: f64) -> bool {
        if self.rotate_zone_at(doc, at, px).is_none() {
            return false;
        }
        let selected = self.selected(doc);
        // One object: round the reference point of its own box, from its
        // angle; several: round the reference point of the box around them.
        let (pivot, start_angle) = match selected[..] {
            [o] => (crate::rotate::anchor(o, self.reference), crate::rotate::angle_of(o).unwrap_or(0) as f64 / 1000.0),
            _ => (hit::bounds_of_all(selected.iter().copied()).map(|b| self.reference.of(&b)), 0.0),
        };
        let Some(pivot) = pivot else { return false };
        let pivot = (pivot.0.to_pt(), pivot.1.to_pt());
        let start_mouse = (-(at.1 - pivot.1)).atan2(at.0 - pivot.0).to_degrees();
        // Pulled to diagonal guides' angles: one object only.
        let slants = if self.snapping && selected.len() == 1 { snap::targets_with(doc, page, &self.selection.ids, self.aids).slants } else { Vec::new() };
        let originals: Vec<Object> = selected.into_iter().cloned().collect();
        self.gesture = Gesture::Rotating(Box::new(Rotating {
            originals,
            pivot,
            start_mouse,
            start_angle,
            slants,
            angle: start_angle,
            guide: None,
            changed: false,
        }));
        true
    }

    /// How far the selected objects were turned as one since they were
    /// selected (1/1000 degree; another selection starts at 0).
    pub fn whole_angle(&self) -> i64 {
        let kept = if self.whole_turn.0 == self.selection.ids { self.whole_turn.1 } else { 0 };
        // While several objects are being turned with the mouse: live.
        match &self.gesture {
            Gesture::Rotating(r) if r.originals.len() > 1 => document::turn::normalize(kept + (r.angle * 1000.0).round() as i64),
            _ => kept,
        }
    }

    /// Remember the selection's angle as a whole (after turning it as one).
    pub fn set_whole_angle(&mut self, angle: i64) {
        self.whole_turn = (self.selection.ids.clone(), document::turn::normalize(angle));
    }

    /// Forget it (undo, redo: the objects may be back where they were).
    pub fn forget_whole_angle(&mut self) {
        self.whole_turn = (Vec::new(), 0);
    }

    /// While turning with the mouse: the angle now (degrees, counter-clockwise).
    pub fn rotating(&self) -> Option<f64> {
        match &self.gesture {
            Gesture::Rotating(r) => Some(r.angle),
            _ => None,
        }
    }

    fn rotate_to(&mut self, doc: &mut Document, at: (f64, f64), keys: Keys) -> bool {
        let reference = self.reference;
        let Gesture::Rotating(r) = &mut self.gesture else { return false };
        let mouse = (-(at.1 - r.pivot.1)).atan2(at.0 - r.pivot.0).to_degrees();
        let raw = r.start_angle + (mouse - r.start_mouse);
        // Pulled to a diagonal guide's angle, or square to it (not with
        // Shift or Ctrl); else whole degrees (Shift: 15 degree steps, Ctrl:
        // tenths of a degree).
        r.guide = None;
        let mut angle = if keys.shift {
            (raw / 15.0).round() * 15.0
        } else if keys.ctrl {
            (raw * 10.0).round() / 10.0
        } else {
            raw.round()
        };
        if !keys.shift && !keys.ctrl {
            let pulled = r
                .slants
                .iter()
                .map(|s| {
                    let off = (raw - s.degrees()).rem_euclid(90.0);
                    let off = if off > 45.0 { off - 90.0 } else { off };
                    (off, *s)
                })
                .filter(|(off, _)| off.abs() <= GUIDE_ANGLE_PULL)
                .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
            if let Some((off, s)) = pulled {
                angle = raw - off;
                r.guide = Some(s);
            }
        }
        let turned = match r.originals.as_slice() {
            [one] => match crate::rotate::turned_to(one, reference, angle) {
                Some(t) => vec![t],
                None => return false,
            },
            several => crate::rotate::turned_all(several, reference, (angle * 1000.0).round() as i64),
        };
        r.angle = if r.originals.len() == 1 { document::turn::Turn::default().with_degrees(angle).degrees() } else { angle };
        for t in &turned {
            let _ = Command::Replace { object: t.clone() }.apply(doc);
        }
        r.changed = turned != r.originals;
        true
    }

    /// The angle of ONE selected turned shape (its handles turn with it).
    pub fn handle_angle(&self, doc: &Document) -> f64 {
        let selected = self.selected(doc);
        turned_one(&selected).and_then(crate::rotate::angle_of).map_or(0.0, |a| a as f64 / 1000.0)
    }

    /// The pointer over a handle (standard names): for a turned shape the
    /// resize arrow nearest to the way the handle points on the page.
    pub fn handle_cursor(&self, doc: &Document, handle: Handle) -> &'static str {
        let selected = self.selected(doc);
        let Some(o) = turned_one(&selected) else { return handle.cursor() };
        let (Some(b), Some(m)) = (crate::rotate::own_outer(o), crate::rotate::own(o).map(|w| crate::rotate::in_points(w.matrix))) else { return handle.cursor() };
        let (x, y) = handle.position(&b);
        let (cx, cy) = Handle::ALL.iter().fold((0.0, 0.0), |acc, h| {
            let p = h.position(&b);
            (acc.0 + p.0.to_pt() / 8.0, acc.1 + p.1.to_pt() / 8.0)
        });
        let d = (m * kurbo::Point::new(x.to_pt(), y.to_pt())) - (m * kurbo::Point::new(cx, cy));
        // Its direction on the page, counter-clockwise, folded into 0..180.
        let a = (-d.y).atan2(d.x).to_degrees().rem_euclid(180.0);
        match ((a + 22.5) / 45.0).floor() as i64 % 4 {
            0 => "ew-resize",
            1 => "nesw-resize",
            2 => "ns-resize",
            _ => "nwse-resize",
        }
    }

    /// The handles of the selection's box, if anything is selected.
    pub fn handles(&self, doc: &Document) -> Vec<(Handle, (Length, Length))> {
        // Locked objects (picked in the layers list) have no handles.
        if self.locked(doc) {
            return Vec::new();
        }
        // One turned object: its own box's handles, turned with it.
        let selected = self.selected(doc);
        if let Some(o) = turned_one(&selected) {
            let (Some(b), Some(m)) = (crate::rotate::own_outer(o), crate::rotate::own(o).map(|w| w.matrix)) else { return Vec::new() };
            return Handle::ALL
                .iter()
                .map(|h| {
                    let (x, y) = h.position(&b);
                    let p = m * kurbo::Point::new(x.units() as f64, y.units() as f64);
                    (*h, (Length::from_units(p.x.round() as i64), Length::from_units(p.y.round() as i64)))
                })
                .collect();
        }
        match self.selection_bounds(doc) {
            Some((b, _)) => Handle::ALL.iter().map(|h| (*h, h.position(&b))).collect(),
            None => Vec::new(),
        }
    }

    /// The handle under the point (within `radius` points), if any.
    pub fn handle_at(&self, doc: &Document, at: (f64, f64), radius: f64) -> Option<Handle> {
        let handles = self.handles(doc);
        let square = handles
            .iter()
            .filter(|(_, (x, y))| (x.to_pt() - at.0).abs() <= radius && (y.to_pt() - at.1).abs() <= radius)
            .min_by(|a, b| {
                let d = |p: &(Length, Length)| (p.0.to_pt() - at.0).hypot(p.1.to_pt() - at.1);
                d(&a.1).total_cmp(&d(&b.1))
            })
            .map(|(h, _)| *h);
        if square.is_some() || handles.is_empty() {
            return square;
        }
        // Anywhere along an edge of the blue box works like that edge's
        // middle handle (owner, 23 Nov 2026). A turned object: its own box,
        // with the point taken into its own space.
        let selected = self.selected(doc);
        let (b, at) = match turned_one(&selected) {
            Some(o) => {
                let m = crate::rotate::in_points(crate::rotate::own(o)?.matrix);
                let p = m.inverse() * kurbo::Point::new(at.0, at.1);
                (crate::rotate::own_outer(o)?, (p.x, p.y))
            }
            None => (self.selection_bounds(doc)?.0, at),
        };
        let (l, t, r, btm) = (b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt());
        let between = |v: f64, lo: f64, hi: f64| v >= lo && v <= hi;
        if between(at.1, t, btm) && (at.0 - l).abs() <= radius {
            Some(Handle::Left)
        } else if between(at.1, t, btm) && (at.0 - r).abs() <= radius {
            Some(Handle::Right)
        } else if between(at.0, l, r) && (at.1 - t).abs() <= radius {
            Some(Handle::Top)
        } else if between(at.0, l, r) && (at.1 - btm).abs() <= radius {
            Some(Handle::Bottom)
        } else {
            None
        }
    }

    /// The mouse button went down. `deep` (Ctrl held) picks the deepest shape.
    /// On a handle of the selection, a resize starts instead.
    pub fn press(
        &mut self,
        doc: &Document,
        page: usize,
        at: (f64, f64),
        tol: f64,
        shift: bool,
        deep: bool,
    ) {
        if let Some(handle) = self.handle_at(doc, at, tol * 1.5) {
            // One turned shape: resized in its own upright space; its
            // dragged corner or edge snaps in page space (`turned_snap`).
            let selected = self.selected(doc);
            if let Some(o) = turned_one(&selected) {
                let Some(own) = crate::rotate::own(o) else { return };
                let Some(b) = hit::bounds(&own.local) else { return };
                let matrix = crate::rotate::in_points(own.matrix);
                let upright = own.local.clone();
                let p = matrix.inverse() * kurbo::Point::new(at.0, at.1);
                self.gesture = Gesture::Resizing {
                    handle,
                    start: (p.x, p.y),
                    start_bounds: b,
                    originals: vec![upright],
                    targets: self.targets(doc, page),
                    changed: false,
                    guides: Vec::new(),
                    gaps: Vec::new(),
                    slant: None,
                    ratio: false,
                    turned: Some(Box::new(TurnedResize { real: o.clone(), matrix, own })),
                };
                return;
            }
            if let Some((b, _)) = self.selection_bounds(doc) {
                self.gesture = Gesture::Resizing {
                    handle,
                    start: at,
                    start_bounds: b,
                    originals: self.selected(doc).into_iter().cloned().collect(),
                    targets: self.targets(doc, page),
                    changed: false,
                    guides: Vec::new(),
                    gaps: Vec::new(),
                    slant: None,
                    ratio: false,
                    turned: None,
                };
                return;
            }
        }
        let before = self.selection.ids.clone();
        let mut enter = None;
        let picked = if deep {
            let objects = doc.pages.get(page).map_or(&[][..], |p| &p.objects);
            let found = deepest(objects, at, tol, None);
            if let Some((_, group)) = found {
                if self.selection.scope != group {
                    // Working inside that shape's group from now on.
                    self.selection.scope = group;
                    if !shift {
                        self.selection.ids.clear();
                    }
                }
            }
            found.map(|(id, _)| id)
        } else {
            // Something under the mouse at this level wins; otherwise the
            // selection can be grabbed anywhere inside its blue box, so a drag
            // does not miss it (a group, a thin line, several objects).
            // A frame is selected first; once it is selected (alone), a click
            // on an object inside it goes in (on release, so a drag still
            // moves the frame).
            let at_level = hit::top_most(self.level(doc, page), at.0, at.1, tol).map(|o| {
                if !shift && self.selection.ids == [o.id] {
                    enter = item_in_frame(o, at, tol).map(|item| (item, o.id));
                }
                o.id
            });
            match at_level {
                Some(id) => Some(id),
                None => self
                    .selection_box_at(doc, at, tol)
                    .or_else(|| self.pick(doc, page, at, tol)),
            }
        };
        let ids = &mut self.selection.ids;
        let on_selected_object = match picked {
            Some(id) if shift => {
                if let Some(i) = ids.iter().position(|x| *x == id) {
                    ids.remove(i);
                    false
                } else {
                    ids.push(id);
                    true
                }
            }
            Some(id) => {
                if !ids.contains(&id) {
                    *ids = vec![id];
                }
                true
            }
            None => {
                if !shift {
                    ids.clear();
                }
                false
            }
        };
        self.gesture = Gesture::Pressed {
            at,
            on_selected_object,
            shift,
            before: if picked.is_some() { Vec::new() } else { before },
            enter,
        };
    }

    /// The mouse moved with the button down. `threshold` (points) is how far it
    /// must move before a click becomes a drag; `snap_distance` is how close
    /// counts for snapping; `free` (Ctrl held) moves without snapping or
    /// rounding. Returns true if the document changed.
    pub fn drag(
        &mut self,
        doc: &mut Document,
        page: usize,
        at: (f64, f64),
        threshold: f64,
        snap_distance: Length,
        free: bool,
    ) -> bool {
        let keys = Keys { ctrl: free, ..Keys::default() };
        self.drag_with(doc, page, at, threshold, snap_distance, keys)
    }

    /// Like `drag`, with all the keys: resizing uses Shift (keep proportion),
    /// Alt (from the center) and Ctrl (no snapping, no rounding).
    pub fn drag_with(
        &mut self,
        doc: &mut Document,
        page: usize,
        at: (f64, f64),
        threshold: f64,
        snap_distance: Length,
        keys: Keys,
    ) -> bool {
        if matches!(self.gesture, Gesture::Resizing { .. }) {
            return self.resize_to(doc, at, snap_distance, keys);
        }
        if matches!(self.gesture, Gesture::Rotating(_)) {
            return self.rotate_to(doc, at, keys);
        }
        // Near a frame counts as over it (easier to drop into): the snap distance.
        let margin = snap_distance.to_pt();
        if let Gesture::Reordering(r) = &mut self.gesture {
            r.update_near(doc, page, at, margin);
            if r.from_frame() || r.has_slot() {
                return true;
            }
            // An object from the page (or a group) is back over empty space: an
            // ordinary move again, with snapping.
            if let Gesture::Reordering(r) = std::mem::replace(&mut self.gesture, Gesture::Idle) {
                let start = r.start_point();
                r.cancel(doc);
                if let Some(b) = hit::bounds_of_all(self.selected(doc).into_iter()) {
                    self.gesture = Gesture::Moving {
                        start,
                        start_bounds: b,
                        targets: self.targets(doc, page),
                        moved: (Length::default(), Length::default()),
                        guides: Vec::new(),
                        gaps: Vec::new(),
                        slant: None,
                        points: turned_points(&self.selected(doc)),
                        copy: None,
                    };
                }
            }
        }
        // Moving one object over an auto layout frame (not its own): it floats
        // into the frame instead, and the frame makes room for it.
        if let (Gesture::Moving { start, moved, copy: None, .. }, [id]) = (&self.gesture, self.selection.ids.as_slice()) {
            let (start, moved, id) = (*start, *moved, *id);
            let objects = doc.pages.get(page).map_or(&[][..], |p| &p.objects);
            let target = crate::reorder::frame_near_at(objects, at, margin);
            let own = target.is_some_and(|f| {
                f == id || doc.find_object(id).is_some_and(|o| {
                    let mut inside = false;
                    document::model::for_each_object(o.children(), &mut |c| inside |= c.id == f);
                    inside
                })
            });
            if target.is_some() && !own && !keys.ctrl {
                let back = Command::Move { ids: vec![id], dx: -moved.0, dy: -moved.1 };
                let _ = back.apply(doc);
                if let Some(mut r) = crate::reorder::Reorder::start(doc, id, start) {
                    r.update_near(doc, page, at, margin);
                    self.gesture = Gesture::Reordering(Box::new(r));
                    return true;
                }
            }
        }
        let free = keys.ctrl;
        if let Gesture::Pressed {
            at: start,
            on_selected_object,
            shift,
            ref before,
            ..
        } = self.gesture
        {
            if (at.0 - start.0).hypot(at.1 - start.1) < threshold {
                return false;
            }
            // Alt+drag (Figma): copies right above the originals are moved;
            // the originals stay. (Not for items of auto layout frames.)
            let mut copy = None;
            let in_frame = matches!(self.selection.ids.as_slice(), [id] if crate::reorder::layout_parent(doc, *id).is_some());
            if keys.alt && on_selected_object && !in_frame {
                if let Some((command, copies)) = crate::clipboard::duplicate(doc, &self.selection.ids, (Length::default(), Length::default())) {
                    if let Ok(undo) = command.apply(doc) {
                        copy = Some(Box::new((undo, std::mem::replace(&mut self.selection.ids, copies))));
                    }
                }
            }
            let single = match self.selection.ids.as_slice() {
                [id] => Some(*id),
                _ => None,
            };
            let in_layout = single.filter(|id| crate::reorder::layout_parent(doc, *id).is_some());
            self.gesture = if let (true, Some(id)) = (on_selected_object, in_layout) {
                // An item of an auto layout frame: it floats, the others make room.
                match crate::reorder::Reorder::start(doc, id, start) {
                    Some(r) => Gesture::Reordering(Box::new(r)),
                    None => Gesture::Idle,
                }
            } else if on_selected_object {
                match hit::bounds_of_all(self.selected(doc).into_iter()) {
                    Some(b) => Gesture::Moving {
                        start,
                        start_bounds: b,
                        targets: self.targets(doc, page),
                        moved: (Length::from_units(0), Length::from_units(0)),
                        guides: Vec::new(),
                        gaps: Vec::new(),
                        slant: None,
                        points: turned_points(&self.selected(doc)),
                        copy,
                    },
                    None => Gesture::Idle,
                }
            } else {
                Gesture::SelectionBox {
                    start,
                    now: start,
                    shift,
                    before: before.clone(),
                }
            };
        }

        let (reference, snapping, step) = (self.reference, self.snapping, self.step);
        match &mut self.gesture {
            // Just started (above): follow the mouse right away.
            Gesture::Reordering(r) => {
                r.update_near(doc, page, at, snap_distance.to_pt());
                true
            }
            Gesture::Moving {
                start,
                start_bounds: b,
                targets,
                moved,
                guides,
                gaps,
                slant,
                points,
                ..
            } => {
                let (ref_x, ref_y) = reference.of(b);
                let mid = |lo: Length, hi: Length| {
                    Length::from_units((lo.units() + hi.units()).div_euclid(2))
                };
                let (raw_x, raw_y) = (pt(at.0) - pt(start.0), pt(at.1) - pt(start.1));
                // Equal spacing: worked out for the box where the mouse has it.
                let shifted = |dx: Length, dy: Length| Bounds {
                    left: b.left + dx,
                    top: b.top + dy,
                    right: b.right + dx,
                    bottom: b.bottom + dy,
                };
                let zero = Length::default();
                let spaced_x = snap::spacing_positions(&shifted(zero, raw_y), &targets.siblings, true);
                let spaced_y = snap::spacing_positions(&shifted(raw_x, zero), &targets.siblings, false);
                let x = Axis {
                    lines: [b.left, mid(b.left, b.right), b.right],
                    reference: ref_x,
                    targets: &targets.xs,
                    step,
                    low_edges: &spaced_x,
                };
                let y = Axis {
                    lines: [b.top, mid(b.top, b.bottom), b.bottom],
                    reference: ref_y,
                    targets: &targets.ys,
                    step,
                    low_edges: &spaced_y,
                };
                let mut dx = snap::move_along(x, raw_x, free, snapping, snap_distance);
                let mut dy = snap::move_along(y, raw_y, free, snapping, snap_distance);
                // Diagonal guides: the corner, edge middle or center nearest
                // to one moves onto it (along a straight line that already
                // caught it, if one did).
                *slant = None;
                if snapping && !free && !targets.slants.is_empty() {
                    let caught = |d: Length, reference: Length, raw: Length| {
                        d != round_to_step(reference + raw, step) - reference
                    };
                    let (x_caught, y_caught) = (caught(dx, ref_x, raw_x), caught(dy, ref_y, raw_y));
                    let moved_box = shifted(dx, dy);
                    let xs = [moved_box.left, mid(moved_box.left, moved_box.right), moved_box.right];
                    let ys = [moved_box.top, mid(moved_box.top, moved_box.bottom), moved_box.bottom];
                    let box_points: Vec<(Length, Length)> = xs.iter().flat_map(|x| ys.iter().map(move |y| (*x, *y))).collect();
                    let own: Vec<(Length, Length)> = points.iter().map(|(x, y)| (*x + dx, *y + dy)).collect();
                    let best = (if own.is_empty() { box_points } else { own })
                        .into_iter()
                        .filter_map(|p| {
                            let (q, s) = snap::onto_slant(p, x_caught, y_caught, &targets.slants, snap_distance)?;
                            Some(((q.0 - p.0, q.1 - p.1), s))
                        })
                        .min_by_key(|((ax, ay), _)| (ax.units() as i128).pow(2) + (ay.units() as i128).pow(2));
                    if let Some(((ax, ay), s)) = best {
                        dx = dx + ax;
                        dy = dy + ay;
                        *slant = Some(s);
                    }
                }
                let now = Bounds {
                    left: b.left + dx,
                    top: b.top + dy,
                    right: b.right + dx,
                    bottom: b.bottom + dy,
                };
                (*guides, *gaps) = if free || !snapping {
                    (Vec::new(), Vec::new())
                } else {
                    (snap::guides(&now, targets), snap::equal_gaps(&now, &targets.siblings))
                };
                let want = (dx, dy);
                if want == *moved {
                    return false;
                }
                let step = Command::Move {
                    ids: self.selection.ids.clone(),
                    dx: want.0 - moved.0,
                    dy: want.1 - moved.1,
                };
                if step.apply(doc).is_err() {
                    return false;
                }
                *moved = want;
                true
            }
            Gesture::SelectionBox {
                start,
                now,
                shift,
                before,
            } => {
                *now = at;
                let area = Bounds::from_corners((pt(start.0), pt(start.1)), (pt(at.0), pt(at.1)));
                let (shift, before) = (*shift, before.clone());
                let touched: Vec<Id> = self
                    .level(doc, page)
                    .iter()
                    .filter(|o| !o.locked && hit::bounds(o).is_some_and(|b| b.touches(&area)))
                    .map(|o| o.id)
                    .collect();
                let mut ids = if shift { before } else { Vec::new() };
                for id in touched {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                self.selection.ids = ids;
                false
            }
            _ => false,
        }
    }

    /// A handle is being dragged to `at`: resize the selection as one.
    fn resize_to(&mut self, doc: &mut Document, at: (f64, f64), distance: Length, keys: Keys) -> bool {
        let (snapping, step, grid) = (self.snapping, self.step, self.reference);
        let Gesture::Resizing { handle, start, start_bounds: b, originals, targets, changed, guides, gaps, slant, ratio, turned } =
            &mut self.gesture
        else {
            return false;
        };
        // A turned shape: the mouse in its own upright space.
        let at = match turned {
            Some(t) => {
                let p = t.matrix.inverse() * kurbo::Point::new(at.0, at.1);
                (p.x, p.y)
            }
            None => at,
        };
        let (mut mx, mut my) = handle.moves();
        let mut raw = (pt(at.0) - pt(start.0), pt(at.1) - pt(start.1));

        // Ctrl on ONE shape with a picture: CROP (owner, 28 Nov 2026). Only
        // the dragged sides move; the picture stays where it is on the page
        // (past it the shape is empty). Snapping stays on, and the picture's
        // own edges are magnets (red lines), so its whole shape and
        // proportions are easy to get back.
        let picture = match originals.as_slice() {
            // (Not yet for a turned shape.)
            [one] if keys.ctrl && turned.is_none() => crate::images::picture_rect(doc, one).zip(crate::images::shape_box(one)),
            _ => None,
        };
        if let Some((picture, geometry)) = picture {
            let mut lines = targets.clone();
            let span = |a: f64, b: f64| (pt(a.min(b)), pt(a.max(b)));
            let (yf, yt) = span(picture[1], picture[3]);
            let (xf, xt) = span(picture[0], picture[2]);
            for at in [picture[0], picture[2]] {
                lines.xs.push(snap::Line { at: pt(at), from: yf, to: yt });
            }
            for at in [picture[1], picture[3]] {
                lines.ys.push(snap::Line { at: pt(at), from: xf, to: xt });
            }
            // (Cropping moves only the dragged sides, whatever the grid says.)
            let x = EdgeSnap { lines: &lines.xs, distance, free: false, centered: keys.alt, snapping, step };
            let y = EdgeSnap { lines: &lines.ys, distance, free: false, centered: keys.alt, snapping, step };
            // Work on the shape's own box (without its outline): the outline
            // sits on it, so both move by the same amounts.
            let (left, right) = resize_axis(geometry.left, geometry.right, mx, raw.0, &x);
            let (top, bottom) = resize_axis(geometry.top, geometry.bottom, my, raw.1, &y);
            let nb = Bounds { left, top, right, bottom };
            let Some(object) = crate::images::cropped(&originals[0], nb, picture) else { return false };
            let _ = Command::Replace { object: object.clone() }.apply(doc);
            *changed = object != originals[0];
            *slant = None;
            gaps.clear();
            *guides = if snapping { snap::guides(&nb, &lines) } else { Vec::new() };
            return true;
        }

        // What stays where it is, on each axis (0 = the low edge, 1 = the
        // middle, 2 = the high edge): the point chosen in the 3 x 3 grid
        // (owner, 27 Dec 2026). On the dragged side itself: the opposite
        // side. Alt: always the middle.
        let flips = turned.as_ref().map_or((false, false), |t| t.own.flips);
        let grid = grid.mirrored(flips.0, flips.1);
        let stay = |side: i8, chosen: usize| match side {
            _ if keys.alt || chosen == 1 => 1,
            0 => chosen,
            s if s < 0 => 2,
            _ => 0,
        };
        let centered = (stay(mx, grid.column()) == 1, stay(my, grid.row()) == 1);

        // Dragged past the opposite edge (from the middle: past that): the
        // selection flips (owner, 2 Dec 2026). It is mirrored across the
        // edge that stays (or the middle) and resized from there on.
        let mut working = originals.clone();
        let mut bx = *b;
        for horizontal in [true, false] {
            let (lo, hi, side, d, both) =
                if horizontal { (bx.left, bx.right, mx, raw.0, centered.0) } else { (bx.top, bx.bottom, my, raw.1, centered.1) };
            if side == 0 {
                continue;
            }
            let twice_mid = lo.units() + hi.units();
            let dragged = if side < 0 { lo } else { hi };
            let target = dragged + d;
            // The line it is mirrored across, doubled (whole units).
            let twice_axis = if both { twice_mid } else if side < 0 { 2 * hi.units() } else { 2 * lo.units() };
            let crossed = if side < 0 { 2 * target.units() > twice_axis } else { 2 * target.units() < twice_axis };
            if !crossed {
                continue;
            }
            for o in &mut working {
                crate::rotate::mirror(o, horizontal, twice_axis as f64 / 2.0);
            }
            let (nlo, nhi) = (Length::from_units(twice_axis - hi.units()), Length::from_units(twice_axis - lo.units()));
            let now_dragged = if side < 0 { nhi } else { nlo };
            if horizontal {
                (bx.left, bx.right) = (nlo, nhi);
                mx = -mx;
                raw.0 = target - now_dragged;
            } else {
                (bx.top, bx.bottom) = (nlo, nhi);
                my = -my;
                raw.1 = target - now_dragged;
            }
        }
        let b = &bx;
        let (stay_x, stay_y) = (stay(mx, grid.column()), stay(my, grid.row()));

        // A turned shape: free edges, snapped in page space (below), else
        // its own SIZE in whole steps (its edges lie across the page's lines).
        let free = turned.is_some() || keys.ctrl;
        // Upright: also where a gap to a neighbour becomes equal to another.
        let (mut xs, mut ys) = (std::borrow::Cow::Borrowed(&targets.xs), std::borrow::Cow::Borrowed(&targets.ys));
        if !free && snapping && !targets.siblings.is_empty() {
            let rough = |lines, centered| EdgeSnap { lines, distance, free: true, centered, snapping, step };
            let (left, right) = resize_axis(b.left, b.right, mx, raw.0, &rough(&targets.xs, centered.0));
            let (top, bottom) = resize_axis(b.top, b.bottom, my, raw.1, &rough(&targets.ys, centered.1));
            let m = Bounds { left, top, right, bottom };
            let line = |at: Length| snap::Line { at, from: at, to: at };
            if mx != 0 {
                xs.to_mut().extend(snap::spacing_edges(&m, &targets.siblings, true, mx > 0, !centered.0).into_iter().map(line));
            }
            if my != 0 {
                ys.to_mut().extend(snap::spacing_edges(&m, &targets.siblings, false, my > 0, !centered.1).into_iter().map(line));
            }
        }
        let x = EdgeSnap { lines: &xs, distance, free, centered: centered.0, snapping, step };
        let y = EdgeSnap { lines: &ys, distance, free, centered: centered.1, snapping, step };
        let (mut left, mut right) = resize_axis(b.left, b.right, mx, raw.0, &x);
        let (mut top, mut bottom) = resize_axis(b.top, b.bottom, my, raw.1, &y);
        let mut turned_guides = Vec::new();
        *slant = None;
        let snapped = match turned.as_ref() {
            Some(t) if snapping && !keys.ctrl => {
                let mut edges = (left, right, top, bottom);
                let hit = turned_snap(t.matrix, &mut edges, (mx, my), centered, targets, distance);
                (left, right, top, bottom) = edges;
                hit.map(|(g, s)| {
                    turned_guides = g;
                    *slant = s;
                })
                .is_some()
            }
            _ => false,
        };
        if turned.is_some() && !keys.ctrl && !snapped {
            let whole = |lo: &mut Length, hi: &mut Length, side: i8, both: bool| {
                if side == 0 {
                    return;
                }
                let size = round_to_step(*hi - *lo, step).max(Length::from_mm(MIN_SIZE_MM));
                if both {
                    let twice = lo.units() + hi.units();
                    *lo = Length::from_units((twice - size.units()).div_euclid(2));
                    *hi = Length::from_units((twice + size.units()).div_euclid(2));
                } else if side < 0 {
                    *lo = *hi - size;
                } else {
                    *hi = *lo + size;
                }
            };
            whole(&mut left, &mut right, mx, centered.0);
            whole(&mut top, &mut bottom, my, centered.1);
        }

        // Diagonal guides win over the whole-step rounding too: a dragged
        // corner moves onto one nearby; a dragged edge slides along its own
        // direction to where its middle meets one. Not with Ctrl, Alt or Shift.
        if turned.is_none() && snapping && !keys.ctrl && !keys.alt && !keys.shift && !targets.slants.is_empty() {
            let mid = |a: Length, b: Length| Length::from_units((a.units() + b.units()).div_euclid(2));
            let hx = match mx { -1 => left, 1 => right, _ => mid(left, right) };
            let hy = match my { -1 => top, 1 => bottom, _ => mid(top, bottom) };
            let on = |v: Length, lines: &[snap::Line]| lines.iter().any(|l| l.at == v);
            // An axis that does not move, or is caught by a straight line, stays.
            let x_fixed = mx == 0 || on(hx, &xs);
            let y_fixed = my == 0 || on(hy, &ys);
            if let Some(((nx, ny), s)) = snap::onto_slant((hx, hy), x_fixed, y_fixed, &targets.slants, distance) {
                let (mut l, mut r, mut t, mut bt) = (left, right, top, bottom);
                // (From the middle: the other edge goes the opposite way.)
                let opposite = |lo: Length, hi: Length, to: Length| lo + hi - to;
                match mx {
                    0 => {}
                    s => {
                        let other = if centered.0 { opposite(l, r, nx) } else if s < 0 { r } else { l };
                        (l, r) = if s < 0 { (nx, other) } else { (other, nx) };
                    }
                }
                match my {
                    0 => {}
                    s => {
                        let other = if centered.1 { opposite(t, bt, ny) } else if s < 0 { bt } else { t };
                        (t, bt) = if s < 0 { (ny, other) } else { (other, ny) };
                    }
                }
                let min = Length::from_mm(0.1);
                if r - l >= min && bt - t >= min {
                    (left, right, top, bottom) = (l, r, t, bt);
                    *slant = Some(s);
                }
            }
        }

        // ONE shape with a picture: its box is pulled to the picture's own
        // proportions when close (owner, 28 Nov 2026), so the whole picture
        // fits again; the app shows a red diagonal. Not with Shift (the
        // proportion is kept anyway), Alt or snapping off.
        *ratio = false;
        let picture = match working.as_slice() {
            [one] if snapping && !keys.shift && !keys.alt => crate::images::pixel_size(doc, one).zip(crate::images::shape_box(one)),
            _ => None,
        };
        if let Some(((pw, ph), g)) = picture.filter(|((w, h), _)| *w > 0 && *h > 0) {
            let r = pw as f64 / ph as f64;
            // The outline's part of the box (the picture fills the inside).
            let (ox, oy) = (b.width() - g.width(), b.height() - g.height());
            let (gw, gh) = ((right - left - ox).units() as f64, (bottom - top - oy).units() as f64);
            let near = |a: f64, b: f64| (a - b).abs() <= distance.units() as f64;
            let set_w = |w: f64, left: &mut Length, right: &mut Length| {
                (*left, *right) = sized(*left, *right, stay_x, Length::from_units(w.round() as i64) + ox);
            };
            let set_h = |h: f64, top: &mut Length, bottom: &mut Length| {
                (*top, *bottom) = sized(*top, *bottom, stay_y, Length::from_units(h.round() as i64) + oy);
            };
            let (dw, dh) = ((gh * r - gw).abs(), (gw / r - gh).abs());
            if mx != 0 && (my == 0 || dw <= dh) && near(gh * r, gw) {
                set_w(gh * r, &mut left, &mut right);
                *ratio = true;
            } else if my != 0 && near(gw / r, gh) {
                set_h(gw / r, &mut top, &mut bottom);
                *ratio = true;
            }
        }

        // Shift: keep the proportion. A corner follows whichever side the mouse
        // is further out on (the larger of the two sizes, like Figma), so the
        // box never jumps; an edge handle stretches the other side too, away
        // from the point that stays.
        if keys.shift && b.width().units() > 0 && b.height().units() > 0 {
            let fx = (right - left).units() as f64 / b.width().units() as f64;
            let fy = (bottom - top).units() as f64 / b.height().units() as f64;
            let f = match (mx, my) {
                (0, _) => fy,
                (_, 0) => fx,
                _ => fx.max(fy),
            };
            let fit = |lo: Length, hi: Length, stays: usize, size: f64| sized(lo, hi, stays, Length::from_units(size.round() as i64));
            (left, right) = fit(b.left, b.right, stay_x, b.width().units() as f64 * f);
            (top, bottom) = fit(b.top, b.bottom, stay_y, b.height().units() as f64 * f);
        }

        // Resize the original objects to the new box, exactly.
        let reference = |lo_moved: bool, hi_moved: bool, h: bool| match (lo_moved, hi_moved) {
            (true, true) => RefPoint::Center,
            (true, false) => if h { RefPoint::Right } else { RefPoint::Bottom },
            _ => if h { RefPoint::Left } else { RefPoint::Top },
        };
        let mut objects = working.clone();
        let (w, h) = (right - left, bottom - top);
        if w != b.width() {
            let r = reference(left != b.left, right != b.right, true);
            if let Ok(o) = crate::props::resized(&objects, r, true, w) {
                objects = o;
            }
        }
        if h != b.height() {
            let r = reference(top != b.top, bottom != b.bottom, false);
            if let Ok(o) = crate::props::resized(&objects, r, false, h) {
                objects = o;
            }
        }
        // Put the point that stays exactly where it was.
        if let Some(now) = hit::bounds_of_all(objects.iter()) {
            let dx = snap::pick(stay_x, left, right) - snap::pick(stay_x, now.left, now.right);
            let dy = snap::pick(stay_y, top, bottom) - snap::pick(stay_y, now.top, now.bottom);
            if dx.units() != 0 || dy.units() != 0 {
                for o in &mut objects {
                    crate::props::translate_object(o, dx, dy);
                }
            }
        }
        // A turned shape: turned again, with its fixed side (or middle)
        // put back where it was on the page.
        if let Some(t) = turned {
            let side = |lo_moved: bool, hi_moved: bool| match (lo_moved, hi_moved) {
                (true, true) => 1,
                (true, false) => 2,
                _ => 0,
            };
            let col = side(left != b.left, right != b.right);
            let row = side(top != b.top, bottom != b.bottom);
            let fixed = RefPoint::ALL[row * 3 + col];
            let old_local = fixed.of(b);
            let old = t.matrix * kurbo::Point::new(old_local.0.to_pt(), old_local.1.to_pt());
            for o in &mut objects {
                // Flipped past an edge in its own space: a shape's flip joins
                // its own turn, and the fixed point seen on the mirrored
                // shape is the OTHER side of its own (unflipped) geometry.
                let local = document::turn::turn_of(&o.kind);
                let Some(nb) = crate::rotate::own_outer(o) else { continue };
                let new_local = fixed.mirrored(local.flip_x, local.flip_y).of(&nb);
                let m = crate::rotate::in_points(crate::rotate::placed(&t.own, o));
                let now = m * kurbo::Point::new(new_local.0.to_pt(), new_local.1.to_pt());
                *o = crate::rotate::back(&t.own, o.clone());
                crate::props::translate_object(o, pt(old.x - now.x), pt(old.y - now.y));
            }
            for object in &objects {
                let _ = Command::Replace { object: object.clone() }.apply(doc);
            }
            *changed = objects[..] != [t.real.clone()];
            *guides = turned_guides;
            gaps.clear();
            return true;
        }
        for object in &objects {
            let _ = Command::Replace { object: object.clone() }.apply(doc);
        }
        // An auto layout frame whose height follows its contents (or width):
        // the point that stays does so there too.
        let mut now = hit::bounds_of_all(objects.iter());
        if let [Object { id, kind: document::model::ObjectKind::Frame(document::model::Frame { layout: Some(_), .. }), .. }] = objects[..] {
            let placed = doc.find_object(id).and_then(hit::bounds).filter(|_| crate::reorder::layout_parent(doc, id).is_none());
            if let Some(nb) = placed {
                let dx = snap::pick(stay_x, left, right) - snap::pick(stay_x, nb.left, nb.right);
                let dy = snap::pick(stay_y, top, bottom) - snap::pick(stay_y, nb.top, nb.bottom);
                if dx.units() != 0 || dy.units() != 0 {
                    let _ = Command::Move { ids: vec![id], dx, dy }.apply(doc);
                }
                now = doc.find_object(id).and_then(hit::bounds);
            }
        }
        *changed = objects != *originals;
        (*guides, *gaps) = match now {
            Some(nb) if !keys.ctrl && snapping => (snap::guides(&nb, targets), snap::equal_gaps(&nb, &targets.siblings)),
            _ => (Vec::new(), Vec::new()),
        };
        true
    }

    /// A handle drag pulled the shape to its picture's own proportions.
    pub fn ratio_snapped(&self) -> bool {
        matches!(self.gesture, Gesture::Resizing { ratio: true, .. })
    }

    /// The button was released. A move or resize becomes one undo step.
    /// Returns true if the document changed (and must be saved).
    pub fn release(&mut self, history: &mut History) -> bool {
        let gesture = std::mem::replace(&mut self.gesture, Gesture::Idle);
        match gesture {
            // Alt+drag: the copies and their move are one undo step.
            Gesture::Moving { moved, copy: Some(copy), .. } => {
                let (remove, _) = *copy;
                self.last_move = Some(moved);
                self.duplicated = Some((self.selection.ids.clone(), moved.0, moved.1));
                history.record_done(Command::Batch(vec![
                    Command::Move { ids: self.selection.ids.clone(), dx: -moved.0, dy: -moved.1 },
                    remove,
                ]));
                true
            }
            Gesture::Moving { moved, .. } if moved != (Length::from_units(0), Length::from_units(0)) => {
                self.last_move = Some(moved);
                history.record_done(Command::Move {
                    ids: self.selection.ids.clone(),
                    dx: -moved.0,
                    dy: -moved.1,
                });
                true
            }
            Gesture::Resizing { originals, changed: true, turned, .. } => {
                self.last_move = None;
                let originals = match turned {
                    Some(t) => vec![t.real],
                    None => originals,
                };
                history.record_done(Command::Batch(
                    originals.into_iter().map(|object| Command::Replace { object }).collect(),
                ));
                true
            }
            Gesture::Rotating(r) if r.changed => {
                self.last_move = None;
                if r.originals.len() > 1 {
                    // (The gesture is over, so this is the angle kept so far.)
                    let now = self.whole_angle();
                    self.set_whole_angle(now + (r.angle * 1000.0).round() as i64);
                }
                history.record_done(Command::Batch(r.originals.into_iter().map(|object| Command::Replace { object }).collect()));
                true
            }
            // A click on an object inside the selected frame: go in.
            Gesture::Pressed { enter: Some((item, frame)), .. } => {
                self.selection.scope = Some(frame);
                self.selection.ids = vec![item];
                false
            }
            _ => false,
        }
    }

    /// Esc: stop a drag and put everything back. Without a drag: leave the
    /// entered group (selecting it), or else clear the selection. Returns true if
    /// the document changed.
    pub fn escape(&mut self, doc: &mut Document) -> bool {
        match std::mem::replace(&mut self.gesture, Gesture::Idle) {
            Gesture::Reordering(r) => {
                r.cancel(doc);
                true
            }
            Gesture::Rotating(r) => {
                for object in r.originals {
                    let _ = Command::Replace { object }.apply(doc);
                }
                r.changed
            }
            Gesture::Resizing { originals, changed, turned, .. } => {
                let originals = match turned {
                    Some(t) => vec![t.real],
                    None => originals,
                };
                for object in originals {
                    let _ = Command::Replace { object }.apply(doc);
                }
                changed
            }
            Gesture::Moving { moved, copy, .. } => {
                let back = Command::Move {
                    ids: self.selection.ids.clone(),
                    dx: -moved.0,
                    dy: -moved.1,
                };
                let moved_back = back.apply(doc).is_ok() && moved != (Length::from_units(0), Length::from_units(0));
                match copy {
                    // Alt+drag: the copies go away, the originals are selected again.
                    Some(copy) => {
                        let (remove, originals) = *copy;
                        let _ = remove.apply(doc);
                        self.selection.ids = originals;
                        true
                    }
                    None => moved_back,
                }
            }
            Gesture::SelectionBox { before, .. } => {
                self.selection.ids = before;
                false
            }
            Gesture::Pressed { .. } | Gesture::Idle => {
                // Inside a group: step out and select the group itself.
                self.selection.ids = self.selection.scope.take().into_iter().collect();
                false
            }
        }
    }

    /// The handle being dragged, while resizing.
    pub fn resize_handle(&self) -> Option<Handle> {
        match &self.gesture {
            Gesture::Resizing { handle, .. } => Some(*handle),
            _ => None,
        }
    }

    /// Is a move in progress (the document differs from the last undo step)?
    pub fn is_moving(&self) -> bool {
        matches!(
            self.gesture,
            Gesture::Moving { .. } | Gesture::Resizing { .. } | Gesture::Reordering(_) | Gesture::Rotating(_)
        )
    }

    /// While an item of an auto layout frame is dragged: the item where it
    /// floats, and the box where it would land (if over a frame).
    pub fn reordering(&self, doc: &Document) -> Option<(Object, Option<Bounds>)> {
        match &self.gesture {
            Gesture::Reordering(r) => Some((r.floating(), r.slot_box(doc))),
            _ => None,
        }
    }

    /// The button was released, with the document at hand: finishes dragging
    /// an item of an auto layout frame; otherwise like `release`.
    pub fn release_in(&mut self, doc: &mut Document, history: &mut History) -> bool {
        if matches!(self.gesture, Gesture::Reordering(_)) {
            let Gesture::Reordering(r) = std::mem::replace(&mut self.gesture, Gesture::Idle) else {
                return false;
            };
            self.last_move = None;
            return r.finish(doc, history, self.step);
        }
        let changed = self.release(history);
        if changed {
            // (Pages for a text whose frame got smaller, ...)
            history.settle(doc);
        }
        changed
    }

    /// If the point is inside the blue box around the selection (widened by
    /// `tol`): one of the selected objects, standing for the whole selection.
    fn selection_box_at(&self, doc: &Document, at: (f64, f64), tol: f64) -> Option<Id> {
        if self.locked(doc) {
            return None;
        }
        let (b, _) = self.selection_bounds(doc)?;
        let inside = at.0 >= b.left.to_pt() - tol
            && at.0 <= b.right.to_pt() + tol
            && at.1 >= b.top.to_pt() - tol
            && at.1 <= b.bottom.to_pt() + tol;
        inside.then(|| self.selection.ids.first().copied()).flatten()
    }

    /// What a click at the point would select (for the hover highlight), unless
    /// a drag is going on or it is already selected.
    pub fn hover(&self, doc: &Document, page: usize, at: (f64, f64), tol: f64) -> Option<Id> {
        if !matches!(self.gesture, Gesture::Idle) {
            return None;
        }
        let object = hit::top_most(self.level(doc, page), at.0, at.1, tol).or_else(|| {
            // Outside the entered group, a click would leave it.
            self.selection.scope.and_then(|_| {
                let page_objects = doc.pages.get(page).map_or(&[][..], |p| &p.objects);
                hit::top_most(page_objects, at.0, at.1, tol)
            })
        })?;
        // Over a selected frame, the object a click would go into.
        let id = if self.selection.ids == [object.id] { item_in_frame(object, at, tol).unwrap_or(object.id) } else { object.id };
        (!self.selection.ids.contains(&id)).then_some(id)
    }

    /// Is a selected object locked (or inside a locked group)? Then it
    /// cannot be moved, resized or turned on the page (Step 17a).
    pub fn locked(&self, doc: &Document) -> bool {
        self.selection.ids.iter().any(|id| crate::layers::is_locked(doc, *id))
    }

    /// The diagonal guide the moving selection is snapped onto, if any.
    pub fn slant_guide(&self) -> Option<document::model::Slant> {
        match &self.gesture {
            Gesture::Moving { slant, .. } | Gesture::Resizing { slant, .. } => *slant,
            Gesture::Rotating(r) => r.guide,
            _ => None,
        }
    }

    /// The snap lines to show right now.
    pub fn guides(&self) -> &[Guide] {
        match &self.gesture {
            Gesture::Moving { guides, .. } | Gesture::Resizing { guides, .. } => guides,
            _ => &[],
        }
    }

    /// The equal gaps to show right now.
    pub fn equal_gaps(&self) -> &[EqualGap] {
        match &self.gesture {
            Gesture::Moving { gaps, .. } | Gesture::Resizing { gaps, .. } => gaps,
            _ => &[],
        }
    }

    /// Where the selection's reference point is.
    pub fn reference_position(&self, doc: &Document) -> Option<(Length, Length)> {
        self.selection_bounds(doc)
            .map(|(b, _)| self.reference.of(&b))
    }

    /// The selection box being drawn, as two corners in points.
    pub fn selection_box(&self) -> Option<((f64, f64), (f64, f64))> {
        match self.gesture {
            Gesture::SelectionBox { start, now, .. } => Some((start, now)),
            _ => None,
        }
    }

    /// Double-click: enter the group under the point and select what was
    /// clicked inside it.
    pub fn double_click(&mut self, doc: &Document, page: usize, at: (f64, f64), tol: f64) {
        self.gesture = Gesture::Idle;
        let Some(id) = self.pick(doc, page, at, tol) else {
            return;
        };
        let Some(object) = doc.find_object(id) else {
            return;
        };
        if object.children().is_empty() {
            self.selection.ids = vec![id];
            return;
        }
        self.selection.scope = Some(id);
        self.selection.ids = hit::top_most(object.children(), at.0, at.1, tol)
            .map(|o| vec![o.id])
            .unwrap_or_default();
    }

    pub fn selected<'a>(&self, doc: &'a Document) -> Vec<&'a Object> {
        self.selection
            .ids
            .iter()
            .filter_map(|id| doc.find_object(*id))
            .collect()
    }

    /// The box around the selection, and how many objects it holds.
    pub fn selection_bounds(&self, doc: &Document) -> Option<(Bounds, usize)> {
        let selected = self.selected(doc);
        let count = selected.len();
        hit::bounds_of_all(selected.into_iter()).map(|b| (b, count))
    }

    /// Arrow keys: move the selection by an exact distance, as one undo step.
    pub fn nudge(&mut self, doc: &mut Document, history: &mut History, dx: Length, dy: Length) -> bool {
        if self.selection.ids.is_empty() || self.is_moving() || self.locked(doc) {
            return false;
        }
        let command = Command::Move {
            ids: self.selection.ids.clone(),
            dx,
            dy,
        };
        let done = history.execute(doc, command).is_ok();
        if done {
            self.last_move = Some((dx, dy));
        }
        done
    }

    /// Delete key: remove the selected objects, as one undo step.
    pub fn delete(&mut self, doc: &mut Document, history: &mut History) -> bool {
        if self.selection.ids.is_empty() || self.is_moving() {
            return false;
        }
        // An object inside another selected one goes with it.
        let inside_other = |id: Id| {
            self.selection.ids.iter().any(|other| {
                let mut found = false;
                if let Some(o) = doc.find_object(*other) {
                    document::model::for_each_object(o.children(), &mut |c| found |= c.id == id);
                }
                found
            })
        };
        let command = Command::Batch(
            self.selection
                .ids
                .iter()
                .filter(|id| !inside_other(**id))
                .map(|id| Command::Delete { id: *id })
                .collect(),
        );
        let done = history.execute(doc, command).is_ok();
        if done {
            self.selection.ids.clear();
        }
        done
    }

    /// After undo or redo: forget selected objects that no longer exist.
    pub fn forget_missing(&mut self, doc: &Document) {
        self.selection.ids.retain(|id| doc.find_object(*id).is_some());
        if let Some(scope) = self.selection.scope {
            if doc.find_object(scope).is_none() {
                self.selection.scope = None;
                self.selection.ids.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> f64 {
        Length::from_mm(v).to_pt()
    }

    fn p(x: f64, y: f64) -> (f64, f64) {
        (mm(x), mm(y))
    }

    const TOL: f64 = 1.0;
    const THRESHOLD: f64 = 1.0;
    const SNAP: Length = Length::from_units(360_000); // 1 mm

    /// Sample page: [rect, group(ellipse, triangle), curve].
    fn setup() -> (Document, Vec<Id>, SelectTool, History) {
        let doc = Document::sample();
        let o = &doc.pages[0].objects;
        let ids = vec![o[0].id, o[1].id, o[1].children()[0].id, o[1].children()[1].id, o[2].id];
        (doc, ids, SelectTool::new(), History::new())
    }

    fn click(tool: &mut SelectTool, doc: &mut Document, h: &mut History, at: (f64, f64), shift: bool) {
        tool.press(doc, 0, at, TOL, shift, false);
        tool.release(h);
    }

    fn rect_x(doc: &Document, id: Id) -> Length {
        hit::bounds(doc.find_object(id).unwrap()).unwrap().left
    }

    #[test]
    fn click_selects_and_clicking_empty_space_clears() {
        let (mut doc, ids, mut tool, mut h) = setup();
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        assert_eq!(tool.selection.ids, vec![ids[0]]);
        // A click inside the group selects the whole group.
        click(&mut tool, &mut doc, &mut h, p(70.0, 55.0), false);
        assert_eq!(tool.selection.ids, vec![ids[1]]);
        click(&mut tool, &mut doc, &mut h, p(5.0, 5.0), false);
        assert!(tool.selection.ids.is_empty());
    }

    #[test]
    fn shift_click_adds_and_removes() {
        let (mut doc, ids, mut tool, mut h) = setup();
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        click(&mut tool, &mut doc, &mut h, p(70.0, 55.0), true);
        assert_eq!(tool.selection.ids, vec![ids[0], ids[1]]);
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), true);
        assert_eq!(tool.selection.ids, vec![ids[1]]);
        // Shift+click on empty space keeps the selection.
        click(&mut tool, &mut doc, &mut h, p(5.0, 5.0), true);
        assert_eq!(tool.selection.ids, vec![ids[1]]);
    }

    #[test]
    fn selection_box_selects_what_it_touches() {
        let (mut doc, ids, mut tool, mut h) = setup();
        // From empty space (5,100) to (25,230): touches the curve and the rect.
        tool.press(&doc, 0, p(5.0, 100.0), TOL, false, false);
        tool.drag(&mut doc, 0, p(25.0, 230.0), THRESHOLD, SNAP, false);
        assert_eq!(tool.selection_box().map(|b| b.0), Some(p(5.0, 100.0)));
        let mut got = tool.selection.ids.clone();
        got.sort();
        let mut want = vec![ids[0], ids[4]];
        want.sort();
        assert_eq!(got, want);
        tool.release(&mut h);
        assert!(tool.selection_box().is_none());
    }

    #[test]
    fn dragging_moves_to_whole_millimetres_as_one_undo_step() {
        let (mut doc, ids, mut tool, mut h) = setup();
        tool.snapping = false;
        let start = doc.clone();
        tool.press(&doc, 0, p(70.0, 240.0), TOL, false, false);
        // Several mouse moves; the last one is 12.3 mm right, 4.6 mm down.
        tool.drag(&mut doc, 0, p(72.0, 241.0), THRESHOLD, SNAP, false);
        tool.drag(&mut doc, 0, p(80.0, 243.0), THRESHOLD, SNAP, false);
        assert!(tool.drag(&mut doc, 0, p(82.3, 244.6), THRESHOLD, SNAP, false));
        assert!(tool.release(&mut h));
        // The rect started at x 20 mm: it lands on 32 mm, not 32.3.
        assert_eq!(rect_x(&doc, ids[0]), Length::from_mm(32.0));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, start, "one undo puts it back");
        assert!(!h.can_undo());
    }

    #[test]
    fn alt_drag_moves_a_copy_and_the_original_stays() {
        let (mut doc, ids, mut tool, mut h) = setup();
        tool.snapping = false;
        let start = doc.clone();
        let alt = Keys { alt: true, ..Keys::default() };
        tool.press(&doc, 0, p(70.0, 240.0), TOL, false, false);
        tool.drag_with(&mut doc, 0, p(80.0, 240.0), THRESHOLD, SNAP, alt);
        assert!(tool.drag_with(&mut doc, 0, p(90.0, 250.0), THRESHOLD, SNAP, alt));
        assert!(tool.release(&mut h));
        let copy = tool.selection.ids[0];
        assert_ne!(copy, ids[0], "the copy is selected");
        assert_eq!(rect_x(&doc, ids[0]), Length::from_mm(20.0), "the original stays");
        assert_eq!(rect_x(&doc, copy), Length::from_mm(40.0));
        assert_eq!(tool.duplicated, Some((vec![copy], Length::from_mm(20.0), Length::from_mm(10.0))));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.pages, start.pages, "one undo takes the copy away");
        assert!(!h.can_undo());
        // Esc during an Alt+drag: no copy, the original selected again.
        tool.press(&doc, 0, p(70.0, 240.0), TOL, false, false);
        tool.drag_with(&mut doc, 0, p(90.0, 250.0), THRESHOLD, SNAP, alt);
        assert!(tool.escape(&mut doc));
        assert_eq!(doc.pages, start.pages);
        assert_eq!(tool.selection.ids, vec![ids[0]]);
    }

    #[test]
    fn locked_objects_cannot_be_clicked_boxed_or_moved() {
        let (mut doc, ids, mut tool, mut h) = setup();
        let lock = crate::layers::toggle(&doc, &[ids[0]], crate::layers::Switch::Locked).unwrap();
        h.execute(&mut doc, lock).unwrap();
        // A click on the locked rectangle selects nothing.
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        assert!(tool.selection.ids.is_empty());
        // A selection box over it leaves it out.
        tool.press(&doc, 0, p(5.0, 100.0), TOL, false, false);
        tool.drag(&mut doc, 0, p(25.0, 230.0), THRESHOLD, SNAP, false);
        tool.release(&mut h);
        assert!(!tool.selection.ids.contains(&ids[0]));
        // Picked in the layers list: no handles, no drag, no nudge.
        tool.selection.ids = vec![ids[0]];
        assert!(tool.locked(&doc));
        assert!(tool.handles(&doc).is_empty());
        let before = doc.clone();
        tool.press(&doc, 0, p(70.0, 240.0), TOL, false, false);
        tool.drag(&mut doc, 0, p(90.0, 250.0), THRESHOLD, SNAP, false);
        tool.release(&mut h);
        assert!(!tool.nudge(&mut doc, &mut h, Length::from_mm(1.0), Length::ZERO));
        assert_eq!(doc.pages, before.pages);
        // Unlocked again (one undo step), it is clicked as before.
        let unlock = crate::layers::toggle(&doc, &[ids[0]], crate::layers::Switch::Locked).unwrap();
        h.execute(&mut doc, unlock).unwrap();
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        assert_eq!(tool.selection.ids, vec![ids[0]]);
    }

    #[test]
    fn hiding_toggles_all_together() {
        let (mut doc, ids, _, mut h) = setup();
        let c = crate::layers::toggle(&doc, &[ids[0]], crate::layers::Switch::Hidden).unwrap();
        h.execute(&mut doc, c).unwrap();
        // One hidden, one not: both get hidden; then both shown again.
        let c = crate::layers::toggle(&doc, &[ids[0], ids[4]], crate::layers::Switch::Hidden).unwrap();
        h.execute(&mut doc, c).unwrap();
        assert!(doc.find_object(ids[0]).unwrap().hidden && doc.find_object(ids[4]).unwrap().hidden);
        let c = crate::layers::toggle(&doc, &[ids[0], ids[4]], crate::layers::Switch::Hidden).unwrap();
        h.execute(&mut doc, c).unwrap();
        assert!(!doc.find_object(ids[0]).unwrap().hidden && !doc.find_object(ids[4]).unwrap().hidden);
        // Inside a hidden group counts as hidden.
        let c = crate::layers::toggle(&doc, &[ids[1]], crate::layers::Switch::Hidden).unwrap();
        h.execute(&mut doc, c).unwrap();
        assert!(crate::layers::is_hidden(&doc, ids[2]));
    }

    #[test]
    fn escape_puts_a_drag_back() {
        let (mut doc, _, mut tool, mut h) = setup();
        let start = doc.clone();
        tool.press(&doc, 0, p(70.0, 240.0), TOL, false, false);
        tool.drag(&mut doc, 0, p(90.0, 250.0), THRESHOLD, SNAP, false);
        assert_ne!(doc, start);
        assert!(tool.escape(&mut doc));
        assert_eq!(doc, start);
        assert!(!tool.release(&mut h));
        assert!(!h.can_undo());
    }

    #[test]
    fn a_tiny_wobble_is_still_a_click() {
        let (mut doc, _, mut tool, mut h) = setup();
        let start = doc.clone();
        tool.press(&doc, 0, p(70.0, 240.0), TOL, false, false);
        tool.drag(&mut doc, 0, (mm(70.0) + 0.3, mm(240.0)), THRESHOLD, SNAP, false);
        assert!(!tool.release(&mut h));
        assert_eq!(doc, start);
    }

    #[test]
    fn double_click_enters_a_group_and_click_outside_leaves_it() {
        let (mut doc, ids, mut tool, mut h) = setup();
        tool.double_click(&doc, 0, p(70.0, 55.0), TOL);
        assert_eq!(tool.selection.scope, Some(ids[1]));
        assert_eq!(tool.selection.ids, vec![ids[2]], "the ellipse inside");
        click(&mut tool, &mut doc, &mut h, p(160.0, 70.0), false);
        assert_eq!(tool.selection.ids, vec![ids[3]], "the triangle, still inside");
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        assert_eq!(tool.selection.scope, None);
        assert_eq!(tool.selection.ids, vec![ids[0]], "the rect, outside the group");
    }

    #[test]
    fn arrow_keys_move_exactly() {
        let (mut doc, ids, mut tool, mut h) = setup();
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        for _ in 0..100 {
            tool.nudge(&mut doc, &mut h, Length::from_mm(1.0), Length::from_mm(0.0));
        }
        assert_eq!(rect_x(&doc, ids[0]), Length::from_mm(120.0));
    }

    #[test]
    fn delete_is_one_undo_step() {
        let (mut doc, _, mut tool, mut h) = setup();
        let start = doc.clone();
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        click(&mut tool, &mut doc, &mut h, p(70.0, 55.0), true);
        assert!(tool.delete(&mut doc, &mut h));
        assert_eq!(doc.pages[0].objects.len(), 1);
        assert!(tool.selection.ids.is_empty());
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, start);
    }

    #[test]
    fn rounding_to_whole_millimetres() {
        assert_eq!(round_to_mm(Length::from_mm(32.3)), Length::from_mm(32.0));
        assert_eq!(round_to_mm(Length::from_mm(32.5)), Length::from_mm(33.0));
        assert_eq!(round_to_mm(Length::from_mm(-2.4)), Length::from_mm(-2.0));
        assert_eq!(round_to_mm(Length::from_mm(-2.6)), Length::from_mm(-3.0));
    }

    #[test]
    fn ctrl_click_selects_a_shape_inside_a_group() {
        let (doc, ids, mut tool, _) = setup();
        tool.press(&doc, 0, p(160.0, 70.0), TOL, false, true);
        assert_eq!(tool.selection.ids, vec![ids[3]], "the triangle itself");
        assert_eq!(tool.selection.scope, Some(ids[1]), "now inside its group");
    }

    #[test]
    fn dragging_snaps_to_the_page_center_and_shows_a_line() {
        let (mut doc, ids, mut tool, _) = setup();
        // The rect is 20..120 mm wide (center 70). Move it 34.6 mm right: its
        // center reaches 104.6, 0.4 mm from the page center (105): it snaps.
        tool.press(&doc, 0, p(70.0, 240.0), TOL, false, false);
        tool.drag(&mut doc, 0, p(104.6, 240.0), THRESHOLD, SNAP, false);
        assert_eq!(rect_x(&doc, ids[0]), Length::from_mm(55.0));
        assert!(tool
            .guides()
            .iter()
            .any(|g| g.vertical && g.at == Length::from_mm(105.0)));
    }

    #[test]
    fn ctrl_drag_moves_freely() {
        let (mut doc, ids, mut tool, _) = setup();
        tool.press(&doc, 0, p(70.0, 240.0), TOL, false, false);
        tool.drag(&mut doc, 0, p(73.37, 240.0), THRESHOLD, SNAP, true);
        assert_eq!(rect_x(&doc, ids[0]), Length::from_mm(23.37));
        assert!(tool.guides().is_empty());
    }

    #[test]
    fn rounding_uses_the_reference_point() {
        let (mut doc, ids, mut tool, _) = setup();
        tool.snapping = false;
        tool.reference = RefPoint::Center;
        // The rect's center is at x 70. Moving 3.3 mm puts it at 73.3, rounded to 73.
        tool.press(&doc, 0, p(70.0, 240.0), TOL, false, false);
        tool.drag(&mut doc, 0, p(73.3, 240.0), THRESHOLD, SNAP, false);
        assert_eq!(rect_x(&doc, ids[0]), Length::from_mm(23.0));
        assert_eq!(
            tool.reference_position(&doc).map(|r| r.0),
            Some(Length::from_mm(73.0))
        );
    }

    #[test]
    fn deleting_a_group_and_its_own_shape_together_works() {
        let (mut doc, ids, mut tool, mut h) = setup();
        tool.selection.ids = vec![ids[1], ids[2]];
        assert!(tool.delete(&mut doc, &mut h));
        assert!(doc.find_object(ids[1]).is_none());
    }

    #[test]
    fn a_selected_line_can_be_grabbed_anywhere_in_its_box() {
        let (mut doc, ids, mut tool, mut h) = setup();
        // (100, 115) is inside the curve's box but not near the line itself.
        click(&mut tool, &mut doc, &mut h, p(100.0, 115.0), false);
        assert!(tool.selection.ids.is_empty(), "not selected by its box");
        click(&mut tool, &mut doc, &mut h, p(20.0, 120.0), false);
        assert_eq!(tool.selection.ids, vec![ids[4]], "selected at the line");
        tool.press(&doc, 0, p(100.0, 115.0), TOL, false, false);
        tool.drag(&mut doc, 0, p(110.0, 115.0), THRESHOLD, SNAP, true);
        assert!(tool.release(&mut h), "dragged by its box");
    }

    #[test]
    fn hover_shows_what_a_click_would_select() {
        let (mut doc, ids, mut tool, mut h) = setup();
        assert_eq!(tool.hover(&doc, 0, p(70.0, 240.0), TOL), Some(ids[0]));
        assert_eq!(tool.hover(&doc, 0, p(70.0, 55.0), TOL), Some(ids[1]), "the whole group");
        assert_eq!(tool.hover(&doc, 0, p(5.0, 5.0), TOL), None);
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        assert_eq!(tool.hover(&doc, 0, p(70.0, 240.0), TOL), None, "already selected");
    }

    #[test]
    fn a_selected_group_can_be_dragged_from_anywhere_in_its_box() {
        let (mut doc, ids, mut tool, mut h) = setup();
        click(&mut tool, &mut doc, &mut h, p(70.0, 55.0), false);
        assert_eq!(tool.selection.ids, vec![ids[1]]);
        // (120, 75) is inside the group's box, between the ellipse and the triangle.
        tool.press(&doc, 0, p(120.0, 75.0), TOL, false, false);
        assert_eq!(tool.selection.ids, vec![ids[1]], "still the group");
        tool.drag(&mut doc, 0, p(130.0, 75.0), THRESHOLD, SNAP, true);
        assert!(tool.release(&mut h), "it moved");
    }

    // --- Resizing with handles --------------------------------------------

    fn outer(doc: &Document, id: Id) -> Bounds {
        hit::bounds(doc.find_object(id).unwrap()).unwrap()
    }

    fn resize(tool: &mut SelectTool, doc: &mut Document, from: (f64, f64), to: (f64, f64), keys: Keys) {
        tool.press(doc, 0, from, TOL, false, false);
        tool.drag_with(doc, 0, to, THRESHOLD, SNAP, keys);
    }

    #[test]
    fn handles_sit_on_the_selection_box() {
        let (mut doc, ids, mut tool, mut h) = setup();
        assert!(tool.handles(&doc).is_empty(), "nothing selected");
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        assert_eq!(tool.handles(&doc).len(), 8);
        // The rect is 20..120 x 217..267: its right handle is at (120, 242).
        assert_eq!(tool.handle_at(&doc, p(120.0, 242.0), TOL), Some(Handle::Right));
        assert_eq!(tool.handle_at(&doc, p(20.0, 217.0), TOL), Some(Handle::TopLeft));
        assert_eq!(tool.handle_at(&doc, p(70.0, 240.0), TOL), None);
        // Anywhere along an edge works like its middle handle.
        assert_eq!(tool.handle_at(&doc, p(120.0, 225.0), TOL), Some(Handle::Right));
        assert_eq!(tool.handle_at(&doc, p(40.0, 267.0), TOL), Some(Handle::Bottom));
        let _ = ids;
    }

    #[test]
    fn dragging_a_handle_resizes_to_whole_steps_as_one_undo_step() {
        let (mut doc, ids, mut tool, mut h) = setup();
        tool.snapping = false;
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        let start = doc.clone();
        resize(&mut tool, &mut doc, p(120.0, 242.0), p(150.3, 250.0), Keys::default());
        let b = outer(&doc, ids[0]);
        assert_eq!((b.left, b.width(), b.height()), (Length::from_mm(20.0), Length::from_mm(130.0), Length::from_mm(50.0)));
        assert!(tool.release(&mut h));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, start, "one undo step");
    }

    #[test]
    fn a_turned_shape_is_resized_along_its_own_sides() {
        let (mut doc, ids, mut tool, mut h) = setup();
        // The rectangle (20,217 100 x 50 mm) turned a quarter: it stands
        // upright round its middle (70, 242): 45..95 wide, 192..292 tall.
        if let Some(document::model::ObjectKind::Rect(b)) = doc.find_object_mut(ids[0]).map(|o| &mut o.kind) {
            b.turn = document::turn::Turn { angle: 90 * document::turn::DEGREE, ..Default::default() };
        }
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        let start = doc.clone();
        // Its own right edge is now at the top: dragging it up makes it longer.
        resize(&mut tool, &mut doc, p(70.0, 192.0), p(70.0, 161.7), Keys::default());
        let o = doc.find_object(ids[0]).unwrap();
        assert_eq!(crate::rotate::own_size(o), Some((Length::from_mm(130.0), Length::from_mm(50.0))), "whole millimetres");
        let b = outer(&doc, ids[0]);
        assert_eq!((b.left, b.top, b.bottom), (Length::from_mm(45.0), Length::from_mm(162.0), Length::from_mm(292.0)), "the other end stays");
        assert!(tool.release(&mut h));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, start, "one undo step");
    }

    /// Press just outside the rectangle's top-right corner and drag round
    /// its top-left corner (the reference point) to `degrees` above the start.
    fn turn_by(tool: &mut SelectTool, doc: &mut Document, degrees: f64, keys: Keys) {
        let px = 1.0; // one point per window pixel
        assert!(tool.press_rotate(doc, 0, p(123.0, 214.0), px), "in the rotate zone");
        let start = (103.0f64).atan2(3.0).to_degrees(); // the press, seen from (20, 217)
        let a = (90.0 - start + degrees).to_radians();
        let r = 102.0;
        tool.drag_with(doc, 0, p(20.0 + r * a.cos(), 217.0 - r * a.sin()), THRESHOLD, SNAP, keys);
    }

    #[test]
    fn dragging_outside_a_corner_turns_in_whole_degrees_round_the_reference_point() {
        let (mut doc, ids, mut tool, mut h) = setup();
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        assert!(tool.rotate_zone_at(&doc, p(70.0, 240.0), 1.0).is_none(), "inside: no");
        let start = doc.clone();
        turn_by(&mut tool, &mut doc, 30.4, Keys::default());
        let o = doc.find_object(ids[0]).unwrap();
        assert_eq!(document::turn::turn_of(&o.kind).angle, 30_000);
        assert_eq!(crate::rotate::anchor(o, RefPoint::TopLeft), Some((Length::from_mm(20.0), Length::from_mm(217.0))));
        assert_eq!(tool.rotating(), Some(30.0));
        assert!(tool.release(&mut h));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, start, "one undo step");
        // Shift: 15 degree steps.
        turn_by(&mut tool, &mut doc, 37.0, Keys { shift: true, ..Keys::default() });
        assert_eq!(document::turn::turn_of(&doc.find_object(ids[0]).unwrap().kind).angle, 30_000);
        assert!(tool.escape(&mut doc));
        assert_eq!(doc, start);
        // Ctrl: tenths of a degree.
        turn_by(&mut tool, &mut doc, 30.44, Keys { ctrl: true, ..Keys::default() });
        assert_eq!(document::turn::turn_of(&doc.find_object(ids[0]).unwrap().kind).angle, 30_400);
        tool.escape(&mut doc);
        // Turned a quarter, its own side handles point up and down.
        if let Some(document::model::ObjectKind::Rect(b)) = doc.find_object_mut(ids[0]).map(|o| &mut o.kind) {
            b.turn = document::turn::Turn { angle: 90 * document::turn::DEGREE, ..Default::default() };
        }
        assert_eq!(tool.handle_cursor(&doc, Handle::Right), "ns-resize");
        assert_eq!(tool.handle_cursor(&doc, Handle::Top), "ew-resize");
        assert_eq!(tool.handle_angle(&doc), 90.0);
    }

    #[test]
    fn turning_is_pulled_to_a_diagonal_guides_angle() {
        let (mut doc, ids, mut tool, mut h) = setup();
        doc.pages[0].guides.push(document::model::Guide::at_angle(Length::from_mm(100.0), Length::from_mm(100.0), 33.5, false));
        tool.aids.guides = true;
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        turn_by(&mut tool, &mut doc, 32.2, Keys::default());
        assert_eq!(document::turn::turn_of(&doc.find_object(ids[0]).unwrap().kind).angle, 33_500);
        assert!(tool.slant_guide().is_some(), "the guide shows red");
        tool.escape(&mut doc);
        // Square to it (123.5) works too; far from it: whole degrees.
        turn_by(&mut tool, &mut doc, 122.0, Keys::default());
        assert_eq!(document::turn::turn_of(&doc.find_object(ids[0]).unwrap().kind).angle, 123_500);
        tool.escape(&mut doc);
        turn_by(&mut tool, &mut doc, 40.0, Keys::default());
        assert_eq!(document::turn::turn_of(&doc.find_object(ids[0]).unwrap().kind).angle, 40_000);
    }

    #[test]
    fn a_turned_shapes_dragged_edge_snaps_to_a_guide() {
        let (mut doc, ids, mut tool, mut h) = setup();
        if let Some(document::model::ObjectKind::Rect(b)) = doc.find_object_mut(ids[0]).map(|o| &mut o.kind) {
            b.turn = document::turn::Turn { angle: 90 * document::turn::DEGREE, ..Default::default() };
        }
        doc.pages[0].guides.push(document::model::Guide::straight(false, Length::from_mm(170.25)));
        tool.aids.guides = true;
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        // Its own right edge is at the top (192 mm): dragged near the guide.
        resize(&mut tool, &mut doc, p(70.0, 192.0), p(70.0, 170.6), Keys::default());
        let b = outer(&doc, ids[0]);
        assert_eq!((b.top, b.bottom), (Length::from_mm(170.25), Length::from_mm(292.0)), "on the guide, the other end stays");
        assert!(!tool.guides().is_empty(), "a red line shows the snap");
    }

    #[test]
    fn a_turned_shape_lands_flat_on_a_guide_at_its_angle() {
        let (mut doc, ids, mut tool, mut h) = setup();
        if let Some(document::model::ObjectKind::Rect(b)) = doc.find_object_mut(ids[0]).map(|o| &mut o.kind) {
            b.turn = document::turn::Turn { angle: 30 * document::turn::DEGREE, ..Default::default() };
        }
        let guide = document::model::Guide::at_angle(Length::from_mm(60.0), Length::from_mm(150.0), 30.0, false);
        doc.pages[0].guides.push(guide);
        tool.aids.guides = true;
        click(&mut tool, &mut doc, &mut h, p(70.0, 242.0), false);
        // Move it close to the guide, a little off.
        let o = doc.find_object(ids[0]).unwrap().clone();
        let corners = document::turn::turned_corners(&o.kind, &crate::rotate::own_outer(&o).unwrap());
        let slant = guide.slant.unwrap();
        let dist = |c: (f64, f64)| document::aids::slant_distance(&slant, (Length::from_units(c.0 as i64).to_pt(), Length::from_units(c.1 as i64).to_pt()));
        // Its top edge (corners 0 and 1) is parallel to the guide; move it
        // straight up toward the guide until it is about 0.5 mm away.
        let start = p(70.0, 242.0);
        let mut best = None;
        for k in 0..2000 {
            let dy = -(k as f64) * 0.05;
            let moved = corners.map(|(x, y)| (x, y + Length::from_mm(dy).units() as f64));
            let d = dist(moved[0]);
            if d < Length::from_mm(0.5).to_pt() {
                best = Some(dy);
                break;
            }
        }
        let dy = best.expect("the guide is reachable by moving up");
        tool.press(&doc, 0, start, TOL, false, false);
        tool.drag_with(&mut doc, 0, (start.0, start.1 + Length::from_mm(dy).to_pt()), THRESHOLD, SNAP, Keys::default());
        let o = doc.find_object(ids[0]).unwrap();
        let c = document::turn::turned_corners(&o.kind, &crate::rotate::own_outer(o).unwrap());
        assert!(dist(c[0]) < 0.001 && dist(c[1]) < 0.001, "the whole edge lies on the guide: {} {}", dist(c[0]), dist(c[1]));
        assert!(tool.slant_guide().is_some());
    }

    #[test]
    fn a_picture_shape_snaps_to_the_pictures_own_proportions() {
        use document::model::{ImageFill, ImageMode, ObjectKind};
        let (mut doc, ids, mut tool, mut h) = setup();
        // A picture three times as wide as tall.
        let data = document::image::ImageData::Pixels { width: 300, height: 100, look: document::image::Look::plain(1), data: vec![9; 30000], alpha: None };
        let key = doc.add_image(data);
        if let Some(o) = doc.find_object_mut(ids[0]) {
            if let ObjectKind::Rect(r) = &mut o.kind {
                r.style.image = Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None, clear: None });
            }
        }
        let g = crate::images::shape_box(doc.find_object(ids[0]).unwrap()).unwrap();
        let o = hit::bounds(doc.find_object(ids[0]).unwrap()).unwrap();
        let mid = (o.top.to_pt() + o.bottom.to_pt()) / 2.0;
        let want = g.left + Length::from_units(g.height().units() * 3) + (o.right - g.right);
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        // Dragged to 0.4 mm short of the picture's proportions: pulled onto them.
        let to = want.to_pt() - Length::from_mm(0.4).to_pt();
        tool.press(&doc, 0, (o.right.to_pt(), mid), TOL, false, false);
        tool.drag_with(&mut doc, 0, (to, mid), THRESHOLD, SNAP, Keys::default());
        assert!(tool.ratio_snapped());
        let g2 = crate::images::shape_box(doc.find_object(ids[0]).unwrap()).unwrap();
        assert_eq!(g2.width().units(), g2.height().units() * 3);
    }

    #[test]
    fn ctrl_drag_crops_a_picture_and_the_picture_stays_put() {
        use document::model::{ImageFill, ImageMode, ObjectKind};
        let (mut doc, ids, mut tool, mut h) = setup();
        tool.snapping = false;
        let data = document::image::ImageData::Pixels { width: 100, height: 50, look: document::image::Look::plain(1), data: vec![9; 5000], alpha: None };
        let key = doc.add_image(data);
        if let Some(o) = doc.find_object_mut(ids[0]) {
            if let ObjectKind::Rect(r) = &mut o.kind {
                r.style.image = Some(ImageFill { image: key, mode: ImageMode::Fill, crop: None, tile_width: None, clear: None });
            }
        }
        let before = crate::images::picture_rect(&doc, doc.find_object(ids[0]).unwrap()).unwrap();
        let width = crate::images::shape_box(doc.find_object(ids[0]).unwrap()).unwrap().width();
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        resize(&mut tool, &mut doc, p(120.0, 242.0), p(100.0, 242.0), Keys { ctrl: true, ..Keys::default() });
        assert!(tool.release(&mut h));
        let o = doc.find_object(ids[0]).unwrap();
        let after = crate::images::picture_rect(&doc, o).unwrap();
        for k in 0..4 {
            assert!((after[k] - before[k]).abs() < 0.001, "the picture stays: {before:?} {after:?}");
        }
        assert_eq!(crate::images::shape_box(o).unwrap().width(), width - Length::from_mm(20.0));
        assert_eq!(crate::images::image_fill(o).unwrap().mode, ImageMode::Crop);
        // One undo step puts it back.
        h.undo(&mut doc).unwrap();
        assert_eq!(crate::images::image_fill(doc.find_object(ids[0]).unwrap()).unwrap().mode, ImageMode::Fill);
    }

    #[test]
    fn shift_keeps_the_proportion_and_alt_resizes_from_the_center() {
        let (mut doc, ids, mut tool, mut h) = setup();
        tool.snapping = false;
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        let shift = Keys { shift: true, ..Keys::default() };
        resize(&mut tool, &mut doc, p(120.0, 267.0), p(220.0, 270.0), shift);
        let b = outer(&doc, ids[0]);
        assert_eq!((b.width(), b.height()), (Length::from_mm(200.0), Length::from_mm(100.0)));
        tool.escape(&mut doc);
        let alt = Keys { alt: true, ..Keys::default() };
        resize(&mut tool, &mut doc, p(120.0, 242.0), p(130.0, 242.0), alt);
        let b = outer(&doc, ids[0]);
        assert_eq!((b.left, b.right), (Length::from_mm(10.0), Length::from_mm(130.0)), "both sides moved");
    }

    #[test]
    fn a_handle_past_the_opposite_edge_flips_and_escape_puts_it_back() {
        let (mut doc, ids, mut tool, mut h) = setup();
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        let start = doc.clone();
        // The right edge (120 mm) dragged to 0: past the left edge (20 mm).
        resize(&mut tool, &mut doc, p(120.0, 242.0), p(0.0, 242.0), Keys { ctrl: true, ..Keys::default() });
        let b = outer(&doc, ids[0]);
        assert_eq!((b.left, b.right), (Length::from_mm(0.0), Length::from_mm(20.0)), "the left edge stays, the shape lies beyond it");
        let turn = document::turn::turn_of(&doc.find_object(ids[0]).unwrap().kind);
        assert!(turn.flip_x && !turn.flip_y, "mirrored left to right");
        assert!(tool.escape(&mut doc));
        assert_eq!(doc, start);
    }

    /// Drag a handle from `from` to each of `tos` in one drag; the box after each.
    fn drag_through(tool: &mut SelectTool, doc: &mut Document, id: Id, from: (f64, f64), tos: &[(f64, f64)]) -> Vec<Bounds> {
        tool.press(doc, 0, from, TOL, false, false);
        tos.iter()
            .map(|to| {
                tool.drag_with(doc, 0, *to, THRESHOLD, SNAP, Keys::default());
                outer(doc, id)
            })
            .collect()
    }

    #[test]
    fn flipping_past_the_edge_keeps_the_edge_that_stays_for_any_shape() {
        let mm = Length::from_mm;
        // A turned shape (standing upright: its own right edge at the top, y 192).
        let (mut doc, ids, mut tool, mut h) = setup();
        if let Some(document::model::ObjectKind::Rect(b)) = doc.find_object_mut(ids[0]).map(|o| &mut o.kind) {
            b.turn = document::turn::Turn { angle: 90 * document::turn::DEGREE, ..Default::default() };
        }
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        let boxes = drag_through(&mut tool, &mut doc, ids[0], p(70.0, 192.0), &[p(70.0, 312.0), p(70.0, 332.0)]);
        assert_eq!((boxes[0].top, boxes[0].bottom), (mm(292.0), mm(312.0)), "its own left edge (292) stays");
        assert_eq!((boxes[1].top, boxes[1].bottom), (mm(292.0), mm(332.0)), "and it keeps growing the way it is dragged");
        assert!(document::turn::turn_of(&doc.find_object(ids[0]).unwrap().kind).flip_x);
        tool.escape(&mut doc);

        // A shape that is already flipped, and a group: dragged past twice.
        for (target, at) in [(ids[0], p(70.0, 240.0)), (ids[1], p(70.0, 55.0))] {
            let (mut doc, _, mut tool, mut h) = setup();
            if let Some(document::model::ObjectKind::Rect(b)) = doc.find_object_mut(ids[0]).map(|o| &mut o.kind) {
                b.turn = document::turn::Turn { flip_x: true, ..Default::default() };
            }
            click(&mut tool, &mut doc, &mut h, at, false);
            let b = outer(&doc, target);
            let y = Length::from_units((b.top.units() + b.bottom.units()) / 2).to_pt();
            let right = b.right.to_pt();
            let left = b.left;
            let boxes = drag_through(&mut tool, &mut doc, target, (right, y), &[(left.to_pt() - mm(10.0).to_pt(), y), (left.to_pt() - mm(30.0).to_pt(), y)]);
            assert_eq!((boxes[0].left, boxes[0].right), (left - mm(10.0), left), "{target:?}: the left edge stays");
            assert_eq!((boxes[1].left, boxes[1].right), (left - mm(30.0), left), "{target:?}: and it keeps growing");
        }
    }

    #[test]
    fn a_dragged_edge_snaps_to_the_page_center() {
        let (mut doc, ids, mut tool, mut h) = setup();
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        resize(&mut tool, &mut doc, p(120.0, 242.0), p(104.6, 242.0), Keys::default());
        assert_eq!(outer(&doc, ids[0]).right, Length::from_mm(105.0));
        assert!(tool.guides().iter().any(|g| g.vertical && g.at == Length::from_mm(105.0)));
    }

    #[test]
    fn a_group_resizes_as_one_with_a_handle() {
        let (mut doc, ids, mut tool, mut h) = setup();
        tool.snapping = false;
        click(&mut tool, &mut doc, &mut h, p(70.0, 55.0), false);
        let before = outer(&doc, ids[1]);
        let (rx, ry) = Handle::Right.position(&before);
        resize(&mut tool, &mut doc, (rx.to_pt(), ry.to_pt()), (rx.to_pt() + Length::from_mm(20.0).to_pt(), ry.to_pt()), Keys { ctrl: true, ..Keys::default() });
        let after = outer(&doc, ids[1]);
        assert_eq!(after.left, before.left);
        assert_eq!(after.width(), before.width() + Length::from_mm(20.0));
    }

    #[test]
    fn shift_corner_resizing_has_no_jumps() {
        let (mut doc, ids, mut tool, mut h) = setup();
        tool.snapping = false;
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        let shift = Keys { shift: true, ctrl: true, ..Keys::default() };
        // Move the bottom-right corner along a path that crosses the diagonal:
        // the width must change smoothly (no sudden jumps between steps).
        tool.press(&doc, 0, p(120.0, 267.0), TOL, false, false);
        tool.drag_with(&mut doc, 0, p(120.0, 287.0), THRESHOLD, SNAP, shift);
        let mut last = outer(&doc, ids[0]).width();
        for i in 1..40 {
            let t = i as f64;
            tool.drag_with(&mut doc, 0, p(120.0 + t, 267.0 + 20.0 - t), THRESHOLD, SNAP, shift);
            let w = outer(&doc, ids[0]).width();
            assert!((w - last).units().abs() <= Length::from_mm(2.1).units(), "jump at step {i}");
            last = w;
        }
    }

    #[test]
    fn a_dragged_edge_slides_onto_a_diagonal_guide() {
        let (mut doc, ids, mut tool, mut h) = setup();
        // A diagonal guide crossing the right handle's height (y 242 mm) at x 150.5.
        doc.pages[0].guides = vec![document::model::Guide::at_angle(Length::from_mm(150.5), Length::from_mm(242.0), 60.0, false)];
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        // Dragged to 150.3: whole millimetres would give 150; the guide wins.
        resize(&mut tool, &mut doc, p(120.0, 242.0), p(150.3, 242.0), Keys::default());
        let b = outer(&doc, ids[0]);
        assert!((b.right - Length::from_mm(150.5)).units().abs() <= 2, "{}", b.right.to_mm());
        assert!(tool.slant_guide().is_some(), "shown in red");
    }

    #[test]
    fn dragging_a_handle_keeps_the_chosen_grid_point() {
        let mm = Length::from_mm;
        // The rect is 20..120 x 217..267 mm. Its right edge goes 10 mm out.
        for (point, box_x) in [
            (RefPoint::TopLeft, (20.0, 130.0)),
            (RefPoint::Center, (10.0, 130.0)),
            (RefPoint::Bottom, (10.0, 130.0)),
            (RefPoint::Right, (20.0, 130.0)),
        ] {
            let (mut doc, ids, mut tool, mut h) = setup();
            tool.reference = point;
            tool.snapping = false;
            click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
            resize(&mut tool, &mut doc, p(120.0, 242.0), p(130.0, 242.0), Keys::default());
            let b = outer(&doc, ids[0]);
            assert_eq!((b.left, b.right), (mm(box_x.0), mm(box_x.1)), "{point:?}");
            assert_eq!((b.top, b.bottom), (mm(217.0), mm(267.0)), "{point:?}: the height stays");
            tool.escape(&mut doc);
            // With Shift the height grows too (110%), away from the point.
            tool.reference = if point == RefPoint::Bottom { RefPoint::BottomLeft } else { RefPoint::TopLeft };
            let shift = Keys { shift: true, ..Keys::default() };
            resize(&mut tool, &mut doc, p(120.0, 242.0), p(130.0, 242.0), shift);
            let b = outer(&doc, ids[0]);
            let expected = if point == RefPoint::Bottom { (212.0, 267.0) } else { (217.0, 272.0) };
            assert_eq!((b.top, b.bottom), (mm(expected.0), mm(expected.1)), "{point:?}");
        }
    }

    #[test]
    fn from_the_centre_a_turned_shape_grows_both_ways_and_flips_past_the_middle() {
        let mm = Length::from_mm;
        let (mut doc, ids, mut tool, mut h) = setup();
        if let Some(document::model::ObjectKind::Rect(b)) = doc.find_object_mut(ids[0]).map(|o| &mut o.kind) {
            b.turn = document::turn::Turn { angle: 90 * document::turn::DEGREE, ..Default::default() };
        }
        tool.reference = RefPoint::Center;
        tool.snapping = false;
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        // Upright: y 192..292. The top goes 10 mm up, so the bottom 10 down.
        let boxes = drag_through(&mut tool, &mut doc, ids[0], p(70.0, 192.0), &[p(70.0, 182.0), p(70.0, 262.0)]);
        assert_eq!((boxes[0].top, boxes[0].bottom), (mm(182.0), mm(302.0)));
        assert_eq!((boxes[1].top, boxes[1].bottom), (mm(222.0), mm(262.0)), "past the middle: flipped round it");
        assert!(document::turn::turn_of(&doc.find_object(ids[0]).unwrap().kind).flip_x);
    }

    #[test]
    fn a_dragged_edge_snaps_to_an_equal_gap() {
        let mm = Length::from_mm;
        let (mut doc, ids, mut tool, mut h) = setup();
        // Two neighbours of the rect (20..120): 7 mm to its left, and from 163.
        for (l, r) in [(3.0, 13.0), (163.0, 183.0)] {
            let mut o = doc.pages[0].objects[0].clone();
            o.id = doc.new_id();
            if let document::model::ObjectKind::Rect(b) = &mut o.kind {
                (b.x, b.width) = (mm(l), mm(r - l));
            }
            doc.pages[0].objects.push(o);
        }
        click(&mut tool, &mut doc, &mut h, p(70.0, 240.0), false);
        resize(&mut tool, &mut doc, p(120.0, 242.0), p(155.6, 242.0), Keys::default());
        assert_eq!(outer(&doc, ids[0]).right, mm(156.0));
        assert_eq!(tool.equal_gaps().iter().map(|g| g.size).collect::<Vec<_>>(), vec![mm(7.0), mm(7.0)]);
        assert!(tool.release(&mut h));
        assert!(tool.equal_gaps().is_empty());
    }

    #[test]
    fn a_frame_that_grows_with_its_contents_keeps_the_chosen_grid_point() {
        use document::model::{BoxShape, Direction, Frame, Layout, ObjectKind, Sizing, Style};
        let mm = Length::from_mm;
        let (mut doc, _, mut tool, mut h) = setup();
        let plain = Style { fill: None, stroke: None, image: None };
        let children = (0..4)
            .map(|_| {
                Object::new(doc.new_id(), ObjectKind::Rect(BoxShape {
                    x: mm(0.0), y: mm(0.0), width: mm(25.0), height: mm(20.0),
                    corner: Default::default(), style: plain.clone(), turn: Default::default(),
                }))
            })
            .collect();
        let id = doc.new_id();
        doc.pages[0].objects = vec![Object::new(id, ObjectKind::Frame(Frame {
            x: mm(20.0), y: mm(100.0), width: mm(120.0), height: mm(20.0),
            corner: Default::default(), style: plain,
            layout: Some(Layout {
                direction: Direction::Row, wrap: true, gap: mm(5.0), gap_cross: mm(5.0), padding: Default::default(),
                auto_gap: false, align_x: Default::default(), align_y: Default::default(),
                width: Sizing::Fixed, height: Sizing::Hug,
            }),
            children, turn: Default::default(),
        }))];
        document::layout::relayout(&mut doc);
        let start = doc.clone();
        tool.snapping = false;
        tool.reference = RefPoint::BottomLeft;
        tool.selection.ids = vec![id];
        // Narrower: two rows (45 mm high); the bottom edge stays at 120.
        resize(&mut tool, &mut doc, p(140.0, 110.0), p(80.0, 110.0), Keys::default());
        let b = outer(&doc, id);
        assert_eq!((b.left, b.right, b.top, b.bottom), (mm(20.0), mm(80.0), mm(75.0), mm(120.0)));
        assert!(tool.release_in(&mut doc, &mut h));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, start, "one undo step");
    }
}
