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
}
