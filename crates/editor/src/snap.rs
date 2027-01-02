//! Snapping while moving: the moving selection's left edge, center and right
//! edge (and top, middle, bottom) line up with the page's edges and center
//! lines and with the edges and centers of other objects, when one is close.
//! Without a snap, the chosen reference point lands on whole millimetres.

use document::units::Step;
use crate::hit::{self, Bounds};
use document::model::{Document, Id, Object};
use document::units::Length;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Which point of the selection the numbers and the mm rounding refer to
/// (a 3 x 3 grid: corners, edge middles, center).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RefPoint {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl RefPoint {
    /// Row by row, as the 3 x 3 grid shows them.
    pub const ALL: [RefPoint; 9] = [
        RefPoint::TopLeft,
        RefPoint::Top,
        RefPoint::TopRight,
        RefPoint::Left,
        RefPoint::Center,
        RefPoint::Right,
        RefPoint::BottomLeft,
        RefPoint::Bottom,
        RefPoint::BottomRight,
    ];

    pub fn name(self) -> &'static str {
        match self {
            RefPoint::TopLeft => "top left",
            RefPoint::Top => "top middle",
            RefPoint::TopRight => "top right",
            RefPoint::Left => "left middle",
            RefPoint::Center => "center",
            RefPoint::Right => "right middle",
            RefPoint::BottomLeft => "bottom left",
            RefPoint::Bottom => "bottom middle",
            RefPoint::BottomRight => "bottom right",
        }
    }

    /// The same point of a mirrored box: left and right (and/or top and
    /// bottom) swap places.
    pub fn mirrored(self, flip_x: bool, flip_y: bool) -> RefPoint {
        let (mut c, mut r) = (self.column(), self.row());
        if flip_x {
            c = 2 - c;
        }
        if flip_y {
            r = 2 - r;
        }
        RefPoint::ALL[r * 3 + c]
    }

    /// 0 = left, 1 = middle, 2 = right.
    pub fn column(self) -> usize {
        RefPoint::ALL.iter().position(|r| *r == self).unwrap_or(0) % 3
    }

    /// 0 = top, 1 = middle, 2 = bottom.
    pub fn row(self) -> usize {
        RefPoint::ALL.iter().position(|r| *r == self).unwrap_or(0) / 3
    }

    /// This point of a box. A middle is exact to half a length unit (1/720,000 mm).
    pub fn of(self, b: &Bounds) -> (Length, Length) {
        (
            pick(self.column(), b.left, b.right),
            pick(self.row(), b.top, b.bottom),
        )
    }
}

/// The low edge (0), the middle (1) or the high edge (2).
pub fn pick(index: usize, low: Length, high: Length) -> Length {
    match index {
        0 => low,
        1 => middle(low, high),
        _ => high,
    }
}

fn middle(a: Length, b: Length) -> Length {
    Length::from_units((a.units() + b.units()).div_euclid(2))
}

/// A snap line to show while dragging: vertical at x = `at` from y = `from` to
/// `to`, or horizontal at y = `at` from x = `from` to `to`. It spans the moving
/// selection and the objects it lines up with, and the gap between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guide {
    pub vertical: bool,
    pub at: Length,
    pub from: Length,
    pub to: Length,
}

/// A line something can snap to, and how far the thing it belongs to reaches
/// along the line (for drawing a guide just across the objects involved).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub at: Length,
    pub from: Length,
    pub to: Length,
}

/// The lines a moving selection can snap to: vertical lines (`xs`) and
/// horizontal lines (`ys`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Targets {
    pub xs: Vec<Line>,
    pub ys: Vec<Line>,
    /// The boxes of the other objects at the same level as the moving ones
    /// (their siblings), for equal spacing.
    pub siblings: Vec<Bounds>,
    /// Diagonal guides (page positions), for snapping onto them.
    pub slants: Vec<document::model::Slant>,
}

impl Targets {
    /// Other boxes to line up with, and to keep equal gaps to.
    pub fn add_more(&mut self, more: &[Bounds]) {
        for b in more {
            self.add_box(b);
        }
        self.siblings.extend(more);
    }

    /// The three vertical lines (left, center, right) and the three horizontal
    /// lines (top, middle, bottom) of a box.
    fn add_box(&mut self, b: &Bounds) {
        for at in [b.left, middle(b.left, b.right), b.right] {
            self.xs.push(Line { at, from: b.top, to: b.bottom });
        }
        for at in [b.top, middle(b.top, b.bottom), b.bottom] {
            self.ys.push(Line { at, from: b.left, to: b.right });
        }
    }
}

/// Which layout aids things snap to (only the ones shown: View menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AidSnap {
    pub margins: bool,
    pub bleed: bool,
    pub guides: bool,
}

impl Default for AidSnap {
    fn default() -> Self {
        AidSnap { margins: true, bleed: true, guides: true }
    }
}

/// `targets_with` with all layout aids.
pub fn targets(doc: &Document, index: usize, moving: &[Id]) -> Targets {
    targets_with(doc, index, moving, AidSnap::default())
}

