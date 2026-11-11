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

/// A snap line to show while dragging: a vertical line at x, or a horizontal line at y.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guide {
    pub vertical: bool,
    pub at: Length,
}

/// The lines a moving selection can snap to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Targets {
    pub xs: Vec<Length>,
    pub ys: Vec<Length>,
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
    t.xs.extend([zero, middle(zero, page.width), page.width]);
    t.ys.extend([zero, middle(zero, page.height), page.height]);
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
                t.xs.extend([b.left, middle(b.left, b.right), b.right]);
                t.ys.extend([b.top, middle(b.top, b.bottom), b.bottom]);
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
    pub targets: &'a [Length],
}

/// The distance to move along one axis, for a mouse movement of `raw`, and the
/// line snapped to (if any).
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
) -> (Length, Option<Length>) {
    if free {
        return (raw, None);
    }
    if snapping {
        let best = axis
            .lines
            .iter()
            .flat_map(|line| {
                let moved = *line + raw;
                axis.targets.iter().map(move |t| (*t - moved, *t))
            })
            .filter(|(gap, _)| gap.units().abs() <= distance.units())
            .min_by_key(|(gap, _)| gap.units().abs());
        if let Some((gap, at)) = best {
            return (raw + gap, Some(at));
        }
    }
    (
        crate::select::round_to_mm(axis.reference + raw) - axis.reference,
        None,
    )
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
        assert!(t.xs.contains(&mm(105.0)), "page center");
        assert!(t.xs.contains(&mm(210.0)), "page right edge");
        assert!(t.xs.contains(&mm(190.0)), "the group's right edge");
        assert!(t.ys.contains(&mm(80.0)), "the triangle's bottom");
        assert!(!t.ys.contains(&mm(217.0)), "the moving rect itself");
    }

    #[test]
    fn a_moving_shape_inside_a_group_does_not_snap_to_its_own_group() {
        let doc = Document::sample();
        let group = &doc.pages[0].objects[1];
        let ellipse = group.children()[0].id;
        let t = targets(&doc, 0, &[ellipse]);
        assert!(!t.xs.contains(&mm(30.0)), "the group's left edge is the ellipse's own");
        assert!(t.xs.contains(&mm(130.0)), "the triangle next to it");
    }

    #[test]
    fn closest_line_wins_within_the_distance() {
        let targets = [mm(50.0), mm(100.0)];
        let axis = Axis {
            lines: [mm(10.0), mm(20.0), mm(30.0)],
            reference: mm(10.0),
            targets: &targets,
        };
        // Moving 19.4 mm: the left edge reaches 29.4, the right edge 49.4 (0.6 from 50).
        let (d, at) = move_along(axis, mm(19.4), false, true, mm(1.0));
        assert_eq!(d, mm(20.0));
        assert_eq!(at, Some(mm(50.0)));
        // Too far from any line: the reference point lands on a whole mm.
        let (d, at) = move_along(axis, mm(5.3), false, true, mm(1.0));
        assert_eq!(d, mm(5.0));
        assert_eq!(at, None);
        // Ctrl: exactly as far as the mouse moved.
        let (d, _) = move_along(axis, mm(19.4), true, true, mm(1.0));
        assert_eq!(d, mm(19.4));
    }

    #[test]
    fn rounding_follows_the_reference_point() {
        let axis = Axis {
            lines: [mm(10.0), mm(22.5), mm(35.0)],
            reference: mm(22.5),
            targets: &[],
        };
        // The center (22.5) moves 3.2 mm to 25.7 and lands on 26: a 3.5 mm move,
        // so the edges go to 13.5 and 38.5.
        let (d, _) = move_along(axis, mm(3.2), false, true, mm(1.0));
        assert_eq!(d, mm(3.5));
    }
}
