//! Spacing handles (owner, 24 Nov 2026, like Figma): with several objects
//! selected in a row, a column or a grid (3 x 3 squares), the gaps between
//! the columns and between the rows can be dragged, each kind changing all
//! its gaps equally; an auto layout frame shows the gaps between its items
//! and its padding the same way. Only what the gaps are and how to change
//! them; no UI code.

use crate::hit::{self, Bounds};
use document::edit::Command;
use document::model::{Document, Id, ObjectKind};
use document::units::Length;

/// A direction on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// Left to right: gaps between columns are horizontal distances.
    Row,
    /// Top to bottom: gaps between rows are vertical distances.
    Column,
}

/// What a gap is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapKind {
    /// Between two columns (or rows); all such gaps change together.
    Between,
    /// A frame's padding: 0 top, 1 right, 2 bottom, 3 left.
    Padding(u8),
}

/// One pair of facing neighbours: the space between them and its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub rect: Bounds,
    pub size: Length,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Gap {
    /// The space between (page positions; for a negative gap, the overlap).
    pub rect: Bounds,
    /// Between which neighbours it is marked: one place per pair of
    /// objects facing each other across the gap, with THEIR distance (in an
    /// uneven layout these differ; page positions).
    pub marks: Vec<Mark>,
    pub size: Length,
    pub kind: GapKind,
    /// The direction its size is measured in.
    pub axis: Axis,
}

impl Gap {
    /// Dragging the mouse along the gap's axis changes it this way: +1 or
    /// -1 (dragging into the frame makes padding bigger on every side).
    pub fn sign(&self) -> f64 {
        match self.kind {
            GapKind::Padding(1 | 2) => -1.0,
            _ => 1.0,
        }
    }
}

/// A column (or row) of the selection: objects whose ranges overlap.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    start: Length,
    end: Length,
    ids: Vec<Id>,
    /// Its objects' boxes.
    boxes: Vec<Bounds>,
    /// Across: the smallest and largest position of its objects.
    across: (Length, Length),
}

/// The gaps of a selection.
#[derive(Debug, Clone, PartialEq)]
pub struct Spacing {
    pub gaps: Vec<Gap>,
    /// An auto layout frame whose gaps and padding these are.
    pub frame: Option<Id>,
    /// The selection's columns (left to right) and rows (top to bottom).
    columns: Vec<Line>,
    rows: Vec<Line>,
    ids: Vec<Id>,
}

impl Spacing {
    /// The selected objects (none for a frame).
    pub fn ids(&self) -> Vec<Id> {
        self.ids.clone()
    }

    /// Is there a gap between neighbours along `axis`?
    pub fn has(&self, axis: Axis) -> bool {
        self.gaps.iter().any(|g| g.kind == GapKind::Between && g.axis == axis)
    }

    /// The gap between neighbours along `axis` if every pair of facing
    /// neighbours really is that far apart (an uneven layout has none).
    pub fn equal_gap(&self, axis: Axis) -> Option<Length> {
        let mut sizes = self
            .gaps
            .iter()
            .filter(|g| g.kind == GapKind::Between && g.axis == axis)
            .flat_map(|g| g.marks.iter().map(|m| m.size));
        let first = sizes.next()?;
        sizes.all(|s| s == first).then_some(first)
    }
}

fn along(b: &Bounds, axis: Axis) -> (Length, Length) {
    match axis {
        Axis::Row => (b.left, b.right),
        Axis::Column => (b.top, b.bottom),
    }
}

fn across(b: &Bounds, axis: Axis) -> (Length, Length) {
    match axis {
        Axis::Row => (b.top, b.bottom),
        Axis::Column => (b.left, b.right),
    }
}