/// The page's edges and center lines, and the edges and centers of every object
/// on the page (with facing pages: also on the other page of the spread) except the moving ones, their contents, and the groups that
/// contain them (those move along).
/// Also the layout aids that are shown: the margins, the columns' and rows'
/// edges, the bleed's edges and the guides (also the other page's spread
/// guides).
pub fn targets_with(doc: &Document, index: usize, moving: &[Id], aids: AidSnap) -> Targets {
    let mut t = Targets::default();
    let Some(page) = doc.pages.get(index) else {
        return t;
    };
    let zero = Length::from_units(0);
    if doc.item.loose {
        // Loose objects lie among the pages of every item.
        t = canvas_targets(doc, None);
    } else {
        t.add_box(&Bounds {
            left: zero,
            top: zero,
            right: page.width,
            bottom: page.height,
        });
        add_aids(doc, index, aids, &mut t);
    }
    if aids.guides {
        // The guides across the whole canvas.
        let (px, py) = document::pages::canvas_positions(doc)[index];
        for g in &doc.canvas_guides {
            if g.vertical {
                t.xs.push(Line { at: g.at - px, from: zero, to: page.height });
            } else {
                t.ys.push(Line { at: g.at - py, from: zero, to: page.width });
            }
        }
    }
    let moving_set: HashSet<Id> = moving.iter().copied().collect();
    collect(&page.objects, &moving_set, &mut t);
    // Facing pages: the other page of the spread too (its edges, so also the
    // spine, and its objects), moved to this page's positions.
    if let Some((other, dx)) = document::pages::partner(doc, index) {
        let other = &doc.pages[other];
        let mut o = Targets::default();
        o.add_box(&Bounds {
            left: zero,
            top: zero,
            right: other.width,
            bottom: other.height,
        });
        collect(&other.objects, &moving_set, &mut o);
        t.xs.extend(o.xs.into_iter().map(|l| Line { at: l.at + dx, ..l }));
        t.ys.extend(o.ys.into_iter().map(|l| Line { from: l.from + dx, to: l.to + dx, ..l }));
    }
    // Siblings: the other objects in the same page or group as the first moving one.
    let level = match moving.first().and_then(|id| document::edit::locate(doc, *id)) {
        Some((document::edit::Parent::Group(g), _)) => doc.find_object(g).map(|o| o.children()),
        _ => Some(&page.objects[..]),
    };
    if let Some(objects) = level {
        t.siblings.extend(objects.iter().filter(|o| !moving_set.contains(&o.id)).filter_map(hit::bounds));
    }
    t
}

/// What something on the canvas itself can line up with (canvas positions):
/// the pages of every item but `except` (by its place), and the loose
/// objects when an item is moving. The items count for equal gaps.
pub fn canvas_targets(doc: &Document, except: Option<usize>) -> Targets {
    let mut t = Targets::default();
    for (found, area) in document::items::page_areas(doc) {
        if Some(found.item) != except {
            t.add_box(&area);
            t.siblings.push(area);
        }
    }
    if except.is_some() {
        for (_, pages, _) in doc.items().filter(|(i, ..)| i.loose) {
            for b in pages[0].objects.iter().filter_map(hit::bounds) {
                t.add_box(&b);
                t.siblings.push(b);
            }
        }
    }
    for (vertical, at) in doc.canvas_guides.iter().map(|g| (g.vertical, g.at)) {
        let line = Line { at, from: at, to: at };
        if except.is_some() && vertical {
            t.xs.push(line);
        } else if except.is_some() {
            t.ys.push(line);
        }
    }
    t
}

/// The active item dragged by (`dx`, `dy`) on the canvas: how far it goes
/// (its edges and middle line up with the other items, loose objects, canvas
/// guides and equal gaps within `distance`, else whole steps), the red lines
/// and the equal gaps (canvas positions).
pub fn move_item(start: &Bounds, targets: &Targets, dx: Length, dy: Length, distance: Length, step: Step, snapping: bool) -> ((Length, Length), Vec<Guide>, Vec<EqualGap>) {
    let at = |dx: Length, dy: Length| Bounds { left: start.left + dx, right: start.right + dx, top: start.top + dy, bottom: start.bottom + dy };
    let zero = Length::from_units(0);
    let along = |horizontal: bool, raw: Length| {
        let (lo, hi) = if horizontal { (start.left, start.right) } else { (start.top, start.bottom) };
        let low_edges = spacing_positions(&if horizontal { at(zero, dy) } else { at(dx, zero) }, &targets.siblings, horizontal);
        let lines = if horizontal { &targets.xs } else { &targets.ys };
        // (Whole steps of the distance: `reference` 0.)
        move_along(Axis { lines: [lo, middle(lo, hi), hi], reference: zero, targets: lines, step, low_edges: &low_edges }, raw, false, snapping, distance)
    };
    let to = (along(true, dx), along(false, dy));
    if !snapping {
        return (to, Vec::new(), Vec::new());
    }
    let now = at(to.0, to.1);
    (to, guides(&now, targets), equal_gaps(&now, &targets.siblings))
}

