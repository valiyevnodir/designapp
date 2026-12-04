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

/// An object's own space: its own upright copy, and how that copy lies on
/// the page. A turned or mirrored shape's own space is its shape without the
/// turn; a turned GROUP's is the group turned back upright round the middle
/// of the box around it (its shapes carry the real turn, the group only
/// remembers the angle).
#[derive(Debug, Clone, PartialEq)]
pub struct Own {
    /// The object in its own space (upright, not mirrored).
    pub local: Object,
    /// Its own space to the page (length units).
    pub matrix: kurbo::Affine,
    /// A shape's own flips (left-right, top-bottom); groups: none.
    pub flips: (bool, bool),
    /// The angle (1/1000 degree).
    pub angle: i64,
}

/// The object's own space, when it is turned or mirrored (None otherwise,
/// and for what cannot turn yet: frames, groups holding frames).
pub fn own(o: &Object) -> Option<Own> {
    match &o.kind {
        ObjectKind::Group(g) if g.angle != 0 && can_turn(o) => {
            let b = hit::bounds(o)?;
            let pivot = turn::middle(&b);
            let mut local = o.clone();
            turn_round(&mut local, -g.angle, pivot);
            if let ObjectKind::Group(lg) = &mut local.kind {
                lg.angle = 0;
            }
            let matrix = Turn { angle: g.angle, ..Turn::default() }.matrix(pivot);
            Some(Own { local, matrix, flips: (false, false), angle: g.angle })
        }
        // A turned frame: turned back upright round the middle of its box
        // (its box keeps its own mirroring; the contents carry theirs).
        ObjectKind::Frame(f) if f.turn.angle != 0 && can_turn(o) => {
            let b = turn::own_box(&o.kind)?;
            let pivot = turn::middle(&b);
            let angle = f.turn.angle;
            let mut local = o.clone();
            turn_round(&mut local, -angle, pivot);
            let matrix = Turn { angle, ..Turn::default() }.matrix(pivot);
            Some(Own { local, matrix, flips: (false, false), angle })
        }
        ObjectKind::Frame(_) => None,
        _ => {
            let t = turn::turn_of(&o.kind);
            if t.is_none() {
                return None;
            }
            Some(Own {
                local: Object { kind: turn::unturned(&o.kind), ..o.clone() },
                matrix: turn::matrix_units(&o.kind)?,
                flips: (t.flip_x, t.flip_y),
                angle: t.angle,
            })
        }
    }
}

/// A matrix in length units as the same matrix in points.
pub fn in_points(m: kurbo::Affine) -> kurbo::Affine {
    let pt = Length::from_units(1).to_pt();
    kurbo::Affine::scale(pt) * m * kurbo::Affine::scale(1.0 / pt)
}

/// How a changed own-space copy (`local`, made from `own`) will lie on the
/// page once turned back (`back`): a shape turns round its own (new) middle,
/// a group round the point its own space was made round.
pub fn placed(own: &Own, local: &Object) -> kurbo::Affine {
    match &local.kind {
        ObjectKind::Group(_) | ObjectKind::Frame(_) => own.matrix,
        _ => {
            let l = turn::turn_of(&local.kind);
            let t = Turn { angle: own.angle, flip_x: own.flips.0 ^ l.flip_x, flip_y: own.flips.1 ^ l.flip_y };
            turn::own_box(&local.kind).map_or(kurbo::Affine::IDENTITY, |b| t.matrix(turn::middle(&b)))
        }
    }
}

/// A changed own-space copy turned back as the object (see `placed`). A
/// shape's own flips (mirrored in its own space) join its turn.
pub fn back(own: &Own, mut local: Object) -> Object {
    match &mut local.kind {
        ObjectKind::Group(_) | ObjectKind::Frame(_) => {
            // Turned round the same point as `own.matrix` turns round.
            turn_round(&mut local, own.angle, fixed_point(own.matrix));
            if let ObjectKind::Group(g) = &mut local.kind {
                g.angle = own.angle;
            }
            local
        }
        kind => {
            let l = turn::turn_of(kind);
            if let Some(t) = turn::turn_mut(kind) {
                *t = Turn { angle: own.angle, flip_x: own.flips.0 ^ l.flip_x, flip_y: own.flips.1 ^ l.flip_y };
            }
            local
        }
    }
}

