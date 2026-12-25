//! Outer boxes of objects: exact for lines, true extremes for curves, and the
//! painted outline included (sharp corners reach as far as they print).
//! Shared by the layout engine and the editor.

use crate::geometry::{ellipse_segments, rect_segments};
use crate::model::{Object, ObjectKind, Segment, Style};
use crate::units::Length;
use kurbo::{BezPath, Shape};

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
pub fn outline(object: &Object) -> Option<(Vec<Segment>, &Style)> {
    outline_of(&object.kind)
}

/// Turned and mirrored shapes give their outline as it lies on the page.
pub fn outline_of(kind: &ObjectKind) -> Option<(Vec<Segment>, &Style)> {
    let (segments, style) = own_outline(kind)?;
    match crate::turn::matrix_units(kind) {
        Some(m) => Some((crate::turn::apply_segments(m, &segments), style)),
        None => Some((segments, style)),
    }
}

/// The outline of the shape's own upright geometry (not turned).
pub fn own_outline(kind: &ObjectKind) -> Option<(Vec<Segment>, &Style)> {
    match kind {
        ObjectKind::Group(_) | ObjectKind::Frame(_) | ObjectKind::Text(_) => None,
        ObjectKind::Rect(r) => Some((rect_segments(r).to_vec(), &r.style)),
        ObjectKind::Ellipse(e) => Some((ellipse_segments(e).to_vec(), &e.style)),
        ObjectKind::Path(p) => Some((p.segments.clone(), &p.style)),
    }
}

/// A text frame's box as it lies on the page (turned: the upright box around it).
fn text_box(t: &crate::text::TextFrame) -> Bounds {
    let b = Bounds { left: t.x, top: t.y, right: t.x + t.width, bottom: t.y + t.height };
    if t.turn.is_none() {
        return b;
    }
    let corners = crate::turn::turned_corners(&ObjectKind::Text(t.clone()), &b);
    let unit = |v: f64| Length::from_units(v.round() as i64);
    let (mut l, mut tp, mut r, mut bt) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in corners {
        (l, tp, r, bt) = (l.min(x), tp.min(y), r.max(x), bt.max(y));
    }
    Bounds { left: unit(l), top: unit(tp), right: unit(r), bottom: unit(bt) }
}

/// The outer box of an object's shape (outlines not included, like Figma's
/// measurements). None for an empty group or path.
pub fn bounds(object: &Object) -> Option<Bounds> {
    if object.hidden {
        return None;
    }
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
                // Outlines on chosen sides: only the sides that are on reach
                // beyond the shape.
                Some(stroke) if stroke.sides.is_some() && crate::model::box_corner(kind).is_some() => {
                    let u = |l: Length| l.units() as f64;
                    let b = kurbo::Rect::new(u(shape.left), u(shape.top), u(shape.right), u(shape.bottom));
                    let widths = stroke.side_widths().map(|w| w.map(u));
                    let bands = crate::geometry::side_bands(b, widths, stroke.place_on(&segments));
                    if bands.elements().is_empty() {
                        shape
                    } else {
                        let r = kurbo::Shape::bounding_box(&bands);
                        let unit = |v: f64| Length::from_units(v.round() as i64);
                        shape.union(Bounds { left: unit(r.x0), top: unit(r.y0), right: unit(r.x1), bottom: unit(r.y1) })
                    }
                }
                // An inside outline stays within the shape (Step 17b).
                Some(stroke) if stroke.place_on(&segments) == crate::model::StrokePlace::Inside => shape,
                Some(stroke) => stroke_bounds(&segments, &stroke)
                    .map_or(shape, |outline| shape.union(outline)),
                None => shape,
            })
        }
        (None, ObjectKind::Group(g)) => bounds_of_all(g.children.iter()),
        // A frame: its own box (outline included), even when its contents
        // stick out of it.
        (None, ObjectKind::Frame(f)) => kind_bounds(&ObjectKind::Rect(f.as_box())),
        // A text frame: its box (text spilling out of a fixed box is not part of it).
        (None, ObjectKind::Text(t)) => Some(text_box(t)),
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
        (None, ObjectKind::Frame(f)) => geometry_bounds(&ObjectKind::Rect(f.as_box())),
        // A text frame's shape is its box (no outline).
        (None, ObjectKind::Text(t)) => Some(text_box(t)),
        (None, _) => None,
    }
}

/// The painted outline as shapes, worked out in length units: it is built with the same width, corners and ends as the PDF (dashes
/// left out: the box is that of the whole line) and measured, then rounded
/// to the nearest unit. An outside outline is twice as wide here: its inner
/// half lies on the shape, which the box covers anyway.
pub(crate) fn stroke_paths(segments: &[Segment], stroke: &crate::model::Stroke) -> Vec<BezPath> {
    let u = |p: crate::model::Point| kurbo::Point::new(p.x.units() as f64, p.y.units() as f64);
    let mut path = BezPath::new();
    for segment in segments {
        match *segment {
            Segment::Move { to } => path.move_to(u(to)),
            Segment::Line { to } => path.line_to(u(to)),
            Segment::Curve { c1, c2, to } => path.curve_to(u(c1), u(c2), u(to)),
            Segment::Close => path.close_path(),
        }
    }
    let solid = crate::model::Stroke { dash: crate::model::Dash::Solid, ..*stroke };
    let style = crate::geometry::kurbo_stroke(&solid, segments, Length::UNITS_PER_POINT as f64);
    // Arrowheads (Step 17c) count too; the line stops under them.
    let arrows = crate::geometry::arrows(stroke, &path, Length::UNITS_PER_POINT as f64);
    let line = arrows.as_ref().map_or(path, |a| a.line.clone());
    let outline = kurbo::stroke(line, &style, &kurbo::StrokeOpts::default(), 0.25);
    let mut out: Vec<BezPath> = arrows.map(|a| a.heads).unwrap_or_default();
    out.push(outline);
    out.retain(|p| !p.elements().is_empty());
    out
}

fn stroke_bounds(segments: &[Segment], stroke: &crate::model::Stroke) -> Option<Bounds> {
    let r = stroke_paths(segments, stroke).iter().map(|p| p.bounding_box()).reduce(|a, b| a.union(b))?;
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
pub(crate) fn segment_bounds(segments: &[Segment]) -> Option<Bounds> {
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