/// The layout aids of the page at `index` as snap lines.
fn add_aids(doc: &Document, index: usize, aids: AidSnap, t: &mut Targets) {
    use document::aids;
    let page = &doc.pages[index];
    let zero = Length::from_units(0);
    if aids.margins {
        let m = aids::margin_box(doc, index);
        t.add_box(&m);
        for (a, b) in aids::columns(doc, index) {
            for at in [a, b] {
                t.xs.push(Line { at, from: m.top, to: m.bottom });
            }
        }
        for (a, b) in aids::rows(doc, index) {
            for at in [a, b] {
                t.ys.push(Line { at, from: m.left, to: m.right });
            }
        }
    }
    if aids.bleed {
        let b = aids::bleed_box(doc, index);
        for at in [b.left, b.right] {
            t.xs.push(Line { at, from: b.top, to: b.bottom });
        }
        for at in [b.top, b.bottom] {
            t.ys.push(Line { at, from: b.left, to: b.right });
        }
    }
    if aids.guides {
        let mut add = |g: &document::model::Guide, dx: Length| {
            if g.vertical {
                t.xs.push(Line { at: g.at + dx, from: zero, to: page.height });
            } else {
                t.ys.push(Line { at: g.at, from: zero, to: page.width });
            }
        };
        // Straight guides only (snapping onto diagonal ones is its own kind).
        let master = document::aids::master_guides(doc, index);
        for g in page.guides.iter().chain(master).chain(document::aids::grid_guides(doc, index).iter()).filter(|g| g.slant.is_none()) {
            add(g, zero);
        }
        // The other page's spread guides run across this page too.
        if let Some((other, dx)) = document::pages::partner(doc, index) {
            for g in doc.pages[other].guides.iter().filter(|g| g.spread && g.slant.is_none()) {
                add(g, dx);
            }
            for s in doc.pages[other].guides.iter().filter(|g| g.spread).filter_map(|g| g.slant) {
                t.slants.push(document::model::Slant { x: s.x + dx, ..s });
            }
        }
        t.slants.extend(page.guides.iter().chain(master).filter_map(|g| g.slant));
    }
}

/// Positions for the moving box's low edge (left, or top when `horizontal` is
/// false) that make a gap equal to another gap in the same row (or column),
/// or put it exactly in the middle between two neighbours.
pub fn spacing_positions(m: &Bounds, siblings: &[Bounds], horizontal: bool) -> Vec<Length> {
    let (lo, hi, a_lo, a_hi) = axes(horizontal);
    let row: Vec<&Bounds> = siblings
        .iter()
        .filter(|b| a_lo(b) < a_hi(m) && a_lo(m) < a_hi(b) && !holds(b, m))
        .collect();
    let size = hi(m) - lo(m);
    let mut sorted = row.clone();
    sorted.sort_by_key(|b| lo(b));
    let boxes: Vec<Bounds> = row.iter().map(|b| **b).collect();
    let gaps: Vec<Length> = gaps_in_row(&boxes, horizontal).into_iter().map(|(_, _, g)| g).collect();
    let mut out = Vec::new();
    for b in &row {
        for g in &gaps {
            out.push(hi(b) + *g); // to the right of (below) b, the same gap
            out.push(lo(b) - *g - size); // to the left of (above) b
        }
    }
    for w in sorted.windows(2) {
        let room = lo(w[1]) - hi(w[0]);
        if room > size {
            out.push(hi(w[0]) + Length::from_units((room - size).units() / 2));
        }
    }
    out
}

/// Is `m` completely on (or in) `b`? Such a background is no neighbour.
fn holds(b: &Bounds, m: &Bounds) -> bool {
    b != m && b.left <= m.left && b.top <= m.top && b.right >= m.right && b.bottom >= m.bottom
}

/// Positions for ONE edge of the box `m` (its high edge: right or bottom, or
/// its low one) while the box is resized or drawn, that make the gap to the
/// next neighbour equal to another gap `equal_gaps` compares it with.
/// `other_stays`: the opposite edge does not move, so the gap on that side
/// counts too.
pub fn spacing_edges(m: &Bounds, siblings: &[Bounds], horizontal: bool, high: bool, other_stays: bool) -> Vec<Length> {
    let (lo, hi, a_lo, a_hi) = axes(horizontal);
    let row = || siblings.iter().filter(|b| a_lo(b) < a_hi(m) && a_lo(m) < a_hi(b) && !holds(b, m));
    let middle_of = |b: &Bounds| lo(b).units() + hi(b).units();
    let mut before: Vec<&Bounds> = row().filter(|b| middle_of(b) < middle_of(m)).collect();
    let mut after: Vec<&Bounds> = row().filter(|b| middle_of(b) >= middle_of(m)).collect();
    before.sort_by_key(|b| -hi(b).units());
    after.sort_by_key(|b| lo(b));
    let (next, behind) = if high { (after.first(), before.first()) } else { (before.first(), after.first()) };
    let Some(next) = next else { return Vec::new() };
    let boxes: Vec<Bounds> = row().copied().collect();
    let mut gaps: Vec<Length> = gaps_in_row(&boxes, horizontal)
        .into_iter()
        // (Not the space the box itself stands in.)
        .filter(|&(a, b, _)| !(hi(&boxes[a]) < hi(m) && lo(&boxes[b]) > lo(m)))
        .map(|(_, _, g)| g)
        .collect();
    if let (Some(b), true) = (behind, other_stays) {
        gaps.push(if high { lo(m) - hi(b) } else { lo(b) - hi(m) });
    }
    gaps.into_iter()
        .filter(|g| g.units() > 0)
        .map(|g| if high { lo(next) - g } else { hi(next) + g })
        .collect()
}

