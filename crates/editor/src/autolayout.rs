//! Shift+A: put the selected objects into a new auto layout frame. Like
//! Ctrl+G, but the frame keeps its contents evenly spaced from then on.
//!
//! The arrangement is detected: one row, one column, or a grid (objects whose
//! middles are within half the typical object size share a column or row).
//! The gaps are the objects' current average gaps, rounded to whole steps of
//! the document's unit; horizontal and vertical gaps are separate. No padding,
//! no fill; the frame hugs its contents.

use document::units::Step;
use document::bounds::{bounds, Bounds};
use document::edit::{locate, Command, Parent};
use document::model::{
    Direction, Document, Frame, Id, ItemAlign, Layout, Object, ObjectKind, Padding, Sizing, Style,
};
use document::units::Length;

/// Sort into clusters along one axis: indexes of `boxes`, in order.
fn clusters(boxes: &[Bounds], horizontal: bool) -> Vec<Vec<usize>> {
    let lo = |b: &Bounds| if horizontal { b.left } else { b.top };
    let hi = |b: &Bounds| if horizontal { b.right } else { b.bottom };
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by_key(|k| lo(&boxes[*k]).units() + hi(&boxes[*k]).units());
    let mut sizes: Vec<i64> = boxes.iter().map(|b| (hi(b) - lo(b)).units()).collect();
    sizes.sort_unstable();
    let split = sizes.get(sizes.len() / 2).copied().unwrap_or(0).max(1);
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut last: Option<i64> = None;
    for k in order {
        let twice_mid = lo(&boxes[k]).units() + hi(&boxes[k]).units();
        match (last, out.last_mut()) {
            (Some(prev), Some(c)) if twice_mid - prev <= split => c.push(k),
            _ => out.push(vec![k]),
        }
        last = Some(twice_mid);
    }
    out
}

/// The average gap between consecutive clusters, rounded to whole steps.
fn average_gap(boxes: &[Bounds], groups: &[Vec<usize>], horizontal: bool, step: Step) -> Length {
    if groups.len() < 2 {
        return Length::default();
    }
    let lo = |k: &usize| if horizontal { boxes[*k].left } else { boxes[*k].top }.units();
    let hi = |k: &usize| if horizontal { boxes[*k].right } else { boxes[*k].bottom }.units();
    let spans: Vec<(i64, i64)> = groups
        .iter()
        .map(|g| (g.iter().map(lo).min().unwrap_or(0), g.iter().map(hi).max().unwrap_or(0)))
        .collect();
    let total: i64 = spans.windows(2).map(|w| w[1].0 - w[0].1).sum();
    let average = Length::from_units(total / (spans.len() as i64 - 1));
    crate::select::round_to_step(average, step).max(Length::default())
}

