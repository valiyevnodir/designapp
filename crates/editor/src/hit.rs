//! Where objects are: their outer boxes, and which object is under a point.
//! Points for hit-testing are page positions in PDF points (f64); boxes are exact
//! lengths.

pub use document::bounds::{bounds, bounds_of_all, geometry_bounds, kind_bounds, Bounds};
use document::bounds::outline;
use document::model::{Object, ObjectKind, Segment};
use kurbo::{BezPath, ParamCurveNearest, Shape};

/// The outline in PDF points, for geometry tests.
fn kurbo_path(segments: &[Segment]) -> BezPath {
    let pt = |p: document::model::Point| kurbo::Point::new(p.x.to_pt(), p.y.to_pt());
    let mut path = BezPath::new();
    for segment in segments {
        match *segment {
            Segment::Move { to } => path.move_to(pt(to)),
            Segment::Line { to } => path.line_to(pt(to)),
            Segment::Curve { c1, c2, to } => path.curve_to(pt(c1), pt(c2), pt(to)),
            Segment::Close => path.close_path(),
        }
    }
    path
}

/// Lines (paths that are not closed) can be clicked this many times further away
/// than other outlines: 8 window pixels with the window's 4 (owner's choice;
/// a whole-box rule made long diagonal lines catch clicks meant for others).
const LINE_REACH_FACTOR: f64 = 2.0;

/// Is the page point (x, y) on the object? Everything in PDF points.
/// - Hidden and locked objects: never (Step 17a).
/// - Rectangles: anywhere in their box, or within `tolerance` of it.
/// - Lines (paths that are not closed): within twice `tolerance` (plus half
///   the outline width) of the line.
/// - Ellipses and closed paths: only painted parts: inside a fill, or within
///   `tolerance` (plus half the outline width) of the outline, on either side.
pub fn hits(object: &Object, x: f64, y: f64, tolerance: f64) -> bool {
    // Hidden and locked objects (and their contents) are never clicked.
    if object.hidden || object.locked {
        return false;
    }
    // A turned rectangle or text frame: the point is taken into the shape's
    // own upright space (turning keeps distances, so the tolerance holds).
    if matches!(object.kind, ObjectKind::Rect(_) | ObjectKind::Text(_)) {
        if let Some(m) = document::turn::matrix_pt(&object.kind) {
            let p = m.inverse() * kurbo::Point::new(x, y);
            let upright = Object::new(object.id, document::turn::unturned(&object.kind));
            return hits(&upright, p.x, p.y, tolerance);
        }
    }
    // A frame: anywhere in its box (like a rectangle), or on its contents.
    if let ObjectKind::Frame(f) = &object.kind {
        let own = Object::new(object.id, ObjectKind::Rect(f.as_box()));
        return hits(&own, x, y, tolerance) || f.children.iter().any(|c| hits(c, x, y, tolerance));
    }
    // A text frame: anywhere in its box, like a rectangle, and also on its
    // text where it spills out of a fixed box.
    if let ObjectKind::Text(t) = &object.kind {
        let (left, top, right, bottom) = document::text::text_area(t);
        return x >= left - tolerance && x <= right + tolerance && y >= top - tolerance && y <= bottom + tolerance;
    }
    let Some((segments, style)) = outline(object) else {
        return object.children().iter().any(|c| hits(c, x, y, tolerance));
    };
    let is_line = matches!(&object.kind, ObjectKind::Path(p)
        if !p.segments.iter().any(|s| matches!(s, Segment::Close)));
    let tolerance = if is_line {
        tolerance * LINE_REACH_FACTOR
    } else {
        tolerance
    };
    if matches!(object.kind, ObjectKind::Rect(_)) {
        // The box already includes the outline.
        let reach = tolerance;
        return bounds(object).is_some_and(|b| {
            x >= b.left.to_pt() - reach
                && x <= b.right.to_pt() + reach
                && y >= b.top.to_pt() - reach
                && y <= b.bottom.to_pt() + reach
        });
    }
    let path = kurbo_path(&segments);
    let point = kurbo::Point::new(x, y);
    if (style.fill.is_some() || style.image.is_some()) && path.contains(point) {
        return true;
    }
    // How far the painted outline reaches from the edge (inside or
    // outside: its whole width on that side).
    // Arrowheads (Step 17c) are hit anywhere on them.
    if let Some(arrows) = style.stroke.and_then(|s| document::geometry::arrows(&s, &path, 1.0)) {
        if arrows.heads.iter().any(|h| kurbo::Shape::contains(h, point)) {
            return true;
        }
    }
    let reach = tolerance + style.stroke.map_or(0.0, |s| s.drawn_width(&segments).to_pt() / 2.0);
    let near_outline = path
        .segments()
        .any(|seg| seg.nearest(point, 1e-6).distance_sq.sqrt() <= reach);
    near_outline
}