/// The point a turn matrix turns round (it stays where it is).
fn fixed_point(m: kurbo::Affine) -> (f64, f64) {
    // m p = A p + t = p  ->  (I - A) p = t
    let [a, b, c, d, e, f] = m.as_coeffs();
    let (a, b, c, d) = (1.0 - a, -b, -c, 1.0 - d);
    let det = a * d - b * c;
    if det.abs() < 1e-12 {
        return (0.0, 0.0);
    }
    ((d * e - c * f) / det, (a * f - b * e) / det)
}

/// Is the object turned or mirrored (a shape), or turned (a group)?
pub fn is_turned(o: &Object) -> bool {
    match &o.kind {
        ObjectKind::Group(g) => g.angle != 0,
        ObjectKind::Frame(f) => f.turn.angle != 0,
        _ => !turn::turn_of(&o.kind).is_none(),
    }
}

/// Can the object turn? Everything can (shapes, text, groups, frames).
pub fn can_turn(o: &Object) -> bool {
    match &o.kind {
        ObjectKind::Group(g) => g.children.iter().all(can_turn),
        ObjectKind::Frame(f) => f.children.iter().all(can_turn),
        _ => true,
    }
}

/// The object's angle (1/1000 degree), None when it cannot turn.
pub fn angle_of(o: &Object) -> Option<i64> {
    if !can_turn(o) {
        return None;
    }
    Some(match &o.kind {
        ObjectKind::Group(g) => g.angle,
        ObjectKind::Frame(f) => f.turn.angle,
        kind => turn::turn_of(kind).angle,
    })
}

/// Turn an object (and everything inside it) by `delta` (1/1000 degree,
/// counter-clockwise) round `pivot` (length units): a shape's own turn grows
/// and its middle goes round the pivot; a group's shapes do, and the group
/// remembers the angle; a frame's box turns too.
pub fn turn_round(o: &mut Object, delta: i64, pivot: (f64, f64)) {
    turn::turn_object(o, delta, pivot);
}

/// The object's own outer box (outline included), in its own space (as if
/// it were not turned).
pub fn own_outer(o: &Object) -> Option<Bounds> {
    match own(o) {
        Some(w) => hit::bounds(&w.local),
        None => hit::bounds(o),
    }
}

/// The four corners of the object's own box as they lie on the page
/// (top-left, top-right, bottom-right, bottom-left), in length units.
pub fn own_corners(o: &Object) -> Option<[(f64, f64); 4]> {
    let b = own_outer(o)?;
    let corners = [(b.left, b.top), (b.right, b.top), (b.right, b.bottom), (b.left, b.bottom)].map(|(x, y)| (x.units() as f64, y.units() as f64));
    Some(match own(o) {
        Some(w) => corners.map(|(x, y)| {
            let p = w.matrix * kurbo::Point::new(x, y);
            (p.x, p.y)
        }),
        None => corners,
    })
}

/// The object's own size (outline included): upright, even when turned.
pub fn own_size(o: &Object) -> Option<(Length, Length)> {
    own_outer(o).map(|b| (b.width(), b.height()))
}

/// Where the reference point of the object's (turned) box lies on the page.
/// Mirrored objects use the point that LOOKS like it: the left edge of a
/// mirrored shape is its own right edge.
pub fn anchor(o: &Object, reference: RefPoint) -> Option<(Length, Length)> {
    let Some(w) = own(o) else {
        return hit::bounds(o).map(|b| reference.of(&b));
    };
    let outer = hit::bounds(&w.local)?;
    let (x, y) = reference.mirrored(w.flips.0, w.flips.1).of(&outer);
    let p = w.matrix * kurbo::Point::new(x.units() as f64, y.units() as f64);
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
    let now = angle_of(o)?;
    let new = Turn::default().with_degrees(degrees).angle;
    let mut c = o.clone();
    let pivot = anchor(o, reference)?;
    turn_round(&mut c, turn::normalize(new - now), (pivot.0.units() as f64, pivot.1.units() as f64));
    keep_anchor(o, &mut c, reference);
    Some(c)
}

