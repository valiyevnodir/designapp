//! Turning and mirroring objects (Step 16, owner's answers of 2 Dec 2026):
//! - A turned object's numbers are its OWN: W/H are its upright size
//!   (outline included), X/Y the reference point of its turned box.
//! - Turning goes round the reference point (InDesign): that point stays.
//! - Mirroring (Flip) keeps the selection's box where it is.

use crate::hit::{self, Bounds};
use crate::props::PropError;
use crate::snap::RefPoint;
use document::model::{Object, ObjectKind};
use document::turn::{self, Turn};
use document::units::Length;

/// Is the object turned or mirrored?
pub fn is_turned(o: &Object) -> bool {
    !turn::turn_of(&o.kind).is_none()
}

/// The object's own outer box (outline included), as if it were not turned.
pub fn own_outer(o: &Object) -> Option<Bounds> {
    hit::kind_bounds(&turn::unturned(&o.kind))
}

/// The object's own size (outline included): upright, even when turned.
pub fn own_size(o: &Object) -> Option<(Length, Length)> {
    if !is_turned(o) {
        return hit::bounds(o).map(|b| (b.width(), b.height()));
    }
    own_outer(o).map(|b| (b.width(), b.height()))
}

/// Where the reference point of the object's (turned) box lies on the page.
/// Mirrored objects use the point that LOOKS like it: the left edge of a
/// mirrored shape is its own right edge.
pub fn anchor(o: &Object, reference: RefPoint) -> Option<(Length, Length)> {
    let t = turn::turn_of(&o.kind);
    if t.is_none() {
        return hit::bounds(o).map(|b| reference.of(&b));
    }
    let outer = own_outer(o)?;
    let (x, y) = reference.mirrored(t.flip_x, t.flip_y).of(&outer);
    let m = turn::matrix_units(&o.kind)?;
    let p = m * kurbo::Point::new(x.units() as f64, y.units() as f64);
    Some((Length::from_units(p.x.round() as i64), Length::from_units(p.y.round() as i64)))
}

/// Move `after` so its reference point is where `before`'s was.
pub fn keep_anchor(before: &Object, after: &mut Object, reference: RefPoint) {
    if let (Some(a), Some(b)) = (anchor(before, reference), anchor(after, reference)) {
        let (dx, dy) = (a.0 - b.0, a.1 - b.1);
        if dx.units() != 0 || dy.units() != 0 {
            crate::props::translate_object(after, dx, dy);
        }
    }
}

/// A copy turned to `degrees` (counter-clockwise; flips kept), turned round
/// the reference point. None for objects that cannot turn yet.
pub fn turned_to(o: &Object, reference: RefPoint, degrees: f64) -> Option<Object> {
    let mut c = o.clone();
    let t = turn::turn_mut(&mut c.kind)?;
    *t = t.with_degrees(degrees);
    keep_anchor(o, &mut c, reference);
    Some(c)
}

/// Mirror an object (and everything inside it) across a line on the page:
/// vertical at x = `axis` (horizontal: true) or horizontal at y = `axis`, in
/// length units (may be half a unit). Exact: positions are whole or half units.
pub fn mirror(o: &mut Object, horizontal: bool, axis: f64) {
    // The middle of the own box moves to the other side of the line.
    let moved = |middle: f64| Length::from_units((2.0 * axis - 2.0 * middle).round() as i64);
    let own = turn::own_box(&o.kind);
    let zero = Length::from_units(0);
    match &mut o.kind {
        ObjectKind::Group(g) => {
            for child in &mut g.children {
                mirror(child, horizontal, axis);
            }
        }
        // A frame cannot turn yet: its box moves across, its contents mirror.
        ObjectKind::Frame(f) => {
            if let Some(b) = own {
                let (mx, my) = turn::middle(&b);
                if horizontal {
                    f.x = f.x + moved(mx);
                } else {
                    f.y = f.y + moved(my);
                }
            }
            for child in &mut f.children {
                mirror(child, horizontal, axis);
            }
        }
        _ => {
            let Some(b) = own else { return };
            let (mx, my) = turn::middle(&b);
            if let Some(t) = turn::turn_mut(&mut o.kind) {
                *t = if horizontal { t.mirrored_x() } else { t.mirrored_y() };
            }
            if horizontal {
                crate::props::translate_object(o, moved(mx), zero);
            } else {
                crate::props::translate_object(o, zero, moved(my));
            }
        }
    }
}

/// Copies of the objects mirrored as one: the box around them stays where it
/// is (Figma's Flip horizontal / vertical, Shift+H / Shift+V).
pub fn mirrored_all(objects: &[Object], horizontal: bool) -> Vec<Object> {
    let Some(b) = hit::bounds_of_all(objects.iter()) else { return objects.to_vec() };
    let (mx, my) = turn::middle(&b);
    objects
        .iter()
        .map(|o| {
            let mut c = o.clone();
            mirror(&mut c, horizontal, if horizontal { mx } else { my });
            c
        })
        .collect()
}