/// The columns (`Axis::Row`) or rows (`Axis::Column`): objects whose
/// middles are closer than half the usual object size belong to the same
/// one (by their middles, so overlapping neighbours still make two).
fn lines(boxes: &[(Id, Bounds)], axis: Axis) -> Vec<Line> {
    let mid = |b: &Bounds| {
        let (s, e) = along(b, axis);
        (s.units() + e.units()) / 2
    };
    let mut sizes: Vec<i64> = boxes.iter().map(|(_, b)| (along(b, axis).1 - along(b, axis).0).units()).collect();
    sizes.sort_unstable();
    let tolerance = sizes.get(sizes.len() / 2).copied().unwrap_or(0) / 2;
    let mut sorted: Vec<&(Id, Bounds)> = boxes.iter().collect();
    sorted.sort_by_key(|(_, b)| mid(b));
    let mut out: Vec<(i64, Line)> = Vec::new();
    for (id, b) in sorted {
        let (s, e) = along(b, axis);
        let (a0, a1) = across(b, axis);
        match out.last_mut() {
            Some((first_mid, line)) if mid(b) - *first_mid <= tolerance => {
                line.start = line.start.min(s);
                line.end = line.end.max(e);
                line.ids.push(*id);
                line.boxes.push(*b);
                line.across = (line.across.0.min(a0), line.across.1.max(a1));
            }
            _ => out.push((mid(b), Line { start: s, end: e, ids: vec![*id], boxes: vec![*b], across: (a0, a1) })),
        }
    }
    out.into_iter().map(|(_, l)| l).collect()
}

/// The space between two lengths, whichever comes first.
fn span(a: Length, b: Length) -> (Length, Length) {
    (a.min(b), a.max(b))
}

/// The gaps between neighbouring lines along `axis`, marked between each
/// pair of objects facing each other (same row for column gaps).
fn gaps_between(lines: &[Line], axis: Axis) -> Vec<Gap> {
    let make = |lo: (Length, Length), across: (Length, Length)| match axis {
        Axis::Row => Bounds { left: lo.0, right: lo.1, top: across.0, bottom: across.1 },
        Axis::Column => Bounds { top: lo.0, bottom: lo.1, left: across.0, right: across.1 },
    };
    lines
        .windows(2)
        .map(|w| {
            let (a0, a1) = (w[0].across.0.min(w[1].across.0), w[0].across.1.max(w[1].across.1));
            let rect = make(span(w[0].end, w[1].start), (a0, a1));
            let mut marks = Vec::new();
            for x in &w[0].boxes {
                for y in &w[1].boxes {
                    let (xa, ya) = (across(x, axis), across(y, axis));
                    let (lo, hi) = (xa.0.max(ya.0), xa.1.min(ya.1));
                    // Facing each other: overlapping across by at least half
                    // of the smaller one (not just diagonal neighbours whose
                    // corners overlap).
                    let smaller = (xa.1 - xa.0).min(ya.1 - ya.0).units();
                    if lo < hi && (hi - lo).units() * 2 >= smaller {
                        let size = along(y, axis).0 - along(x, axis).1;
                        marks.push(Mark { rect: make(span(along(x, axis).1, along(y, axis).0), (lo, hi)), size });
                    }
                }
            }
            let size = w[1].start - w[0].end;
            if marks.is_empty() {
                marks.push(Mark { rect, size });
            }
            Gap { rect, marks, size, kind: GapKind::Between, axis }
        })
        .collect()
}

/// The gaps of the selection: several objects in a row, a column or a grid,
/// or one auto layout frame (its row or column of items and its padding).
pub fn of_selection(doc: &Document, ids: &[Id]) -> Option<Spacing> {
    if let [id] = ids {
        return of_frame(doc, *id);
    }
    if ids.len() < 2 {
        return None;
    }
    let boxes: Vec<(Id, Bounds)> = ids.iter().filter_map(|id| Some((*id, hit::bounds(doc.find_object(*id)?)?))).collect();
    if boxes.len() != ids.len() {
        return None;
    }
    let columns = lines(&boxes, Axis::Row);
    let rows = lines(&boxes, Axis::Column);
    let mut gaps = gaps_between(&columns, Axis::Row);
    gaps.extend(gaps_between(&rows, Axis::Column));
    if gaps.is_empty() {
        return None;
    }
    Some(Spacing { gaps, frame: None, columns, rows, ids: ids.to_vec() })
    // (Objects in one place on both axes make no gaps: nothing to space.)
}