/// Copies of several objects turned as one by `delta` (1/1000 degree) round
/// the reference point of the box around them.
pub fn turned_all(objects: &[Object], reference: RefPoint, delta: i64) -> Vec<Object> {
    let Some(b) = hit::bounds_of_all(objects.iter()) else { return objects.to_vec() };
    let p = reference.of(&b);
    let pivot = (p.0.units() as f64, p.1.units() as f64);
    objects
        .iter()
        .map(|o| {
            let mut c = o.clone();
            turn_round(&mut c, delta, pivot);
            c
        })
        .collect()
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
            // Mirrored, a turn goes the other way round; the group
            // remembers that it is mirrored.
            g.angle = turn::normalize(-g.angle);
            if horizontal {
                g.flip_x = !g.flip_x;
            } else {
                g.flip_y = !g.flip_y;
            }
        }
        // A frame: its box moves across (and is mirrored: its turn goes the
        // other way round), its contents mirror.
        ObjectKind::Frame(f) => {
            f.turn = if horizontal { f.turn.mirrored_x() } else { f.turn.mirrored_y() };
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
    let Some(w) = own(o) else {
        return crate::props::resized(std::slice::from_ref(o), reference, horizontal, size).map(|mut v| v.remove(0));
    };
    let r = reference.mirrored(w.flips.0, w.flips.1);
    let local = crate::props::resized(std::slice::from_ref(&w.local), r, horizontal, size)?.remove(0);
    let mut out = back(&w, local);
    keep_anchor(o, &mut out, reference);
    Ok(out)
}

/// A turned shape inside a selection that is stretched along one page axis
/// by `factor` around `origin`: its middle moves with the stretch, and its
/// own sides grow by how much the stretch acts along them (a shape cannot
/// be slanted, so this is the nearest; equal stretching is exact).
pub fn scale_turned(o: &mut Object, horizontal: bool, origin: Length, factor: f64) {
    let Some(w) = own(o) else { return };
    let Some(b) = turn::own_box(&w.local.kind) else { return };
    let (lx, ly) = turn::middle(&b);
    let (c, s) = Turn { angle: w.angle, ..Turn::default() }.cos_sin();
    // How much the stretch acts along the shape's own sides.
    let along = |a: f64, b: f64| (a * a + b * b).sqrt();
    let (fu, fv) = if horizontal {
        (along(factor * c, s), along(factor * s, c))
    } else {
        (along(c, factor * s), along(s, factor * c))
    };
    let mid = |v: f64| Length::from_units(v.round() as i64);
    // Where its middle lies on the page, and where the stretch takes it.
    let page_mid = w.matrix * kurbo::Point::new(lx, ly);
    let (mx, my) = (page_mid.x, page_mid.y);
    let mut local = w.local.clone();
    crate::props::scale_object(&mut local, true, mid(lx), fu);
    crate::props::scale_object(&mut local, false, mid(ly), fv);
    let middle = if horizontal { mx } else { my };
    let target = origin.units() as f64 + (middle - origin.units() as f64) * factor;
    // Where the stretched copy's middle will lie once turned back.
    let now = turn::own_box(&local.kind).map_or((mx, my), |b2| {
        let (x, y) = turn::middle(&b2);
        let p = placed(&w, &local) * kurbo::Point::new(x, y);
        (p.x, p.y)
    });
    let mut out = back(&w, local);
    let (dx, dy) = if horizontal { (target - now.0, my - now.1) } else { (mx - now.0, target - now.1) };
    crate::props::translate_object(&mut out, mid(dx), mid(dy));
    *o = out;
}

/// The angles the selection shows: every object's own (None when something
/// that cannot turn yet is selected: frames).
pub fn angles<'a>(objects: impl Iterator<Item = &'a Object>) -> Option<Vec<i64>> {
    objects.map(angle_of).collect()
}