/// The top-most of `objects` under the point (the last one drawn wins).
pub fn top_most(objects: &[Object], x: f64, y: f64, tolerance: f64) -> Option<&Object> {
    objects.iter().rev().find(|o| hits(o, x, y, tolerance))
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::model::Style;
    use document::units::Length;
    use document::model::{BoxShape, Color, Document};

    fn mm(v: f64) -> f64 {
        Length::from_mm(v).to_pt()
    }

    /// The sample page: rect (20,217 100x50 mm, filled), group of an ellipse
    /// (30,30 80x50 mm) and a filled, outlined triangle, and an outline-only curve.
    fn sample() -> Document {
        Document::sample()
    }

    #[test]
    fn boxes_of_shapes_and_groups() {
        let doc = sample();
        let objects = &doc.pages[0].objects;
        let rect = bounds(&objects[0]).unwrap();
        assert_eq!(rect.left, Length::from_mm(20.0));
        assert_eq!(rect.width(), Length::from_mm(100.0));
        let group = geometry_bounds(&objects[1].kind).unwrap();
        assert_eq!(group.left, Length::from_mm(30.0));
        assert_eq!(group.right, Length::from_mm(190.0));
        assert_eq!(group.top, Length::from_mm(30.0));
        assert_eq!(group.bottom, Length::from_mm(80.0));
        // The triangle's 1 pt outline (sharp corners) reaches a little further.
        let outer = bounds(&objects[1]).unwrap();
        assert!(outer.right > group.right && outer.right < Length::from_mm(192.0));
    }

    #[test]
    fn curve_box_uses_the_true_extremes_not_the_control_points() {
        let doc = sample();
        let curve = geometry_bounds(&doc.pages[0].objects[2].kind).unwrap();
        // Control points reach y 90 and 150 mm; the curve itself stays closer to 120.
        assert!(curve.top > Length::from_mm(90.0) && curve.top < Length::from_mm(120.0));
        assert!(curve.bottom < Length::from_mm(150.0) && curve.bottom > Length::from_mm(120.0));
        assert_eq!(curve.left, Length::from_mm(20.0));
        assert_eq!(curve.right, Length::from_mm(190.0));
    }

    #[test]
    fn clicks_hit_fills_and_near_outlines() {
        let doc = sample();
        let o = &doc.pages[0].objects;
        let tol = 1.0; // pt
        assert!(hits(&o[0], mm(70.0), mm(240.0), tol), "inside the filled rect");
        assert!(!hits(&o[0], mm(70.0), mm(200.0), tol), "above it");
        assert!(hits(&o[2], mm(20.0), mm(120.0) + 1.9, tol), "near the curve's end (twice the reach)");
        assert!(!hits(&o[2], mm(100.0), mm(115.0), tol), "inside its box but away from the line");
        assert!(!hits(&o[2], mm(20.0), mm(125.0), tol), "5 mm away from it");
        assert!(hits(&o[1], mm(70.0), mm(55.0), tol), "the group's ellipse");
        assert!(!hits(&o[1], mm(115.0), mm(75.0), tol), "between the group's shapes");
    }

    #[test]
    fn unfilled_rectangles_are_hit_anywhere_in_their_box() {
        let mut doc = Document::new();
        let id = doc.new_id();
        let frame = Object::new(
            id,
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: Length::from_mm(10.0),
                y: Length::from_mm(10.0),
                width: Length::from_mm(50.0),
                height: Length::from_mm(50.0),
                corner: document::model::Corner::default(),
                style: Style {
                    fill: None,
                    stroke: Some(document::model::Stroke {
                        color: Color { r: 0, g: 0, b: 0 },
                        width: Length::from_pt(1.0),
                        join: document::model::Join::Sharp, ..Default::default()
                    }),
                    image: None,
                },
            }),
        );
        let tol = 4.0; // pt
        assert!(hits(&frame, mm(35.0), mm(35.0), tol), "empty middle");
        assert!(hits(&frame, mm(10.0), mm(35.0), tol), "on the edge");
        assert!(hits(&frame, mm(10.0) - 4.4, mm(35.0), tol), "just outside the edge");
        assert!(!hits(&frame, mm(10.0) - 5.0, mm(35.0), tol), "further outside");
    }

    #[test]
    fn the_top_most_object_wins() {
        let doc = sample();
        let o = &doc.pages[0].objects;
        let hit = top_most(o, mm(70.0), mm(240.0), 1.0).unwrap();
        assert_eq!(hit.id, o[0].id);
        assert!(top_most(o, mm(5.0), mm(5.0), 1.0).is_none());
    }

    #[test]
    fn touching_boxes() {
        let a = Bounds::from_corners(
            (Length::from_mm(0.0), Length::from_mm(0.0)),
            (Length::from_mm(10.0), Length::from_mm(10.0)),
        );
        let b = Bounds::from_corners(
            (Length::from_mm(10.0), Length::from_mm(5.0)),
            (Length::from_mm(20.0), Length::from_mm(6.0)),
        );
        let c = Bounds::from_corners(
            (Length::from_mm(11.0), Length::from_mm(5.0)),
            (Length::from_mm(20.0), Length::from_mm(6.0)),
        );
        assert!(a.touches(&b));
        assert!(!a.touches(&c));
    }

    #[test]
    fn closed_unfilled_shapes_are_still_hit_only_at_their_outline() {
        use document::model::{PathShape, Point};
        let mut doc = Document::new();
        let id = doc.new_id();
        let triangle = Object::new(
            id,
            ObjectKind::Path(PathShape { turn: Default::default(),
                segments: vec![
                    Segment::Move { to: Point::mm(0.0, 100.0) },
                    Segment::Line { to: Point::mm(50.0, 0.0) },
                    Segment::Line { to: Point::mm(100.0, 100.0) },
                    Segment::Close,
                ],
                style: Style {
                    fill: None,
                    stroke: Some(document::model::Stroke {
                        color: Color { r: 0, g: 0, b: 0 },
                        width: Length::from_pt(1.0),
                        join: document::model::Join::Sharp, ..Default::default()
                    }),
                    image: None,
                },
            }),
        );
        assert!(!hits(&triangle, mm(50.0), mm(70.0), 1.0), "empty middle");
        assert!(hits(&triangle, mm(50.0), mm(100.0), 1.0), "on the bottom edge");
    }

    #[test]
    fn the_outline_is_part_of_the_box() {
        let mut doc = Document::new();
        let id = doc.new_id();
        let framed = Object::new(
            id,
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: Length::from_mm(10.0),
                y: Length::from_mm(10.0),
                width: Length::from_mm(100.0),
                height: Length::from_mm(50.0),
                corner: document::model::Corner::default(),
                style: Style {
                    fill: None,
                    stroke: Some(document::model::Stroke {
                        color: Color { r: 0, g: 0, b: 0 },
                        width: Length::from_mm(1.0),
                        join: document::model::Join::Sharp, ..Default::default()
                    }),
                    image: None,
                },
            }),
        );
        let b = bounds(&framed).unwrap();
        assert_eq!(b.left, Length::from_mm(9.5));
        assert_eq!(b.top, Length::from_mm(9.5));
        assert_eq!(b.width(), Length::from_mm(101.0));
        assert_eq!(b.height(), Length::from_mm(51.0));
    }

    #[test]
    fn a_turned_rectangle_is_hit_only_where_it_lies() {
        let mut doc = sample();
        let o = &mut doc.pages[0].objects[0]; // 20,217 100 x 50 mm
        if let ObjectKind::Rect(b) = &mut o.kind {
            b.turn = document::turn::Turn { angle: 90 * document::turn::DEGREE, ..Default::default() };
        }
        let o = &doc.pages[0].objects[0];
        // Upright now: 50 wide, 100 tall around the middle (70, 242).
        assert!(hits(o, mm(70.0), mm(200.0), 0.5));
        assert!(!hits(o, mm(30.0), mm(242.0), 0.5));
        let b = bounds(o).unwrap();
        assert_eq!((b.width(), b.height()), (Length::from_mm(50.0), Length::from_mm(100.0)));
    }
}
