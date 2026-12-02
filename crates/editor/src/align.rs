//! Aligning objects (Figma's Alt+A/D/W/S/H/V). One object (also one inside a
//! group) is aligned to its page; two or more are aligned to each other (to
//! the box around them all). Outlines count. One undo step.

use crate::hit::{self, Bounds};
use document::edit::Command;
use document::model::{Document, Id};
use document::units::Length;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    /// Horizontal centers (the same x middle).
    HCenter,
    Right,
    Top,
    /// Vertical centers (the same y middle).
    VCenter,
    Bottom,
}

/// Twice the middle, so a middle is exact even between two length units.
fn twice_middle(a: Length, b: Length) -> i64 {
    a.units() + b.units()
}

/// The command that aligns the objects, or None if nothing would move.
pub fn align(doc: &Document, page: usize, ids: &[Id], how: Align) -> Option<Command> {
    let boxes: Vec<(Id, Bounds)> = ids
        .iter()
        .filter_map(|id| doc.find_object(*id).and_then(hit::bounds).map(|b| (*id, b)))
        .collect();
    let target = match boxes.as_slice() {
        [] => return None,
        [_] => {
            let p = doc.pages.get(page)?;
            Bounds {
                left: Length::default(),
                top: Length::default(),
                right: p.width,
                bottom: p.height,
            }
        }
        many => many.iter().map(|(_, b)| *b).reduce(Bounds::union)?,
    };
    let zero = Length::default();
    let commands: Vec<Command> = boxes
        .iter()
        .filter_map(|(id, b)| {
            let (dx, dy) = match how {
                Align::Left => (target.left - b.left, zero),
                Align::Right => (target.right - b.right, zero),
                Align::Top => (zero, target.top - b.top),
                Align::Bottom => (zero, target.bottom - b.bottom),
                Align::HCenter => (
                    Length::from_units(
                        (twice_middle(target.left, target.right) - twice_middle(b.left, b.right)) / 2,
                    ),
                    zero,
                ),
                Align::VCenter => (
                    zero,
                    Length::from_units(
                        (twice_middle(target.top, target.bottom) - twice_middle(b.top, b.bottom)) / 2,
                    ),
                ),
            };
            (dx != zero || dy != zero).then(|| Command::Move { ids: vec![*id], dx, dy })
        })
        .collect();
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

/// Distribute as a grid (once). Horizontally: the objects are sorted into
/// columns (objects roughly above each other); the columns get equal gaps,
/// with the first and last column staying where they are, and the objects of
/// each column line up on its left edge. Vertically the same with rows and top
/// edges. So distributing both ways turns a rough 3 x 3 into a clean grid; a
/// single row is simply spaced evenly. If the space does not divide evenly
/// into length units, the first gaps get one unit (1/360,000 mm) more.
/// One undo step; None if nothing would move.
pub fn distribute(doc: &Document, ids: &[Id], horizontal: bool) -> Option<Command> {
    let boxes: Vec<(Id, Bounds)> = ids
        .iter()
        .filter_map(|id| doc.find_object(*id).and_then(hit::bounds).map(|b| (*id, b)))
        .collect();
    if boxes.len() < 2 {
        return None;
    }
    let lo = |b: &Bounds| if horizontal { b.left } else { b.top };
    let hi = |b: &Bounds| if horizontal { b.right } else { b.bottom };
    let size = |b: &Bounds| (hi(b) - lo(b)).units();

    // Columns: sort by middle; a new column starts where the middles jump by
    // more than half the typical (median) object size.
    let mut sorted = boxes.clone();
    sorted.sort_by_key(|(_, b)| lo(b).units() + hi(b).units());
    let mut sizes: Vec<i64> = sorted.iter().map(|(_, b)| size(b)).collect();
    sizes.sort_unstable();
    let split = sizes[sizes.len() / 2].max(1); // twice-middles: compare to the size itself
    let mut columns: Vec<Vec<(Id, Bounds)>> = Vec::new();
    let mut last_twice_mid: Option<i64> = None;
    for (id, b) in sorted {
        let twice_mid = lo(&b).units() + hi(&b).units();
        match (last_twice_mid, columns.last_mut()) {
            (Some(prev), Some(column)) if twice_mid - prev <= split => column.push((id, b)),
            _ => columns.push(vec![(id, b)]),
        }
        last_twice_mid = Some(twice_mid);
    }

    // Each column: where it starts (its left-most object) and how wide it is
    // (its widest object).
    let starts: Vec<i64> = columns.iter().map(|c| c.iter().map(|(_, b)| lo(b).units()).min().unwrap_or(0)).collect();
    let widths: Vec<i64> = columns.iter().map(|c| c.iter().map(|(_, b)| size(b)).max().unwrap_or(0)).collect();
    let n = columns.len();
    let first = starts[0];
    let last_end = starts[n - 1] + widths[n - 1];
    let mut new_starts = vec![first; n];
    if n > 1 {
        let gaps = n as i64 - 1;
        let free = (last_end - first) - widths.iter().sum::<i64>();
        let (gap, extra) = (free.div_euclid(gaps), free.rem_euclid(gaps));
        let mut position = first;
        for k in 0..n {
            new_starts[k] = position;
            position += widths[k] + gap + i64::from((k as i64) < extra);
        }
    }

    let zero = Length::default();
    let mut commands = Vec::new();
    for (column, start) in columns.iter().zip(new_starts) {
        for (id, b) in column {
            let d = Length::from_units(start) - lo(b);
            if d != zero {
                let (dx, dy) = if horizontal { (d, zero) } else { (zero, d) };
                commands.push(Command::Move { ids: vec![*id], dx, dy });
            }
        }
    }
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    /// Sample page (A4): [rect 20..120 x 217..267, group, curve].
    fn setup() -> (Document, Vec<Id>) {
        let doc = Document::sample();
        let o = &doc.pages[0].objects;
        let ids = vec![o[0].id, o[1].id, o[1].children()[0].id, o[2].id];
        (doc, ids)
    }

    fn outer(doc: &Document, id: Id) -> Bounds {
        hit::bounds(doc.find_object(id).unwrap()).unwrap()
    }

    #[test]
    fn one_object_aligns_to_the_page() {
        let (mut doc, ids) = setup();
        align(&doc, 0, &[ids[0]], Align::Right).unwrap().apply(&mut doc).unwrap();
        assert_eq!(outer(&doc, ids[0]).right, mm(210.0));
        align(&doc, 0, &[ids[0]], Align::VCenter).unwrap().apply(&mut doc).unwrap();
        let b = outer(&doc, ids[0]);
        assert_eq!(b.top + b.bottom, mm(297.0), "centered on the page height");
    }

    #[test]
    fn a_shape_inside_a_group_also_aligns_to_the_page() {
        let (mut doc, ids) = setup();
        align(&doc, 0, &[ids[2]], Align::Left).unwrap().apply(&mut doc).unwrap();
        assert_eq!(outer(&doc, ids[2]).left, mm(0.0));
    }

    #[test]
    fn several_objects_align_to_each_other() {
        let (mut doc, ids) = setup();
        let both = [ids[0], ids[3]];
        let top = outer(&doc, ids[3]).top.min(outer(&doc, ids[0]).top);
        align(&doc, 0, &both, Align::Top).unwrap().apply(&mut doc).unwrap();
        assert_eq!(outer(&doc, ids[0]).top, top);
        assert_eq!(outer(&doc, ids[3]).top, top);
        align(&doc, 0, &both, Align::HCenter).unwrap().apply(&mut doc).unwrap();
        let (a, b) = (outer(&doc, ids[0]), outer(&doc, ids[3]));
        assert!((a.left + a.right - b.left - b.right).units().abs() <= 1);
    }

    #[test]
    fn already_aligned_makes_no_step() {
        let (doc, ids) = setup();
        let mut moved = doc.clone();
        align(&doc, 0, &[ids[0]], Align::Left).unwrap().apply(&mut moved).unwrap();
        assert!(align(&moved, 0, &[ids[0]], Align::Left).is_none());
    }

    #[test]
    fn distribute_makes_equal_gaps() {
        let mut doc = Document::new();
        let ids: Vec<Id> = (0..3).map(|_| doc.new_id()).collect();
        let page = doc.add_page(mm(210.0), mm(297.0));
        for (id, (x, w)) in ids.iter().zip([(10.0, 20.0), (35.0, 10.0), (90.0, 20.0)]) {
            page.objects.push(document::model::Object::new(
                *id,
                document::model::ObjectKind::Rect(document::model::BoxShape { turn: Default::default(),
                    x: mm(x),
                    y: mm(10.0),
                    width: mm(w),
                    height: mm(10.0),
                    corner: document::model::Corner::default(),
                    style: document::model::Style::fill(document::model::Color { r: 0, g: 0, b: 0 }),
                }),
            ));
        }
        // 10..30, 35..45, 90..110: 50 mm of room for two gaps -> 25 mm each.
        distribute(&doc, &ids, true).unwrap().apply(&mut doc).unwrap();
        assert_eq!(outer(&doc, ids[1]).left, mm(55.0));
        assert_eq!(outer(&doc, ids[0]).left, mm(10.0), "the first stays");
        assert_eq!(outer(&doc, ids[2]).left, mm(90.0), "the last stays");
        assert!(distribute(&doc, &ids, true).is_none(), "already even");
        assert!(distribute(&doc, &ids[..1], true).is_none(), "needs two");
    }

    #[test]
    fn a_rough_three_by_three_becomes_a_clean_grid() {
        // Nine 10 x 10 mm squares, roughly in a grid, each a little off.
        let mut doc = Document::new();
        let ids: Vec<Id> = (0..9).map(|_| doc.new_id()).collect();
        let page = doc.add_page(mm(210.0), mm(297.0));
        let jitter = [0.0, 2.0, -1.5, 1.0, -2.0, 0.5, 1.5, -0.5, 2.5];
        for (k, id) in ids.iter().enumerate() {
            let (col, row) = ((k % 3) as f64, (k / 3) as f64);
            page.objects.push(document::model::Object::new(
                *id,
                document::model::ObjectKind::Rect(document::model::BoxShape { turn: Default::default(),
                    x: mm(10.0 + col * 30.0 + jitter[k]),
                    y: mm(10.0 + row * 30.0 - jitter[8 - k]),
                    width: mm(10.0),
                    height: mm(10.0),
                    corner: document::model::Corner::default(),
                    style: document::model::Style::fill(document::model::Color { r: 0, g: 0, b: 0 }),
                }),
            ));
        }
        distribute(&doc, &ids, true).unwrap().apply(&mut doc).unwrap();
        distribute(&doc, &ids, false).unwrap().apply(&mut doc).unwrap();
        // Columns share left edges, rows share top edges, gaps are equal.
        let lefts: Vec<Length> = (0..3).map(|c| outer(&doc, ids[c]).left).collect();
        let tops: Vec<Length> = (0..3).map(|r| outer(&doc, ids[r * 3]).top).collect();
        for k in 0..9 {
            assert_eq!(outer(&doc, ids[k]).left, lefts[k % 3], "column of {k}");
            assert_eq!(outer(&doc, ids[k]).top, tops[k / 3], "row of {k}");
        }
        assert_eq!(lefts[1] - lefts[0], lefts[2] - lefts[1]);
        assert_eq!(tops[1] - tops[0], tops[2] - tops[1]);
    }
}
