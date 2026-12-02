//! The outlines of shapes, built in one place for every output (PDF and screen),
//! so they cannot drift apart. Points are in model coordinates (top-left origin).

use crate::model::{BoxShape, Join, Point, Segment};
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

/// A rectangle as a closed path, clockwise from the top-left. Rounded corners
/// are quarter circles (each one Bézier curve, the same 0.03 % match as the
/// ellipse); cut corners are straight. The corner size is limited to half
/// the shorter side.
pub fn rect_segments(r: &BoxShape) -> Vec<Segment> {
    let (left, top) = (r.x, r.y);
    let (right, bottom) = (r.x + r.width, r.y + r.height);
    let p = |x: Length, y: Length| Point { x, y };
    if r.corner.is_sharp() {
        return vec![
            Segment::Move { to: p(left, top) },
            Segment::Line { to: p(right, top) },
            Segment::Line { to: p(right, bottom) },
            Segment::Line { to: p(left, bottom) },
            Segment::Close,
        ];
    }
    let limit = r.width.units().min(r.height.units()) / 2;
    let c = Length::from_units(r.corner.size.units().clamp(0, limit));
    let round = r.corner.kind == Join::Round;
    let k = Length::from_units((c.units() as f64 * ELLIPSE_KAPPA).round() as i64);
    // Each corner: from the point on one edge to the point on the next edge.
    // (start, end, first control point, second control point)
    let corners = [
        (p(right - c, top), p(right, top + c), p(right - c + k, top), p(right, top + c - k)),
        (p(right, bottom - c), p(right - c, bottom), p(right, bottom - c + k), p(right - c + k, bottom)),
        (p(left + c, bottom), p(left, bottom - c), p(left + c - k, bottom), p(left, bottom - c + k)),
        (p(left, top + c), p(left + c, top), p(left, top + c - k), p(left + c - k, top)),
    ];
    let mut out = vec![Segment::Move { to: p(left + c, top) }];
    for (start, end, c1, c2) in corners {
        out.push(Segment::Line { to: start });
        out.push(if round {
            Segment::Curve { c1, c2, to: end }
        } else {
            Segment::Line { to: end }
        });
    }
    out.push(Segment::Close);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Corner, Style};

    fn rect(kind: Join, size_mm: f64) -> BoxShape {
        BoxShape { turn: Default::default(),
            x: Length::from_mm(0.0),
            y: Length::from_mm(0.0),
            width: Length::from_mm(40.0),
            height: Length::from_mm(20.0),
            corner: Corner { kind, size: Length::from_mm(size_mm) },
            style: Style { fill: None, stroke: None, image: None },
        }
    }

    #[test]
    fn sharp_rectangles_are_four_lines() {
        assert_eq!(rect_segments(&rect(Join::Sharp, 5.0)).len(), 5);
        assert_eq!(rect_segments(&rect(Join::Round, 0.0)).len(), 5);
    }

    #[test]
    fn rounded_and_cut_corners() {
        let round = rect_segments(&rect(Join::Round, 5.0));
        assert_eq!(round.iter().filter(|s| matches!(s, Segment::Curve { .. })).count(), 4);
        assert_eq!(round[0], Segment::Move { to: Point::mm(5.0, 0.0) });
        let cut = rect_segments(&rect(Join::Cut, 5.0));
        assert!(cut.iter().all(|s| !matches!(s, Segment::Curve { .. })));
        assert_eq!(cut.len(), 10);
    }

    #[test]
    fn corners_are_at_most_half_the_short_side() {
        let big = rect_segments(&rect(Join::Round, 50.0));
        // The 20 mm high rectangle allows at most 10 mm.
        assert_eq!(big[0], Segment::Move { to: Point::mm(10.0, 0.0) });
    }
}
