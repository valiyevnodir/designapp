//! The outlines of shapes, built in one place for every output (PDF and screen),
//! so they cannot drift apart. Points are in model coordinates (top-left origin).

use crate::model::{BoxShape, Point, Segment};
use crate::units::Length;

/// How far the Bézier control points sit from an ellipse's axis ends, as a share of
/// the radius. The standard value: four curves then match a true ellipse within 0.03 %.
const ELLIPSE_KAPPA: f64 = 0.552_284_749_8;

/// The ellipse inside a box as four Bézier curves, starting at the right end and
/// going round. Control points are rounded to whole length units, like stored values.
pub fn ellipse_segments(e: &BoxShape) -> [Segment; 6] {
    let (x, y, w, h) = (e.x.units(), e.y.units(), e.width.units(), e.height.units());
    let (cx, cy) = (x + w / 2, y + h / 2);
    let (left, right, top, bottom) = (x, x + w, y, y + h);
    let kx = ((w as f64 / 2.0) * ELLIPSE_KAPPA).round() as i64;
    let ky = ((h as f64 / 2.0) * ELLIPSE_KAPPA).round() as i64;
    let p = |px: i64, py: i64| Point {
        x: Length::from_units(px),
        y: Length::from_units(py),
    };
    let curve = |c1, c2, to| Segment::Curve { c1, c2, to };
    [
        Segment::Move { to: p(right, cy) },
        curve(p(right, cy + ky), p(cx + kx, bottom), p(cx, bottom)),
        curve(p(cx - kx, bottom), p(left, cy + ky), p(left, cy)),
        curve(p(left, cy - ky), p(cx - kx, top), p(cx, top)),
        curve(p(cx + kx, top), p(right, cy - ky), p(right, cy)),
        Segment::Close,
    ]
}

/// A rectangle as a closed path, clockwise from the top-left corner.
pub fn rect_segments(r: &BoxShape) -> [Segment; 5] {
    let (left, top) = (r.x, r.y);
    let (right, bottom) = (r.x + r.width, r.y + r.height);
    [
        Segment::Move { to: Point { x: left, y: top } },
        Segment::Line { to: Point { x: right, y: top } },
        Segment::Line { to: Point { x: right, y: bottom } },
        Segment::Line { to: Point { x: left, y: bottom } },
        Segment::Close,
    ]
}
