//! Alt + hover: the distances from the selection to the object under the mouse,
//! or to the page edges when there is nothing under it (Figma-style).

use crate::hit::Bounds;
use document::units::Length;

/// One measured distance: a line (vertical if `vertical`) at `at`, from `from`
/// to `to` along the line. Its length is the distance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Distance {
    pub vertical: bool,
    pub at: Length,
    pub from: Length,
    pub to: Length,
}

impl Distance {
    pub fn length(&self) -> Length {
        self.to - self.from
    }

    /// The same distance with its line as close to `mouse` (points) as the
    /// two boxes both reach across (diagonal ones: as it was).
    pub fn near(mut self, a: &Bounds, b: &Bounds, mouse: (f64, f64)) -> Distance {
        let (low, high, m) = if self.vertical { (a.left.max(b.left), a.right.min(b.right), mouse.0) } else { (a.top.max(b.top), a.bottom.min(b.bottom), mouse.1) };
        if low < high {
            self.at = Length::from_pt(m).max(low).min(high);
        }
        self
    }
}

fn middle(a: Length, b: Length) -> Length {
    Length::from_units((a.units() + b.units()).div_euclid(2))
}

/// The distances from `sel` to `other`. Negative distances show overlap: how
/// far one is over the other (or past the page edge).
/// - `container` (the page, or an object around the selection): to each of
///   its four edges, measured inwards; past an edge gives a negative number.
/// - otherwise, along each axis: across the gap between them, or, where they
///   overlap, the overlap as a negative distance. A line sits in the middle of
///   where the two meet across, or at the selection's middle.
pub fn distances(sel: &Bounds, other: &Bounds, container: bool) -> Vec<Distance> {
    let mut out = Vec::new();
    let mid_x = middle(sel.left, sel.right);
    let mid_y = middle(sel.top, sel.bottom);
    if container {
        out.push(Distance { vertical: false, at: mid_y, from: other.left, to: sel.left });
        out.push(Distance { vertical: false, at: mid_y, from: sel.right, to: other.right });
        out.push(Distance { vertical: true, at: mid_x, from: other.top, to: sel.top });
        out.push(Distance { vertical: true, at: mid_x, from: sel.bottom, to: other.bottom });
        out.retain(|d| d.length().units() != 0);
        return out;
    }
    let across = |a_lo: Length, a_hi: Length, b_lo: Length, b_hi: Length, own: Length| {
        if a_lo < b_hi && b_lo < a_hi {
            middle(a_lo.max(b_lo), a_hi.min(b_hi))
        } else {
            own
        }
    };
    let across_y = across(sel.top, sel.bottom, other.top, other.bottom, mid_y);
    let across_x = across(sel.left, sel.right, other.left, other.right, mid_x);
    // Which side the other one is on: by their middles.
    let other_right = other.left.units() + other.right.units() >= sel.left.units() + sel.right.units();
    let other_below = other.top.units() + other.bottom.units() >= sel.top.units() + sel.bottom.units();
    let sideways = if other_right {
        Distance { vertical: false, at: across_y, from: sel.right, to: other.left }
    } else {
        Distance { vertical: false, at: across_y, from: other.right, to: sel.left }
    };
    let up_down = if other_below {
        Distance { vertical: true, at: across_x, from: sel.bottom, to: other.top }
    } else {
        Distance { vertical: true, at: across_x, from: other.bottom, to: sel.top }
    };
    // Side by side (overlapping up/down): only the sideways distance, and the
    // other way round; diagonal: both. Lying on each other: the direction in
    // which they overlap least (how far one would have to move off the other).
    let overlap_y = sel.top < other.bottom && other.top < sel.bottom;
    let overlap_x = sel.left < other.right && other.left < sel.right;
    match (overlap_x, overlap_y) {
        (false, true) => out.push(sideways),
        (true, false) => out.push(up_down),
        (false, false) => {
            out.push(sideways);
            out.push(up_down);
        }
        (true, true) => {
            let (sx, sy) = (sideways.length().units().abs(), up_down.length().units().abs());
            if sx <= sy {
                out.push(sideways);
            }
            if sy <= sx {
                out.push(up_down);
            }
        }
    }
    out.retain(|d| d.length().units() != 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn b(l: f64, t: f64, r: f64, bo: f64) -> Bounds {
        Bounds::from_corners((mm(l), mm(t)), (mm(r), mm(bo)))
    }

    #[test]
    fn to_the_page_edges() {
        let d = distances(&b(20.0, 30.0, 120.0, 80.0), &b(0.0, 0.0, 210.0, 297.0), true);
        let lengths: Vec<Length> = d.iter().map(Distance::length).collect();
        assert_eq!(lengths, vec![mm(20.0), mm(90.0), mm(30.0), mm(217.0)]);
    }

    #[test]
    fn to_an_object_beside_and_below() {
        // The other box is to the right, overlapping in height: one sideways line.
        let d = distances(&b(0.0, 0.0, 10.0, 10.0), &b(25.0, 5.0, 35.0, 20.0), false);
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].vertical, d[0].length(), d[0].at), (false, mm(15.0), mm(7.5)));
        // Diagonal: both a sideways and an up/down distance.
        let d = distances(&b(0.0, 0.0, 10.0, 10.0), &b(20.0, 30.0, 30.0, 40.0), false);
        assert_eq!(d.iter().map(Distance::length).collect::<Vec<_>>(), vec![mm(10.0), mm(20.0)]);
    }

    #[test]
    fn a_line_near_the_mouse_stays_where_both_boxes_are() {
        let (a, c) = (b(0.0, 0.0, 10.0, 1000.0), b(25.0, 100.0, 35.0, 2000.0));
        let d = distances(&a, &c, false)[0];
        let at = |y: f64| d.near(&a, &c, (0.0, mm(y).to_pt())).at;
        assert_eq!((at(300.0), at(20.0), at(1500.0)), (mm(300.0), mm(100.0), mm(1000.0)));
    }

    #[test]
    fn past_the_page_edge_is_negative() {
        let d = distances(&b(-10.0, 30.0, 50.0, 80.0), &b(0.0, 0.0, 210.0, 297.0), true);
        assert_eq!(d[0].length(), mm(-10.0), "10 mm past the left edge");
    }

    #[test]
    fn overlapping_objects_show_how_far_they_overlap() {
        // The other box overlaps the selection's right side by 5 mm.
        let d = distances(&b(0.0, 0.0, 20.0, 10.0), &b(15.0, 0.0, 40.0, 10.0), false);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].length(), mm(-5.0));
    }
}