type Edge = fn(&Bounds) -> Length;

/// (low edge, high edge) along the axis, then along the other axis.
fn axes(horizontal: bool) -> (Edge, Edge, Edge, Edge) {
    if horizontal {
        (|b| b.left, |b| b.right, |b| b.top, |b| b.bottom)
    } else {
        (|b| b.top, |b| b.bottom, |b| b.left, |b| b.right)
    }
}

/// A gap that equals another one, shown filled in pink with its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EqualGap {
    /// The space between the two boxes, as high (or wide) as both share.
    pub area: Bounds,
    pub size: Length,
}

/// The gaps between boxes that follow each other in a row (or a column,
/// when `horizontal` is false): the two boxes' places and the size. Two boxes
/// are neighbours when they share some height and nothing stands between them.
fn gaps_in_row(row: &[Bounds], horizontal: bool) -> Vec<(usize, usize, Length)> {
    let (lo, hi, a_lo, a_hi) = axes(horizontal);
    let mut order: Vec<usize> = (0..row.len()).collect();
    order.sort_by_key(|&i| lo(&row[i]));
    let mut out = Vec::new();
    for (n, &i) in order.iter().enumerate() {
        let a = &row[i];
        // Everything after `a` in its way, until something closes it off.
        let mut nearest: Option<Length> = None;
        for &j in &order[n + 1..] {
            let b = &row[j];
            if nearest.is_some_and(|end| lo(b) >= end) {
                break;
            }
            let (from, to) = (a_lo(a).max(a_lo(b)), a_hi(a).min(a_hi(b)));
            if from >= to || lo(b) <= hi(a) {
                continue;
            }
            // (Something reaching into the gap, also from before `a`.)
            let between = row.iter().enumerate().any(|(k, c)| {
                k != i && k != j && lo(c) < lo(b) && hi(c) > hi(a) && a_lo(c) < to && a_hi(c) > from
            });
            if !between {
                out.push((i, j, lo(b) - hi(a)));
            }
            nearest = Some(nearest.map_or(hi(b), |end| end.min(hi(b))));
        }
    }
    out
}

/// The equal gaps around the box `m`: if its gap to a neighbour is the same
/// as any other gap in its row (or column), ALL gaps of that size there, so
/// that none looks different from the others (owner, 2 Jan 2027).
pub fn equal_gaps(m: &Bounds, siblings: &[Bounds]) -> Vec<EqualGap> {
    let mut out = Vec::new();
    for horizontal in [true, false] {
        let (lo, hi, a_lo, a_hi) = axes(horizontal);
        // (`m` is the first.)
        let row: Vec<Bounds> = std::iter::once(*m)
            .chain(siblings.iter().filter(|b| a_lo(b) < a_hi(m) && a_lo(m) < a_hi(b) && !holds(b, m)).copied())
            .collect();
        let gaps = gaps_in_row(&row, horizontal);
        let near = |g: Length, h: Length| (g - h).units().abs() <= 1;
        for (k, &(a, b, g)) in gaps.iter().enumerate() {
            let own = |&(a, b, _): &(usize, usize, Length)| a == 0 || b == 0;
            let same = || gaps.iter().enumerate().filter(|(_, (_, _, h))| near(g, *h));
            if !same().any(|(_, gap)| own(gap)) || !same().any(|(j, _)| j != k) {
                continue;
            }
            let across = (a_lo(&row[a]).max(a_lo(&row[b])), a_hi(&row[a]).min(a_hi(&row[b])));
            let along = (hi(&row[a]), lo(&row[b]));
            let (x, y) = if horizontal { (along, across) } else { (across, along) };
            out.push(EqualGap { area: Bounds { left: x.0, top: y.0, right: x.1, bottom: y.1 }, size: g });
        }
    }
    out
}

/// Adds the lines of `objects`; returns true if one of them is (or holds) a moving object.
fn collect(objects: &[Object], moving: &HashSet<Id>, t: &mut Targets) -> bool {
    let mut holds_moving = false;
    for object in objects {
        if moving.contains(&object.id) {
            holds_moving = true;
            continue;
        }
        let inside = collect(object.children(), moving, t);
        holds_moving |= inside;
        if !inside {
            if let Some(b) = hit::bounds(object) {
                t.add_box(&b);
            }
        }
    }
    holds_moving
}

/// How to move along one axis.
#[derive(Debug, Clone, Copy)]
pub struct Axis<'a> {
    /// The selection's low edge, middle, high edge before the drag.
    pub lines: [Length; 3],
    /// The reference point's position before the drag.
    pub reference: Length,
    pub targets: &'a [Line],
    /// Without a snap, the reference point lands on whole steps of this size.
    pub step: Step,
    /// Extra places for the low edge (equal spacing); may be empty.
    pub low_edges: &'a [Length],
}