/// Every selected object's flips (None when something cannot turn).
pub fn flips<'a>(objects: impl Iterator<Item = &'a Object>) -> Option<Vec<(bool, bool)>> {
    objects
        .map(|o| {
            can_turn(o).then(|| match &o.kind {
                ObjectKind::Group(g) => (g.flip_x, g.flip_y),
                ObjectKind::Frame(f) => (f.turn.flip_x, f.turn.flip_y),
                kind => {
                    let t = turn::turn_of(kind);
                    (t.flip_x, t.flip_y)
                }
            })
        })
        .collect()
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

    fn group() -> Object {
        // Two rectangles side by side: the group's box is 20..90 x 30..50.
        let mut g = Object::new(rect(0.0, 0.0, 1.0, 1.0).id, ObjectKind::Group(document::model::Group { children: vec![rect(20.0, 30.0, 40.0, 20.0), rect(70.0, 30.0, 20.0, 20.0)], angle: 0, flip_x: false, flip_y: false }));
        g.name = Some("g".into());
        g
    }

    fn close(a: (Length, Length), b: (Length, Length)) -> bool {
        (a.0 - b.0).units().abs() <= 2 && (a.1 - b.1).units().abs() <= 2
    }

    #[test]
    fn a_group_remembers_its_angle_and_keeps_its_own_size() {
        let g = group();
        let t = turned_to(&g, RefPoint::TopLeft, 30.0).unwrap();
        let ObjectKind::Group(tg) = &t.kind else { panic!() };
        assert_eq!(tg.angle, 30_000);
        assert!(tg.children.iter().all(|c| turn::turn_of(&c.kind).angle == 30_000), "the shapes carry the turn");
        let size = own_size(&t).unwrap();
        assert!(close(size, (Length::from_mm(70.0), Length::from_mm(20.0))), "{size:?}");
        assert!(close(anchor(&t, RefPoint::TopLeft).unwrap(), (Length::from_mm(20.0), Length::from_mm(30.0))));
        // Its own width doubled along its turned side; the corner stays.
        let w = resized_turned(&t, RefPoint::TopLeft, true, Length::from_mm(140.0)).unwrap();
        let size = own_size(&w).unwrap();
        assert!(close(size, (Length::from_mm(140.0), Length::from_mm(20.0))), "{size:?}");
        assert!(close(anchor(&w, RefPoint::TopLeft).unwrap(), (Length::from_mm(20.0), Length::from_mm(30.0))));
        let ObjectKind::Group(wg) = &w.kind else { panic!() };
        assert_eq!(wg.angle, 30_000);
        // Mirrored: the turn goes the other way round.
        let m = mirrored_all(std::slice::from_ref(&t), true);
        let ObjectKind::Group(mg) = &m[0].kind else { panic!() };
        assert_eq!(mg.angle, -30_000);
        assert!(mg.flip_x && !mg.flip_y, "it remembers being mirrored");
        assert_eq!(flips(m.iter()), Some(vec![(true, false)]));
    }

    #[test]
    fn several_objects_turn_as_one_round_the_reference_point() {
        let a = rect(20.0, 30.0, 40.0, 20.0);
        let b = rect(70.0, 30.0, 20.0, 20.0);
        // A quarter turn round the top-left of their box (20, 30).
        let t = turned_all(&[a, b], RefPoint::TopLeft, 90_000);
        let ba = hit::bounds(&t[0]).unwrap();
        let bb = hit::bounds(&t[1]).unwrap();
        // The first now stands above the pivot (20 wide, 40 tall, up to y 30).
        assert_eq!((ba.left, ba.right, ba.top, ba.bottom), (Length::from_mm(20.0), Length::from_mm(40.0), Length::from_mm(-10.0), Length::from_mm(30.0)));
        // The second went round too: 50..70 mm above the pivot.
        assert_eq!((bb.left, bb.top, bb.bottom), (Length::from_mm(20.0), Length::from_mm(-40.0), Length::from_mm(-20.0)));
        assert!(t.iter().all(|o| turn::turn_of(&o.kind).angle == 90_000));
    }

    #[test]
    fn a_frame_turns_with_its_contents_and_keeps_its_own_size() {
        let mut doc = document::model::Document::new();
        let id = doc.new_id();
        let f = Object::new(
            id,
            ObjectKind::Frame(document::model::Frame {
                x: Length::from_mm(10.0),
                y: Length::from_mm(10.0),
                width: Length::from_mm(60.0),
                height: Length::from_mm(30.0),
                corner: Corner::default(),
                style: Style::fill(document::model::Color { r: 9, g: 9, b: 9 }),
                layout: None,
                children: vec![rect(20.0, 20.0, 10.0, 10.0)],
                turn: Turn::default(),
            }),
        );
        let t = turned_to(&f, RefPoint::TopLeft, 30.0).unwrap();
        let ObjectKind::Frame(tf) = &t.kind else { panic!() };
        assert_eq!(tf.turn.angle, 30_000);
        assert_eq!(turn::turn_of(&tf.children[0].kind).angle, 30_000, "the contents turn with it");
        assert!(close(own_size(&t).unwrap(), (Length::from_mm(60.0), Length::from_mm(30.0))));
        assert!(close(anchor(&t, RefPoint::TopLeft).unwrap(), (Length::from_mm(10.0), Length::from_mm(10.0))));
        // Its own height along its turned side.
        let h = resized_turned(&t, RefPoint::TopLeft, false, Length::from_mm(50.0)).unwrap();
        assert!(close(own_size(&h).unwrap(), (Length::from_mm(60.0), Length::from_mm(50.0))));
        assert!(close(anchor(&h, RefPoint::TopLeft).unwrap(), (Length::from_mm(10.0), Length::from_mm(10.0))));
    }
}