fn of_frame(doc: &Document, id: Id) -> Option<Spacing> {
    let object = doc.find_object(id)?;
    let ObjectKind::Frame(frame) = &object.kind else { return None };
    let layout = frame.layout?;
    // (Not yet for a turned frame: its gaps lie across the page.)
    if frame.turn.angle != 0 {
        return None;
    }
    let outer = hit::geometry_bounds(&object.kind)?;
    let items: Vec<(Id, Bounds)> = frame.children.iter().filter_map(|c| Some((c.id, hit::bounds(c)?))).collect();
    // Between its columns and between its rows (a row, a column, a grid or
    // wrapped lines alike).
    let mut gaps = gaps_between(&lines(&items, Axis::Row), Axis::Row);
    gaps.extend(gaps_between(&lines(&items, Axis::Column), Axis::Column));
    let p = layout.padding;
    let (l, t, r, b) = (outer.left, outer.top, outer.right, outer.bottom);
    let sides = [
        (Bounds { left: l, top: t, right: r, bottom: t + p.top }, p.top, Axis::Column),
        (Bounds { left: r - p.right, top: t, right: r, bottom: b }, p.right, Axis::Row),
        (Bounds { left: l, top: b - p.bottom, right: r, bottom: b }, p.bottom, Axis::Column),
        (Bounds { left: l, top: t, right: l + p.left, bottom: b }, p.left, Axis::Row),
    ];
    for (i, (rect, size, axis)) in sides.into_iter().enumerate() {
        gaps.push(Gap { rect, marks: vec![Mark { rect, size }], size, kind: GapKind::Padding(i as u8), axis });
    }
    Some(Spacing { gaps, frame: Some(id), columns: Vec::new(), rows: Vec::new(), ids: Vec::new() })
}

