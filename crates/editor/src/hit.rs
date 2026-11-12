//! Where objects are: their outer boxes, and which object is under a point.
//! Points for hit-testing are page positions in PDF points (f64); boxes are exact
//! lengths.

use document::geometry::{ellipse_segments, rect_segments};
use document::model::{Object, ObjectKind, Segment, Style};
use document::units::Length;
use kurbo::{BezPath, ParamCurveNearest, Shape};

/// An outer box (left/top edges included; touching boxes count as overlapping).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub left: Length,
    pub top: Length,
    pub right: Length,
    pub bottom: Length,
}

impl Bounds {
    pub fn width(&self) -> Length {
        self.right - self.left
    }

    pub fn height(&self) -> Length {
        self.bottom - self.top
    }

    pub fn union(self, other: Bounds) -> Bounds {
        Bounds {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// Do the two boxes overlap or touch?
    pub fn touches(&self, other: &Bounds) -> bool {
        self.left <= other.right
            && other.left <= self.right
            && self.top <= other.bottom
            && other.top <= self.bottom
    }

    /// The box spanned by two corners, in any order.
    pub fn from_corners(a: (Length, Length), b: (Length, Length)) -> Bounds {
        Bounds {
            left: a.0.min(b.0),
            top: a.1.min(b.1),
            right: a.0.max(b.0),
            bottom: a.1.max(b.1),
        }
    }
}

/// The outline of a shape, or None for a group.
fn outline(object: &Object) -> Option<(Vec<Segment>, &Style)> {
    outline_of(&object.kind)
}

fn outline_of(kind: &ObjectKind) -> Option<(Vec<Segment>, &Style)> {
    match kind {
        ObjectKind::Group(_) => None,
        ObjectKind::Rect(r) => Some((rect_segments(r).to_vec(), &r.style)),
        ObjectKind::Ellipse(e) => Some((ellipse_segments(e).to_vec(), &e.style)),
        ObjectKind::Path(p) => Some((p.segments.clone(), &p.style)),
    }
}

/// The outer box of an object's shape (outlines not included, like Figma's
/// measurements). None for an empty group or path.
pub fn bounds(object: &Object) -> Option<Bounds> {
    kind_bounds(&object.kind)
}

/// The outer box of a shape that is not (yet) an object, such as a preview.
/// The outline (stroke) is part of the shape (owner's choice), so the box
/// reaches its outer edge: for a rectangle with a 1 mm outline, half a
/// millimetre beyond the rectangle on every side.
pub fn kind_bounds(kind: &ObjectKind) -> Option<Bounds> {
    match (outline_of(kind), kind) {
        (Some((segments, style)), _) => {
            let shape = segment_bounds(&segments)?;
            Some(match style.stroke.filter(|s| s.width.units() > 0) {
                Some(stroke) => stroke_bounds(&segments, stroke.width, stroke.join)
                    .map_or(shape, |outline| shape.union(outline)),
                None => shape,
            })
        }
        (None, ObjectKind::Group(g)) => bounds_of_all(g.children.iter()),
        (None, _) => None,
    }
}

/// The box of the shape's geometry only, without its outline (for example the
/// exact end points of a line).
pub fn geometry_bounds(kind: &ObjectKind) -> Option<Bounds> {
    match (outline_of(kind), kind) {
        (Some((segments, _)), _) => segment_bounds(&segments),
        (None, ObjectKind::Group(g)) => g
            .children
            .iter()
            .filter_map(|c| geometry_bounds(&c.kind))
            .reduce(Bounds::union),
        (None, _) => None,
    }
}

/// PDF's default for sharp corners (as drawn on screen and in the PDF).
const PDF_MITER_LIMIT: f64 = 10.0;

/// The box around the painted outline, worked out in length units: the outline
/// shape is built with the same corners and ends as the PDF (sharp corners,
/// flat ends) and measured, then rounded to the nearest unit.
fn stroke_bounds(segments: &[Segment], width: Length, join: document::model::Join) -> Option<Bounds> {
    let u = |p: document::model::Point| kurbo::Point::new(p.x.units() as f64, p.y.units() as f64);
    let mut path = BezPath::new();
    for segment in segments {
        match *segment {
            Segment::Move { to } => path.move_to(u(to)),
            Segment::Line { to } => path.line_to(u(to)),
            Segment::Curve { c1, c2, to } => path.curve_to(u(c1), u(c2), u(to)),
            Segment::Close => path.close_path(),
        }
    }
    let style = kurbo::Stroke::new(width.units() as f64)
        .with_join(match join {
            document::model::Join::Sharp => kurbo::Join::Miter,
            document::model::Join::Round => kurbo::Join::Round,
            document::model::Join::Cut => kurbo::Join::Bevel,
        })
        .with_miter_limit(PDF_MITER_LIMIT)
        .with_caps(kurbo::Cap::Butt);
    let outline = kurbo::stroke(path, &style, &kurbo::StrokeOpts::default(), 0.25);
    if outline.elements().is_empty() {
        return None;
    }
    let r = outline.bounding_box();
    let unit = |v: f64| Length::from_units(v.round() as i64);
    Some(Bounds {
        left: unit(r.x0),
        top: unit(r.y0),
        right: unit(r.x1),
        bottom: unit(r.y1),
    })
}

/// The box around several objects.
pub fn bounds_of_all<'a>(objects: impl Iterator<Item = &'a Object>) -> Option<Bounds> {
    objects.filter_map(bounds).reduce(Bounds::union)
}

/// Exact for lines; for curves, the true extremes are found (not just the
/// control points) and rounded to the nearest length unit.
fn segment_bounds(segments: &[Segment]) -> Option<Bounds> {
    let mut result: Option<Bounds> = None;
    let mut add = |x: i64, y: i64| {
        let (x, y) = (Length::from_units(x), Length::from_units(y));
        let point = Bounds {
            left: x,
            top: y,
            right: x,
            bottom: y,
        };
        result = Some(result.map_or(point, |b| b.union(point)));
    };
    let mut current = (0i64, 0i64);
    let mut start = current;
    for segment in segments {
        match *segment {
            Segment::Move { to } => {
                current = (to.x.units(), to.y.units());
                start = current;
                add(current.0, current.1);
            }
            Segment::Line { to } => {
                current = (to.x.units(), to.y.units());
                add(current.0, current.1);
            }
            Segment::Curve { c1, c2, to } => {
                let xs = [current.0, c1.x.units(), c2.x.units(), to.x.units()];
                let ys = [current.1, c1.y.units(), c2.y.units(), to.y.units()];
                for t in curve_extremes(xs).into_iter().chain(curve_extremes(ys)) {
                    add(cubic_at(xs, t).round() as i64, cubic_at(ys, t).round() as i64);
                }
                current = (to.x.units(), to.y.units());
                add(current.0, current.1);
            }
            Segment::Close => current = start,
        }
    }
    result
}

fn cubic_at(p: [i64; 4], t: f64) -> f64 {
    let [p0, p1, p2, p3] = p.map(|v| v as f64);
    let s = 1.0 - t;
    s * s * s * p0 + 3.0 * s * s * t * p1 + 3.0 * s * t * t * p2 + t * t * t * p3
}

/// Where (0 < t < 1) a cubic curve turns around along one axis.
fn curve_extremes(p: [i64; 4]) -> Vec<f64> {
    let [p0, p1, p2, p3] = p.map(|v| v as f64);
    // The derivative, divided by 3: a t² + b t + c.
    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
    let b = 2.0 * (p0 - 2.0 * p1 + p2);
    let c = p1 - p0;
    let mut roots = Vec::new();
    if a.abs() < 1e-9 {
        if b.abs() > 1e-9 {
            roots.push(-c / b);
        }
    } else {
        let d = b * b - 4.0 * a * c;
        if d >= 0.0 {
            let r = d.sqrt();
            roots.push((-b + r) / (2.0 * a));
            roots.push((-b - r) / (2.0 * a));
        }
    }
    roots.retain(|t| *t > 0.0 && *t < 1.0);
    roots
}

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
/// - Rectangles: anywhere in their box, or within `tolerance` of it.
/// - Lines (paths that are not closed): within twice `tolerance` (plus half
///   the outline width) of the line.
/// - Ellipses and closed paths: only painted parts: inside a fill, or within
///   `tolerance` (plus half the outline width) of the outline, on either side.
pub fn hits(object: &Object, x: f64, y: f64, tolerance: f64) -> bool {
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
    if style.fill.is_some() && path.contains(point) {
        return true;
    }
    let reach = tolerance + style.stroke.map_or(0.0, |s| s.width.to_pt() / 2.0);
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
            ObjectKind::Rect(BoxShape {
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
                        join: document::model::Join::Sharp,
                    }),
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
            ObjectKind::Path(PathShape {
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
                        join: document::model::Join::Sharp,
                    }),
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
            ObjectKind::Rect(BoxShape {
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
                        join: document::model::Join::Sharp,
                    }),
                },
            }),
        );
        let b = bounds(&framed).unwrap();
        assert_eq!(b.left, Length::from_mm(9.5));
        assert_eq!(b.top, Length::from_mm(9.5));
        assert_eq!(b.width(), Length::from_mm(101.0));
        assert_eq!(b.height(), Length::from_mm(51.0));
    }
}
