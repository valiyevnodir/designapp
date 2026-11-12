//! Snapping while moving: the moving selection's left edge, center and right
//! edge (and top, middle, bottom) line up with the page's edges and center
//! lines and with the edges and centers of other objects, when one is close.
//! Without a snap, the chosen reference point lands on whole millimetres.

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

    /// 0 = left, 1 = middle, 2 = right.
    fn column(self) -> usize {
        RefPoint::ALL.iter().position(|r| *r == self).unwrap_or(0) % 3
    }

    /// 0 = top, 1 = middle, 2 = bottom.
    fn row(self) -> usize {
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

fn pick(index: usize, low: Length, high: Length) -> Length {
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
}

impl Targets {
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

/// The page's edges and center lines, and the edges and centers of every object
/// on the page except the moving ones, their contents, and the groups that
/// contain them (those move along).
pub fn targets(doc: &Document, page: usize, moving: &[Id]) -> Targets {
    let mut t = Targets::default();
    let Some(page) = doc.pages.get(page) else {
        return t;
    };
    let zero = Length::from_units(0);
    t.add_box(&Bounds {
        left: zero,
        top: zero,
        right: page.width,
        bottom: page.height,
    });
    let moving: HashSet<Id> = moving.iter().copied().collect();
    collect(&page.objects, &moving, &mut t);
    t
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
    pub step: Length,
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
            .filter(|gap| gap.units().abs() <= distance.units())
            .min_by_key(|gap| gap.units().abs());
        if let Some(gap) = best {
            return raw + gap;
        }
    }
    crate::select::round_to_step(axis.reference + raw, axis.step) - axis.reference
}

/// Snap a single point (where drawing starts or ends): each coordinate goes to
/// the closest target line within `distance`, otherwise to a whole millimetre.
/// `free` (Ctrl): unchanged. Also returns the red lines for the snapped
/// coordinates, spanning the point and the objects on those lines.
pub fn snap_point(
    p: (Length, Length),
    targets: &Targets,
    distance: Length,
    free: bool,
    step: Length,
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
    let x = closest(p.0, &targets.xs).unwrap_or_else(|| crate::select::round_to_step(p.0, step));
    let y = closest(p.1, &targets.ys).unwrap_or_else(|| crate::select::round_to_step(p.1, step));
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
            step: mm(1.0),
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
            step: mm(1.0),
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
}