/// The distance to move along one axis, for a mouse movement of `raw`.
/// - `free` (Ctrl held): exactly `raw`.
/// - a target line within `distance` of an edge or the middle: line up exactly
///   (the closest one wins).
/// - otherwise: the reference point lands on a whole millimetre.
pub fn move_along(
    axis: Axis,
    raw: Length,
    free: bool,
    snapping: bool,
    distance: Length,
) -> Length {
    if free {
        return raw;
    }
    if snapping {
        let best = axis
            .lines
            .iter()
            .flat_map(|line| {
                let moved = *line + raw;
                axis.targets.iter().map(move |t| t.at - moved)
            })
            .chain(axis.low_edges.iter().map(|e| *e - (axis.lines[0] + raw)))
            .filter(|gap| gap.units().abs() <= distance.units())
            .min_by_key(|gap| gap.units().abs());
        if let Some(gap) = best {
            return raw + gap;
        }
    }
    crate::select::round_to_step(axis.reference + raw, axis.step) - axis.reference
}

/// A point snapping onto a diagonal guide within `distance`: if neither of
/// its coordinates is already caught by a straight line, straight onto the
/// nearest guide (the nearest point of its line); if `x_caught` (on a
/// vertical line), only up or down, to where the guide crosses that line; if
/// `y_caught`, only sideways. Both caught: nothing. Returns the new point
/// and the guide.
pub fn onto_slant(
    p: (Length, Length),
    x_caught: bool,
    y_caught: bool,
    slants: &[document::model::Slant],
    distance: Length,
) -> Option<((Length, Length), document::model::Slant)> {
    if x_caught && y_caught {
        return None;
    }
    let (px, py) = (p.0.to_pt(), p.1.to_pt());
    let limit = distance.to_pt();
    let mut best: Option<(f64, (f64, f64), document::model::Slant)> = None;
    for s in slants {
        let (ox, oy) = (s.x.to_pt(), s.y.to_pt());
        let (dx, dy) = s.direction();
        let target = if x_caught {
            // Along the vertical line x = px.
            if dx.abs() < 1e-9 {
                continue;
            }
            let t = (px - ox) / dx;
            (px, oy + t * dy)
        } else if y_caught {
            if dy.abs() < 1e-9 {
                continue;
            }
            let t = (py - oy) / dy;
            (ox + t * dx, py)
        } else {
            document::aids::slant_nearest(s, (px, py))
        };
        let d = (target.0 - px).hypot(target.1 - py);
        if d <= limit && best.as_ref().is_none_or(|(b, _, _)| d < *b) {
            best = Some((d, target, *s));
        }
    }
    best.map(|(_, (x, y), s)| ((Length::from_pt(x), Length::from_pt(y)), s))
}

/// Snap one coordinate (an edge being dragged): to the closest target line
/// within `distance`, otherwise to a whole step. `snapping` off: only the step.
pub fn snap_value(v: Length, lines: &[Line], distance: Length, snapping: bool, step: Step) -> Length {
    let closest = lines
        .iter()
        .map(|l| l.at)
        .filter(|at| snapping && (*at - v).units().abs() <= distance.units())
        .min_by_key(|at| (*at - v).units().abs());
    closest.unwrap_or_else(|| crate::select::round_to_step(v, step))
}

/// Snap a single point (where drawing starts or ends): each coordinate goes to
/// the closest target line within `distance`, or the point onto a diagonal
/// guide nearby, otherwise to a whole millimetre.
/// `free` (Ctrl): unchanged. Also returns the red lines for the snapped
/// coordinates, spanning the point and the objects on those lines.
pub fn snap_point(
    p: (Length, Length),
    targets: &Targets,
    distance: Length,
    free: bool,
    step: Step,
) -> ((Length, Length), Vec<Guide>) {
    if free {
        return (p, Vec::new());
    }
    let closest = |v: Length, lines: &[Line]| {
        lines
            .iter()
            .map(|l| l.at)
            .filter(|at| (*at - v).units().abs() <= distance.units())
            .min_by_key(|at| (*at - v).units().abs())
    };
    let (cx, cy) = (closest(p.0, &targets.xs), closest(p.1, &targets.ys));
    // A diagonal guide nearby: onto it (along a straight line that already
    // caught the point, if one did); otherwise whole steps.
    let base = (cx.unwrap_or(p.0), cy.unwrap_or(p.1));
    let (x, y) = match onto_slant(base, cx.is_some(), cy.is_some(), &targets.slants, distance) {
        Some((q, _)) => q,
        None => (
            cx.unwrap_or_else(|| crate::select::round_to_step(p.0, step)),
            cy.unwrap_or_else(|| crate::select::round_to_step(p.1, step)),
        ),
    };
    let point = Bounds {
        left: x,
        top: y,
        right: x,
        bottom: y,
    };
    let guides = guides(&point, targets)
        .into_iter()
        // A point's "three lines" are all the same; keep each line once.
        .fold(Vec::new(), |mut acc: Vec<Guide>, g| {
            if !acc.contains(&g) {
                acc.push(g);
            }
            acc
        });
    ((x, y), guides)
}

