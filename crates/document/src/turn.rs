//! Rotation and flipping (Step 16). A shape keeps its own, upright geometry
//! (x, y, width, height or path points) and a `Turn`: first mirrored (flip),
//! then turned by `angle`, both around the middle of that upright geometry
//! (its "own box", outline not included). The middle stays where it is, so
//! turning never moves a shape by itself; the editor moves it afterwards so
//! the user's reference point stays put.
//!
//! Angles are thousandths of a degree, counter-clockwise as seen on the page
//! (like diagonal guides, InDesign and Figma), kept in -179.999..180 degrees.

use crate::bounds::Bounds;
use crate::model::{ObjectKind, Point, Segment};
use crate::units::Length;
use kurbo::Affine;
use serde::{Deserialize, Serialize};

/// One whole degree in `Turn::angle` units.
pub const DEGREE: i64 = 1000;
const HALF: i64 = 180 * DEGREE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Turn {
    /// Thousandths of a degree, counter-clockwise, in (-180000, 180000].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angle: i64,
    /// Mirrored left to right (before turning).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_x: bool,
    /// Mirrored top to bottom (before turning).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_y: bool,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// An angle brought into (-180, 180] degrees.
pub fn normalize(angle: i64) -> i64 {
    let a = angle.rem_euclid(2 * HALF);
    if a > HALF { a - 2 * HALF } else { a }
}

impl Turn {
    /// Nothing turned or mirrored (then nothing is saved).
    pub fn is_none(&self) -> bool {
        *self == Turn::default()
    }

    pub fn degrees(&self) -> f64 {
        self.angle as f64 / DEGREE as f64
    }

    /// A turn by `degrees` (rounded to 1/1000 degree), flips kept.
    pub fn with_degrees(self, degrees: f64) -> Turn {
        Turn { angle: normalize((degrees * DEGREE as f64).round() as i64), ..self }
    }

    /// Straight edges stay straight (a multiple of 90 degrees).
    pub fn is_upright(&self) -> bool {
        self.angle.rem_euclid(90 * DEGREE) == 0
    }

    /// Mirrored left to right as seen on the page: the angle goes the other
    /// way round and the shape's own flip changes (H R(a) F = R(-a) H F).
    pub fn mirrored_x(self) -> Turn {
        Turn { angle: normalize(-self.angle), flip_x: !self.flip_x, flip_y: self.flip_y }
    }

    /// Mirrored top to bottom as seen on the page.
    pub fn mirrored_y(self) -> Turn {
        Turn { angle: normalize(-self.angle), flip_x: self.flip_x, flip_y: !self.flip_y }
    }

    /// Cosine and sine, exact at multiples of 90 degrees.
    pub fn cos_sin(&self) -> (f64, f64) {
        match self.angle {
            0 => (1.0, 0.0),
            a if a == 90 * DEGREE => (0.0, 1.0),
            a if a == HALF => (-1.0, 0.0),
            a if a == -90 * DEGREE => (0.0, -1.0),
            a => {
                let r = (a as f64 / DEGREE as f64).to_radians();
                (r.cos(), r.sin())
            }
        }
    }

    /// The matrix around `center` (any unit, y down): mirror, then turn
    /// counter-clockwise as seen on the page.
    pub fn matrix(&self, center: (f64, f64)) -> Affine {
        let (c, s) = self.cos_sin();
        let fx = if self.flip_x { -1.0 } else { 1.0 };
        let fy = if self.flip_y { -1.0 } else { 1.0 };
        // y points down, so counter-clockwise on the page is x' = c x + s y,
        // y' = -s x + c y.
        let turn = Affine::new([c, -s, s, c, 0.0, 0.0]);
        Affine::translate(center) * turn * Affine::scale_non_uniform(fx, fy) * Affine::translate((-center.0, -center.1))
    }
}

/// The shape's turn (none for groups and frames).
pub fn turn_of(kind: &ObjectKind) -> Turn {
    match kind {
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => b.turn,
        ObjectKind::Path(p) => p.turn,
        ObjectKind::Text(t) => t.turn,
        ObjectKind::Group(_) | ObjectKind::Frame(_) => Turn::default(),
    }
}

/// The shape's turn, to change it (None: groups and frames cannot turn yet).
pub fn turn_mut(kind: &mut ObjectKind) -> Option<&mut Turn> {
    match kind {
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => Some(&mut b.turn),
        ObjectKind::Path(p) => Some(&mut p.turn),
        ObjectKind::Text(t) => Some(&mut t.turn),
        ObjectKind::Group(_) | ObjectKind::Frame(_) => None,
    }
}

/// Can this object be turned (in this step: shapes and text frames)?
pub fn can_turn(kind: &ObjectKind) -> bool {
    matches!(kind, ObjectKind::Rect(_) | ObjectKind::Ellipse(_) | ObjectKind::Path(_) | ObjectKind::Text(_))
}

/// The shape's own upright geometry box, as if it were not turned (outline
/// not included). The turn goes round its middle.
pub fn own_box(kind: &ObjectKind) -> Option<Bounds> {
    match kind {
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => Some(Bounds { left: b.x, top: b.y, right: b.x + b.width, bottom: b.y + b.height }),
        ObjectKind::Path(p) => crate::bounds::segment_bounds(&p.segments),
        ObjectKind::Text(t) => Some(Bounds { left: t.x, top: t.y, right: t.x + t.width, bottom: t.y + t.height }),
        ObjectKind::Frame(f) => Some(Bounds { left: f.x, top: f.y, right: f.x + f.width, bottom: f.y + f.height }),
        ObjectKind::Group(_) => crate::bounds::geometry_bounds(kind),
    }
}

/// The middle of a box, in length units (may be half a unit).
pub fn middle(b: &Bounds) -> (f64, f64) {
    ((b.left.units() + b.right.units()) as f64 / 2.0, (b.top.units() + b.bottom.units()) as f64 / 2.0)
}

/// The shape's turn as a matrix in length units, or None when it is not
/// turned or mirrored.
pub fn matrix_units(kind: &ObjectKind) -> Option<Affine> {
    let turn = turn_of(kind);
    if turn.is_none() {
        return None;
    }
    Some(turn.matrix(middle(&own_box(kind)?)))
}

/// The same matrix in points (for drawing and hit testing).
pub fn matrix_pt(kind: &ObjectKind) -> Option<Affine> {
    let turn = turn_of(kind);
    if turn.is_none() {
        return None;
    }
    let (cx, cy) = middle(&own_box(kind)?);
    let pt = |u: f64| Length::from_units(1).to_pt() * u;
    Some(turn.matrix((pt(cx), pt(cy))))
}

/// A point in length units through a matrix, rounded to whole units.
pub fn apply_point(m: Affine, p: Point) -> Point {
    let q = m * kurbo::Point::new(p.x.units() as f64, p.y.units() as f64);
    Point { x: Length::from_units(q.x.round() as i64), y: Length::from_units(q.y.round() as i64) }
}

/// Segments through a matrix (length units, rounded to whole units).
pub fn apply_segments(m: Affine, segments: &[Segment]) -> Vec<Segment> {
    segments
        .iter()
        .map(|s| match *s {
            Segment::Move { to } => Segment::Move { to: apply_point(m, to) },
            Segment::Line { to } => Segment::Line { to: apply_point(m, to) },
            Segment::Curve { c1, c2, to } => Segment::Curve { c1: apply_point(m, c1), c2: apply_point(m, c2), to: apply_point(m, to) },
            Segment::Close => Segment::Close,
        })
        .collect()
}

/// The four corners of a box through the shape's turn (top-left, top-right,
/// bottom-right, bottom-left of the box), in length units.
pub fn turned_corners(kind: &ObjectKind, b: &Bounds) -> [(f64, f64); 4] {
    let corners = [(b.left, b.top), (b.right, b.top), (b.right, b.bottom), (b.left, b.bottom)]
        .map(|(x, y)| (x.units() as f64, y.units() as f64));
    match matrix_units(kind) {
        None => corners,
        Some(m) => corners.map(|(x, y)| {
            let p = m * kurbo::Point::new(x, y);
            (p.x, p.y)
        }),
    }
}

/// The same shape without its turn (its own upright geometry).
pub fn unturned(kind: &ObjectKind) -> ObjectKind {
    let mut k = kind.clone();
    if let Some(t) = turn_mut(&mut k) {
        *t = Turn::default();
    }
    k
}

/// Turn an object (and everything inside it) by `delta` (1/1000 degree,
/// counter-clockwise) round `pivot` (length units): a shape's own turn grows
/// and its middle goes round the pivot; a group's shapes do, and the group
/// remembers the angle; a frame's box turns too (its contents like a
/// group's).
pub fn turn_object(o: &mut crate::model::Object, delta: i64, pivot: (f64, f64)) {
    if delta == 0 {
        return;
    }
    let m = Turn { angle: normalize(delta), ..Turn::default() }.matrix(pivot);
    let r = |v: f64| Length::from_units(v.round() as i64);
    match &mut o.kind {
        ObjectKind::Group(g) => {
            for child in &mut g.children {
                turn_object(child, delta, pivot);
            }
            g.angle = normalize(g.angle + delta);
        }
        ObjectKind::Frame(f) => {
            for child in &mut f.children {
                turn_object(child, delta, pivot);
            }
            f.turn.angle = normalize(f.turn.angle + delta);
            // The box: its middle goes round the pivot.
            let (cx, cy) = ((f.x.units() as f64) + f.width.units() as f64 / 2.0, (f.y.units() as f64) + f.height.units() as f64 / 2.0);
            let c = m * kurbo::Point::new(cx, cy);
            f.x = f.x + r(c.x - cx);
            f.y = f.y + r(c.y - cy);
        }
        kind => {
            let Some(b) = own_box(kind) else { return };
            let (cx, cy) = middle(&b);
            if let Some(t) = turn_mut(kind) {
                t.angle = normalize(t.angle + delta);
            }
            let c = m * kurbo::Point::new(cx, cy);
            crate::edit::translate_object(o, r(c.x - cx), r(c.y - cy));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_stay_between_minus_and_plus_half_a_turn() {
        assert_eq!(normalize(190 * DEGREE), -170 * DEGREE);
        assert_eq!(normalize(-180 * DEGREE), 180 * DEGREE);
        assert_eq!(normalize(360 * DEGREE), 0);
        assert_eq!(Turn::default().with_degrees(-450.0).angle, -90 * DEGREE);
    }

    #[test]
    fn a_quarter_turn_counter_clockwise_points_right_to_up() {
        let m = Turn { angle: 90 * DEGREE, ..Default::default() }.matrix((0.0, 0.0));
        let p = m * kurbo::Point::new(1.0, 0.0);
        // y points down: "up" is negative y.
        assert_eq!((p.x, p.y), (0.0, -1.0));
    }

    #[test]
    fn mirroring_a_turned_shape_on_the_page_matches_its_matrix() {
        let t = Turn { angle: 30 * DEGREE, flip_x: false, flip_y: true };
        let page_h = Affine::scale_non_uniform(-1.0, 1.0);
        let page_v = Affine::scale_non_uniform(1.0, -1.0);
        let close = |a: Affine, b: Affine| a.as_coeffs().iter().zip(b.as_coeffs()).all(|(x, y)| (x - y).abs() < 1e-12);
        assert!(close(page_h * t.matrix((0.0, 0.0)), t.mirrored_x().matrix((0.0, 0.0))));
        assert!(close(page_v * t.matrix((0.0, 0.0)), t.mirrored_y().matrix((0.0, 0.0))));
    }
}