/// Wrap the objects in a new auto layout frame where the top-most of them was.
/// They must be in the same page or group. Returns the command (one undo
/// step) and the frame's ID.
pub fn wrap(doc: &mut Document, ids: &[Id], step: Step) -> Option<(Command, Id)> {
    let mut placed: Vec<(Parent, usize, Id)> = ids
        .iter()
        .filter_map(|id| locate(doc, *id).map(|(p, i)| (p, i, *id)))
        .collect();
    let parent = placed.first()?.0;
    if placed.iter().any(|(p, _, _)| *p != parent) {
        return None;
    }
    placed.sort_by_key(|(_, i, _)| *i);
    let objects: Vec<Object> = placed.iter().filter_map(|(_, _, id)| doc.find_object(*id).cloned()).collect();
    let boxes: Vec<Bounds> = objects.iter().filter_map(bounds).collect();
    if boxes.len() != objects.len() || boxes.is_empty() {
        return None;
    }
    let columns = clusters(&boxes, true);
    let rows = clusters(&boxes, false);
    let direction = match (rows.len(), columns.len()) {
        (1, _) => Direction::Row,
        (_, 1) => Direction::Column,
        (_, c) => Direction::Grid { columns: c as u32 },
    };
    // Reading order: row by row, left to right.
    let row_of = |k: usize| rows.iter().position(|r| r.contains(&k)).unwrap_or(0);
    let col_of = |k: usize| columns.iter().position(|c| c.contains(&k)).unwrap_or(0);
    let mut order: Vec<usize> = (0..objects.len()).collect();
    order.sort_by_key(|k| match direction {
        Direction::Column => (row_of(*k), 0),
        _ => (row_of(*k), col_of(*k)),
    });
    let (gap, gap_cross) = match direction {
        Direction::Row => (average_gap(&boxes, &columns, true, step), Length::default()),
        Direction::Column => (average_gap(&boxes, &rows, false, step), Length::default()),
        Direction::Grid { .. } => (
            average_gap(&boxes, &columns, true, step),
            average_gap(&boxes, &rows, false, step),
        ),
    };
    let all = boxes.iter().copied().reduce(Bounds::union)?;
    let top_index = placed.last()?.1;
    let count = placed.len();
    let frame_id = doc.new_id();
    let frame = Frame { turn: Default::default(),
        x: all.left,
        y: all.top,
        width: all.width(),
        height: all.height(),
        corner: Default::default(),
        style: Style { fill: None, stroke: None, image: None },
        layout: Some(Layout {
            direction,
            wrap: false,
            gap,
            gap_cross,
            padding: Padding::default(),
            // On by default: it only takes effect once a side is fixed or fill.
            auto_gap: true,
            align_x: ItemAlign::Start,
            align_y: ItemAlign::Start,
            width: Sizing::Hug,
            height: Sizing::Hug,
        }),
        children: order.into_iter().map(|k| objects[k].clone()).collect(),
    };
    let mut commands: Vec<Command> = placed
        .iter()
        .rev()
        .map(|(_, _, id)| Command::Delete { id: *id })
        .collect();
    commands.push(Command::Insert {
        parent,
        index: top_index + 1 - count,
        object: Object::new(frame_id, ObjectKind::Frame(frame)),
    });
    Some((Command::Batch(commands), frame_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::model::{BoxShape, Color, Corner};

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn page(squares: &[(f64, f64)]) -> (Document, Vec<Id>) {
        let mut doc = Document::new();
        let ids: Vec<Id> = squares.iter().map(|_| doc.new_id()).collect();
        let p = doc.add_page(mm(210.0), mm(297.0));
        for (id, (x, y)) in ids.iter().zip(squares) {
            p.objects.push(Object::new(
                *id,
                ObjectKind::Rect(BoxShape { turn: Default::default(),
                    x: mm(*x),
                    y: mm(*y),
                    width: mm(10.0),
                    height: mm(10.0),
                    corner: Corner::default(),
                    style: Style::fill(Color { r: 0, g: 0, b: 0 }),
                }),
            ));
        }
        (doc, ids)
    }

    fn frame(doc: &Document, id: Id) -> Frame {
        match &doc.find_object(id).unwrap().kind {
            ObjectKind::Frame(f) => f.clone(),
            _ => panic!("not a frame"),
        }
    }

    #[test]
    fn a_rough_row_becomes_an_even_row() {
        // Gaps of 8 and 13 mm: the average 10.5 rounds to 11 mm.
        let (mut doc, ids) = page(&[(10.0, 10.0), (28.0, 11.0), (51.0, 9.0)]);
        let (command, f) = wrap(&mut doc, &ids, mm(1.0).into()).unwrap();
        command.apply(&mut doc).unwrap();
        let fr = frame(&doc, f);
        let l = fr.layout.unwrap();
        assert_eq!((l.direction, l.gap), (Direction::Row, mm(11.0)));
        let lefts: Vec<Length> = fr.children.iter().map(|c| bounds(c).unwrap().left).collect();
        assert_eq!(lefts, vec![mm(10.0), mm(31.0), mm(52.0)]);
        assert_eq!(doc.pages[0].objects.len(), 1, "everything is inside the frame");
    }

    #[test]
    fn a_rough_grid_keeps_both_gaps() {
        // 2 x 2: 10 mm apart sideways, 20 mm up and down.
        let (mut doc, ids) = page(&[(10.0, 10.0), (30.5, 9.0), (9.5, 40.0), (30.0, 41.0)]);
        let (command, f) = wrap(&mut doc, &ids, mm(1.0).into()).unwrap();
        command.apply(&mut doc).unwrap();
        let l = frame(&doc, f).layout.unwrap();
        assert_eq!(l.direction, Direction::Grid { columns: 2 });
        assert_eq!((l.gap, l.gap_cross), (mm(10.0), mm(20.0)));
    }

    #[test]
    fn one_undo_step() {
        let (mut doc, ids) = page(&[(10.0, 10.0), (10.0, 30.0)]);
        let start = doc.clone();
        let mut h = document::history::History::new();
        let (command, f) = wrap(&mut doc, &ids, mm(1.0).into()).unwrap();
        h.execute(&mut doc, command).unwrap();
        assert_eq!(frame(&doc, f).layout.unwrap().direction, Direction::Column);
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.pages, start.pages);
    }
}