/// The red lines for a selection at `b`: every one of its edges and middles
/// that lines up exactly with a target, drawn across the selection and all
/// the objects on that line.
pub fn guides(b: &Bounds, targets: &Targets) -> Vec<Guide> {
    let mut out = Vec::new();
    let mut add = |vertical: bool, at: Length, own: (Length, Length), lines: &[Line]| {
        let matching = lines.iter().filter(|l| l.at == at);
        let mut span: Option<(Length, Length)> = None;
        for l in matching {
            let (from, to) = span.unwrap_or(own);
            span = Some((from.min(l.from), to.max(l.to)));
        }
        if let Some((from, to)) = span {
            out.push(Guide { vertical, at, from, to });
        }
    };
    for at in [b.left, middle(b.left, b.right), b.right] {
        add(true, at, (b.top, b.bottom), &targets.xs);
    }
    for at in [b.top, middle(b.top, b.bottom), b.bottom] {
        add(false, at, (b.left, b.right), &targets.ys);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    #[test]
    fn reference_points_of_a_box() {
        let b = Bounds::from_corners((mm(10.0), mm(20.0)), (mm(35.0), mm(40.0)));
        assert_eq!(RefPoint::TopLeft.of(&b), (mm(10.0), mm(20.0)));
        assert_eq!(RefPoint::Center.of(&b), (mm(22.5), mm(30.0)));
        assert_eq!(RefPoint::BottomRight.of(&b), (mm(35.0), mm(40.0)));
        assert_eq!(RefPoint::Right.of(&b), (mm(35.0), mm(30.0)));
    }

    #[test]
    fn targets_include_the_page_and_other_objects_but_not_the_moving_ones() {
        let doc = Document::sample();
        let o = &doc.pages[0].objects;
        let t = targets(&doc, 0, &[o[0].id]);
        let has = |lines: &[Line], v: f64| lines.iter().any(|l| l.at == mm(v));
        assert!(has(&t.xs, 105.0), "page center");
        assert!(has(&t.xs, 210.0), "page right edge");
        assert!(has(&t.xs, 110.0), "the ellipse's right edge");
        assert!(has(&t.ys, 80.0), "the ellipse's bottom");
        assert!(!has(&t.ys, 217.0), "the moving rect itself");
    }

    #[test]
    fn a_moving_shape_inside_a_group_does_not_snap_to_its_own_group() {
        let doc = Document::sample();
        let group = &doc.pages[0].objects[1];
        let ellipse = group.children()[0].id;
        let t = targets(&doc, 0, &[ellipse]);
        let has = |v: f64| t.xs.iter().any(|l| l.at == mm(v));
        assert!(!has(30.0), "the group's left edge is the ellipse's own");
        let triangle_left = hit::bounds(&group.children()[1]).unwrap().left;
        assert!(t.xs.iter().any(|l| l.at == triangle_left), "the triangle next to it");
    }

    #[test]
    fn closest_line_wins_within_the_distance() {
        let line = |at: f64| Line { at: mm(at), from: mm(0.0), to: mm(10.0) };
        let targets = [line(50.0), line(100.0)];
        let axis = Axis {
            lines: [mm(10.0), mm(20.0), mm(30.0)],
            reference: mm(10.0),
            targets: &targets,
            step: mm(1.0).into(),
            low_edges: &[],
        };
        // Moving 19.4 mm: the left edge reaches 29.4, the right edge 49.4 (0.6 from 50).
        assert_eq!(move_along(axis, mm(19.4), false, true, mm(1.0)), mm(20.0));
        // Too far from any line: the reference point lands on a whole mm.
        assert_eq!(move_along(axis, mm(5.3), false, true, mm(1.0)), mm(5.0));
        // Ctrl: exactly as far as the mouse moved.
        assert_eq!(move_along(axis, mm(19.4), true, true, mm(1.0)), mm(19.4));
    }

    #[test]
    fn rounding_follows_the_reference_point() {
        let axis = Axis {
            lines: [mm(10.0), mm(22.5), mm(35.0)],
            reference: mm(22.5),
            targets: &[],
            step: mm(1.0).into(),
            low_edges: &[],
        };
        // The center (22.5) moves 3.2 mm to 25.7 and lands on 26: a 3.5 mm move,
        // so the edges go to 13.5 and 38.5.
        assert_eq!(move_along(axis, mm(3.2), false, true, mm(1.0)), mm(3.5));
    }

    #[test]
    fn equal_heights_side_by_side_show_three_short_lines() {
        let other = Bounds::from_corners((mm(0.0), mm(10.0)), (mm(20.0), mm(30.0)));
        let mut t = Targets::default();
        t.add_box(&other);
        // The selection: same height, 10 mm to the right of it.
        let moved = Bounds::from_corners((mm(30.0), mm(10.0)), (mm(50.0), mm(30.0)));
        let g = guides(&moved, &t);
        let horizontal: Vec<_> = g.iter().filter(|g| !g.vertical).collect();
        assert_eq!(horizontal.len(), 3, "top, middle and bottom: {g:?}");
        for line in horizontal {
            assert_eq!((line.from, line.to), (mm(0.0), mm(50.0)), "spans both, not the page");
        }
    }

    #[test]
    fn equal_spacing_positions_and_marks() {
        let b = |l: f64, r: f64| Bounds::from_corners((mm(l), mm(0.0)), (mm(r), mm(10.0)));
        // Two boxes in a row with a 10 mm gap: 0..20 and 30..50.
        let siblings = [b(0.0, 20.0), b(30.0, 50.0)];
        let moving = b(100.0, 120.0);
        let places = spacing_positions(&moving, &siblings, true);
        assert!(places.contains(&mm(60.0)), "10 mm to the right of the second box: {places:?}");
        // Placed there, both 10 mm gaps get a mark.
        let marks = equal_gaps(&b(60.0, 80.0), &siblings);
        assert_eq!(marks.len(), 2, "{marks:?}");
        assert!(marks.iter().all(|g| g.size == mm(10.0) && g.area.width() == mm(10.0) && g.area.height() == mm(10.0)));
        // Somewhere else: no marks.
        assert!(equal_gaps(&b(65.0, 85.0), &siblings).is_empty());
    }

    #[test]
    fn every_equal_gap_of_the_row_is_shown() {
        let b = |l: f64, t: f64| Bounds::from_corners((mm(l), mm(t)), (mm(l + 20.0), mm(t + 10.0)));
        // Five in a row, 10 mm apart; the first one is being moved.
        let siblings = [b(30.0, 0.0), b(60.0, 0.0), b(90.0, 0.0), b(120.0, 0.0)];
        assert_eq!(equal_gaps(&b(0.0, 0.0), &siblings).len(), 4);
        // One gap differs: the three others stay marked.
        let siblings = [b(30.0, 0.0), b(60.0, 0.0), b(95.0, 0.0), b(125.0, 0.0)];
        assert_eq!(equal_gaps(&b(0.0, 0.0), &siblings).len(), 3);
        // Equal gaps elsewhere, but not its own: nothing.
        assert!(equal_gaps(&b(2.0, 0.0), &siblings).is_empty());
        // Beside two rows: the gaps of both rows.
        let tall = Bounds::from_corners((mm(0.0), mm(0.0)), (mm(20.0), mm(40.0)));
        let siblings = [b(30.0, 0.0), b(60.0, 0.0), b(30.0, 25.0), b(60.0, 25.0)];
        assert_eq!(equal_gaps(&tall, &siblings).iter().filter(|g| g.area.width() == mm(10.0)).count(), 4);
        // A far gap attracts a moved box and a dragged edge too.
        let siblings = [b(30.0, 0.0), b(64.0, 0.0), b(91.0, 0.0)];
        assert!(spacing_positions(&b(0.0, 0.0), &siblings, true).contains(&mm(3.0)), "the 7 mm gap");
        let wide = Bounds::from_corners((mm(0.0), mm(0.0)), (mm(18.0), mm(10.0)));
        assert!(spacing_edges(&wide, &siblings, true, true, true).contains(&mm(23.0)));
    }

    #[test]
    fn items_and_loose_objects_line_up_with_each_other() {
        let mut doc = Document::sample();
        let (c, _) = document::items::new_item(&mut doc);
        c.apply(&mut doc).unwrap();
        // The second (155..365) dragged 0.6 mm down and 49.4 mm left: beside
        // the first one, tops level.
        doc.activate(1);
        let start = document::items::active_area(&doc).unwrap();
        let t = canvas_targets(&doc, Some(1));
        let (to, lines, _) = move_item(&start, &t, mm(-49.4), mm(0.6), mm(1.0), mm(1.0).into(), true);
        assert_eq!(to, (mm(-50.0), mm(0.0)));
        assert!(lines.iter().any(|g| g.vertical && g.at == mm(105.0)) && lines.iter().any(|g| !g.vertical && g.at == mm(0.0)));
        // A loose object finds the pages' edges.
        let holder = document::items::loose_item(&mut doc);
        document::edit::Command::InsertItem { index: 2, item: Box::new(holder) }.apply(&mut doc).unwrap();
        doc.activate(2);
        let t = targets(&doc, 0, &[]);
        assert!(t.xs.iter().any(|l| l.at == mm(155.0)) && t.xs.iter().any(|l| l.at == mm(-105.0)));
    }

    #[test]
    fn a_background_is_no_neighbour() {
        let b = |l: f64, r: f64| Bounds::from_corners((mm(l), mm(10.0)), (mm(r), mm(20.0)));
        let photo = Bounds::from_corners((mm(-10.0), mm(0.0)), (mm(200.0), mm(100.0)));
        let siblings = [photo, b(0.0, 20.0), b(30.0, 50.0)];
        assert_eq!(equal_gaps(&b(60.0, 80.0), &siblings).len(), 2);
    }

    #[test]
    fn a_dragged_edge_finds_equal_gaps() {
        let b = |l: f64, r: f64| Bounds::from_corners((mm(l), mm(0.0)), (mm(r), mm(10.0)));
        // Left neighbour 10 mm away, right neighbour from 100.
        let siblings = [b(0.0, 20.0), b(100.0, 120.0), b(134.0, 150.0)];
        let m = b(30.0, 85.0);
        // Right edge: 10 mm (the gap on its left) or 14 mm (the one beyond).
        assert_eq!(spacing_edges(&m, &siblings, true, true, true), vec![mm(86.0), mm(90.0)]);
        // The left edge moves along (from the centre): only the other gap.
        assert_eq!(spacing_edges(&m, &siblings, true, true, false), vec![mm(86.0)]);
        assert_eq!(equal_gaps(&b(30.0, 90.0), &siblings).len(), 2);
        // The left edge.
        assert_eq!(spacing_edges(&m, &siblings, true, false, true), vec![mm(34.0), mm(35.0)]);
    }

    #[test]
    fn exactly_in_the_middle_between_two() {
        let b = |l: f64, r: f64| Bounds::from_corners((mm(l), mm(0.0)), (mm(r), mm(10.0)));
        let siblings = [b(0.0, 20.0), b(80.0, 100.0)];
        let places = spacing_positions(&b(0.0, 20.0), &siblings, true);
        assert!(places.contains(&mm(40.0)), "{places:?}");
        assert_eq!(equal_gaps(&b(40.0, 60.0), &siblings).len(), 2);
    }

    #[test]
    fn in_a_spread_the_other_page_is_a_target_too() {
        let mut doc = Document::sample_pages(3);
        doc.facing_pages = true;
        // On page 3 (right of page 2): page 2's rectangle (x 20..120 mm) is
        // 210 mm further left; the spine is x = 0.
        let t = targets(&doc, 2, &[]);
        assert!(t.xs.iter().any(|l| l.at == mm(20.0 - 210.0)));
        assert!(t.xs.iter().any(|l| l.at == mm(-210.0)));
        // Page 2's own targets stay; page 1 is not in its spread.
        // (Without layout aids: the bleed lies left of the page.)
        let no_aids = AidSnap { margins: false, bleed: false, guides: false };
        let alone = targets_with(&doc, 0, &[], no_aids);
        assert!(alone.xs.iter().all(|l| l.at >= mm(0.0)));
        doc.facing_pages = false;
        assert!(targets_with(&doc, 2, &[], no_aids).xs.iter().all(|l| l.at >= mm(0.0)));
    }

    #[test]
    fn layout_aids_are_snap_targets_when_shown() {
        use document::model::{Guide, LayoutGrid};
        let mut doc = Document::sample_pages(3);
        doc.grid = LayoutGrid { columns: 3, ..LayoutGrid::default() };
        doc.pages[0].guides = vec![Guide { vertical: true, at: mm(42.0), spread: false, slant: None }];
        let all = targets(&doc, 0, &[]);
        assert!(all.xs.iter().any(|l| l.at == mm(10.0)), "left margin");
        assert!(all.xs.iter().any(|l| l.at == mm(75.0)), "second column's left edge");
        assert!(all.xs.iter().any(|l| l.at == mm(-3.0)), "bleed");
        assert!(all.xs.iter().any(|l| l.at == mm(42.0)), "guide");
        let none = targets_with(&doc, 0, &[], AidSnap { margins: false, bleed: false, guides: false });
        assert!(!none.xs.iter().any(|l| l.at == mm(42.0) || l.at == mm(-3.0) || l.at == mm(75.0)));
        // A spread guide on page 2 also counts on page 3 (210 mm further left).
        doc.facing_pages = true;
        doc.pages[1].guides = vec![Guide { vertical: true, at: mm(200.0), spread: true, slant: None }];
        assert!(targets(&doc, 2, &[]).xs.iter().any(|l| l.at == mm(-10.0)));
    }

    #[test]
    fn points_snap_onto_diagonal_guides() {
        use document::model::Guide;
        // 45 degrees through (100, 100) mm: the line x + y = 200 (y down).
        let s = Guide::at_angle(mm(100.0), mm(100.0), 45.0, false).slant.unwrap();
        let near = |a: Length, b: Length| (a - b).units().abs() <= 2;
        // Free: straight onto the line, from 0.5 mm off.
        let ((x, y), _) = onto_slant((mm(100.5), mm(100.5)), false, false, &[s], mm(1.0)).unwrap();
        assert!(near(x, mm(100.0)) && near(y, mm(100.0)), "{} {}", x.to_mm(), y.to_mm());
        // x already on a vertical line at 120: only up/down, to y = 80.
        let ((x, y), _) = onto_slant((mm(120.0), mm(80.6)), true, false, &[s], mm(1.0)).unwrap();
        assert_eq!(x, mm(120.0));
        assert!(near(y, mm(80.0)), "{}", y.to_mm());
        // Too far, or both caught: nothing.
        assert!(onto_slant((mm(110.0), mm(110.0)), false, false, &[s], mm(1.0)).is_none());
        assert!(onto_slant((mm(100.0), mm(100.0)), true, true, &[s], mm(1.0)).is_none());
        // Diagonal guides are snap targets.
        let mut doc = Document::sample_pages(1);
        doc.pages[0].guides = vec![Guide::at_angle(mm(100.0), mm(100.0), 45.0, false)];
        assert_eq!(targets(&doc, 0, &[]).slants, vec![s]);
    }
}