/// Give all gaps between the columns (`Axis::Row`) or rows (`Axis::Column`)
/// of the selection the same size; the first column (row) stays where it
/// is. One undo step; None if nothing moves.
pub fn set_gap(spacing: &Spacing, axis: Axis, gap: Length) -> Option<Command> {
    // A negative gap makes neighbours overlap (owner, 24 Nov 2026).
    let lines = match axis {
        Axis::Row => &spacing.columns,
        Axis::Column => &spacing.rows,
    };
    let zero = Length::from_units(0);
    let mut moves = Vec::new();
    let mut next_start: Option<Length> = None;
    for line in lines {
        let at = next_start.unwrap_or(line.start);
        let d = at - line.start;
        if d.units() != 0 {
            let (dx, dy) = match axis {
                Axis::Row => (d, zero),
                Axis::Column => (zero, d),
            };
            moves.push(Command::Move { ids: line.ids.clone(), dx, dy });
        }
        next_start = Some(at + (line.end - line.start) + gap);
    }
    match moves.len() {
        0 => None,
        1 => moves.pop(),
        _ => Some(Command::Batch(moves)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::model::{BoxShape, Object, Style};

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    /// Three 10 x 10 mm squares at x = 0, 15, 40 mm.
    fn row() -> (Document, Vec<Id>) {
        let mut doc = Document::new();
        let ids: Vec<Id> = (0..3).map(|_| doc.new_id()).collect();
        let page = doc.add_page(mm(210.0), mm(297.0));
        for (id, x) in ids.iter().zip([0.0, 15.0, 40.0]) {
            page.objects.push(Object::new(
                *id,
                ObjectKind::Rect(BoxShape { turn: Default::default(), x: mm(x), y: mm(10.0), width: mm(10.0), height: mm(10.0), style: Style::fill(document::model::Color { r: 9, g: 9, b: 9 }), corner: Default::default() }),
            ));
        }
        (doc, ids)
    }

    #[test]
    fn a_row_has_its_gaps_and_they_can_be_made_equal() {
        let (mut doc, ids) = row();
        // The order of the selection does not matter.
        let sp = of_selection(&doc, &[ids[2], ids[0], ids[1]]).unwrap();
        assert!(sp.has(Axis::Row) && !sp.has(Axis::Column));
        assert_eq!(sp.gaps.iter().map(|g| g.size).collect::<Vec<_>>(), vec![mm(5.0), mm(15.0)]);
        assert_eq!(sp.equal_gap(Axis::Row), None);
        let c = set_gap(&sp, Axis::Row, mm(8.0)).unwrap();
        c.apply(&mut doc).unwrap();
        let sp = of_selection(&doc, &ids).unwrap();
        assert_eq!(sp.equal_gap(Axis::Row), Some(mm(8.0)));
        assert_eq!(hit::bounds(doc.find_object(ids[0]).unwrap()).unwrap().left, mm(0.0), "the first stays");
    }

    #[test]
    fn a_grid_has_gaps_between_columns_and_between_rows() {
        // 3 x 3 squares of 10 mm, columns at x 0 / 15 / 40, rows at y 0 / 12 / 30.
        let mut doc = Document::new();
        let page = doc.add_page(mm(210.0), mm(297.0));
        let _ = page;
        let mut ids = Vec::new();
        for y in [0.0, 12.0, 30.0] {
            for x in [0.0, 15.0, 40.0] {
                let id = doc.new_id();
                doc.pages[0].objects.push(Object::new(
                    id,
                    ObjectKind::Rect(BoxShape { turn: Default::default(), x: mm(x), y: mm(y), width: mm(10.0), height: mm(10.0), style: Style::fill(document::model::Color { r: 9, g: 9, b: 9 }), corner: Default::default() }),
                ));
                ids.push(id);
            }
        }
        let sp = of_selection(&doc, &ids).unwrap();
        assert!(sp.has(Axis::Row) && sp.has(Axis::Column));
        set_gap(&sp, Axis::Row, mm(6.0)).unwrap().apply(&mut doc).unwrap();
        let sp = of_selection(&doc, &ids).unwrap();
        set_gap(&sp, Axis::Column, mm(4.0)).unwrap().apply(&mut doc).unwrap();
        let sp = of_selection(&doc, &ids).unwrap();
        assert_eq!(sp.equal_gap(Axis::Row), Some(mm(6.0)));
        assert_eq!(sp.equal_gap(Axis::Column), Some(mm(4.0)));
        // A mark between every pair of neighbours: 3 per column gap.
        assert!(sp.gaps.iter().all(|g| g.marks.len() == 3));
        // The last square: x = 2 * (10 + 6), y = 2 * (10 + 4).
        let last = hit::bounds(doc.find_object(ids[8]).unwrap()).unwrap();
        assert_eq!((last.left, last.top), (mm(32.0), mm(28.0)));
    }

    #[test]
    fn an_uneven_layout_is_not_called_equal() {
        // 2 x 2: the top-right square is wider, so its pair is 2 mm closer.
        let mut doc = Document::new();
        doc.add_page(mm(210.0), mm(297.0));
        let mut ids = Vec::new();
        for (x, y, w) in [(0.0, 0.0, 10.0), (15.0, 0.0, 10.0), (0.0, 20.0, 12.0), (15.0, 20.0, 10.0)] {
            let id = doc.new_id();
            doc.pages[0].objects.push(Object::new(
                id,
                ObjectKind::Rect(BoxShape { turn: Default::default(), x: mm(x), y: mm(y), width: mm(w), height: mm(10.0), style: Style::fill(document::model::Color { r: 9, g: 9, b: 9 }), corner: Default::default() }),
            ));
            ids.push(id);
        }
        let sp = of_selection(&doc, &ids).unwrap();
        let col = sp.gaps.iter().find(|g| g.axis == Axis::Row).unwrap();
        let mut sizes: Vec<Length> = col.marks.iter().map(|m| m.size).collect();
        sizes.sort();
        assert_eq!(sizes, vec![mm(3.0), mm(5.0)], "each pair shows its own distance");
        assert_eq!(sp.equal_gap(Axis::Row), None, "not equal");
        assert_eq!(sp.equal_gap(Axis::Column), Some(mm(10.0)), "the rows are even");
    }

    #[test]
    fn gaps_can_go_below_zero_and_still_be_found() {
        let (mut doc, ids) = row();
        let sp = of_selection(&doc, &ids).unwrap();
        set_gap(&sp, Axis::Row, mm(-3.0)).unwrap().apply(&mut doc).unwrap();
        let sp = of_selection(&doc, &ids).unwrap();
        assert_eq!(sp.equal_gap(Axis::Row), Some(mm(-3.0)), "overlapping by 3 mm");
        assert_eq!(sp.gaps[0].marks.len(), 1);
        // Two objects at the very same place have nothing to space.
        let (doc, ids) = row();
        let mut doc = doc;
        Command::Move { ids: vec![ids[1]], dx: mm(-15.0), dy: mm(0.0) }.apply(&mut doc).unwrap();
        assert!(of_selection(&doc, &ids[..2]).is_none());
    }
}