/// ONE turned object resized along its own width (horizontal) or height to
/// the outer size `size`, keeping the reference point of its turned box.
pub fn resized_turned(o: &Object, reference: RefPoint, horizontal: bool, size: Length) -> Result<Object, PropError> {
    let t = turn::turn_of(&o.kind);
    let upright = Object { kind: turn::unturned(&o.kind), ..o.clone() };
    let r = reference.mirrored(t.flip_x, t.flip_y);
    let mut out = crate::props::resized(std::slice::from_ref(&upright), r, horizontal, size)?.remove(0);
    if let Some(turn) = turn::turn_mut(&mut out.kind) {
        *turn = t;
    }
    keep_anchor(o, &mut out, reference);
    Ok(out)
}

/// A turned shape inside a selection that is stretched along one page axis
/// by `factor` around `origin`: its middle moves with the stretch, and its
/// own sides grow by how much the stretch acts along them (a shape cannot
/// be slanted, so this is the nearest; equal stretching is exact).
pub fn scale_turned(o: &mut Object, horizontal: bool, origin: Length, factor: f64) {
    let t = turn::turn_of(&o.kind);
    let Some(b) = turn::own_box(&o.kind) else { return };
    let (mx, my) = turn::middle(&b);
    let (c, s) = t.cos_sin();
    // How much the stretch acts along the shape's own sides.
    let along = |a: f64, b: f64| (a * a + b * b).sqrt();
    let (fu, fv) = if horizontal {
        (along(factor * c, s), along(factor * s, c))
    } else {
        (along(c, factor * s), along(s, factor * c))
    };
    let mut upright = Object { kind: turn::unturned(&o.kind), ..o.clone() };
    let mid = |v: f64| Length::from_units(v.round() as i64);
    crate::props::scale_object(&mut upright, true, mid(mx), fu);
    crate::props::scale_object(&mut upright, false, mid(my), fv);
    // The middle moves with the stretch.
    let middle = if horizontal { mx } else { my };
    let target = origin.units() as f64 + (middle - origin.units() as f64) * factor;
    let now = turn::own_box(&upright.kind).map(|b| turn::middle(&b)).unwrap_or((mx, my));
    let (dx, dy) = if horizontal { (target - now.0, my - now.1) } else { (mx - now.0, target - now.1) };
    crate::props::translate_object(&mut upright, mid(dx), mid(dy));
    if let Some(turn) = turn::turn_mut(&mut upright.kind) {
        *turn = t;
    }
    *o = upright;
}

/// The angle the selection shows: every object's own (None when something
/// that cannot turn yet is selected: groups and frames).
pub fn angles<'a>(objects: impl Iterator<Item = &'a Object>) -> Option<Vec<Turn>> {
    objects.map(|o| turn::can_turn(&o.kind).then(|| turn::turn_of(&o.kind))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::model::{BoxShape, Corner, Id, Style};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Object {
        let mut doc = document::model::Document::new();
        let id: Id = doc.new_id();
        Object::new(
            id,
            ObjectKind::Rect(BoxShape {
                x: Length::from_mm(x),
                y: Length::from_mm(y),
                width: Length::from_mm(w),
                height: Length::from_mm(h),
                corner: Corner::default(),
                style: Style::fill(document::model::Color { r: 0, g: 0, b: 0 }),
                turn: Turn::default(),
            }),
        )
    }

    #[test]
    fn turning_keeps_the_reference_point_and_the_own_size() {
        let r = rect(20.0, 30.0, 50.0, 20.0);
        let t = turned_to(&r, RefPoint::TopLeft, 90.0).unwrap();
        // The top-left corner of the turned box stays at 20, 30.
        assert_eq!(anchor(&t, RefPoint::TopLeft), Some((Length::from_mm(20.0), Length::from_mm(30.0))));
        assert_eq!(own_size(&t), Some((Length::from_mm(50.0), Length::from_mm(20.0))));
        // On the page it now stands upright: 20 wide, 50 tall, above 30.
        let b = hit::bounds(&t).unwrap();
        assert_eq!((b.width(), b.height()), (Length::from_mm(20.0), Length::from_mm(50.0)));
        assert_eq!((b.left, b.bottom), (Length::from_mm(20.0), Length::from_mm(30.0)));
    }

    #[test]
    fn mirroring_keeps_the_box_and_twice_gives_the_original() {
        let r = turned_to(&rect(20.0, 30.0, 50.0, 20.0), RefPoint::Center, 30.0).unwrap();
        let before = hit::bounds(&r).unwrap();
        let once = mirrored_all(std::slice::from_ref(&r), true);
        assert_eq!(hit::bounds(&once[0]).unwrap(), before);
        assert_eq!(turn::turn_of(&once[0].kind).angle, -30_000);
        let twice = mirrored_all(&once, true);
        assert_eq!(twice[0], r);
    }

    #[test]
    fn a_turned_shape_is_resized_along_its_own_sides() {
        let r = turned_to(&rect(20.0, 30.0, 50.0, 20.0), RefPoint::TopLeft, 30.0).unwrap();
        let a = anchor(&r, RefPoint::TopLeft).unwrap();
        let w = resized_turned(&r, RefPoint::TopLeft, true, Length::from_mm(80.0)).unwrap();
        assert_eq!(own_size(&w), Some((Length::from_mm(80.0), Length::from_mm(20.0))));
        assert_eq!(anchor(&w, RefPoint::TopLeft), Some(a));
        assert_eq!(turn::turn_of(&w.kind).angle, 30_000);
    }
}
