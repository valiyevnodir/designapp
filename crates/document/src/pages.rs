//! How pages pair up into spreads when facing pages are on (like a book):
//! page 1 stands alone on the right, then 2-3, 4-5, ... Pages in a spread
//! touch (no gap) and their top edges line up.

use crate::bounds::{bounds_of_all, Bounds};
use crate::edit::{translate, Command, Parent};
use crate::model::{Document, Id, Page};
use crate::units::Length;

/// The space between spreads (or pages) on the canvas, measured on the page.
pub const GAP_MM: f64 = 50.0;

/// Where each page's top-left corner sits on the canvas, one per page. The
/// pages stand in one column, spreads one below the other with `GAP_MM`
/// between them. The column's middle is x = 0: a single page is centered on
/// it; in a spread the spine (where the two pages touch) is on it.
pub fn canvas_positions(doc: &Document) -> Vec<(Length, Length)> {
    if doc.item.loose {
        // Loose objects lie on the canvas itself.
        return vec![(Length::from_units(0), Length::from_units(0)); doc.pages.len()];
    }
    let mut out = if doc.editing.is_some() { edited_column(doc) } else { column(&doc.pages, doc.facing_pages) };
    for (x, y) in &mut out {
        (*x, *y) = (*x + doc.item.x, *y + doc.item.y);
    }
    out
}

/// A master's sides, shown as one spread (or one page) at the item's place.
fn edited_column(doc: &Document) -> Vec<(Length, Length)> {
    stacked(&doc.pages, spreads(doc), |i| side(doc, i))
}

/// Where these pages lie from the middle and the top of their item's column.
pub fn column(pages: &[Page], facing: bool) -> Vec<(Length, Length)> {
    let count = pages.len();
    let spreads: Vec<Vec<usize>> = if facing {
        (0..count.min(1)).map(|i| vec![i]).chain((1..count).step_by(2).map(|i| (i..count.min(i + 2)).collect())).collect()
    } else {
        (0..count).map(|i| vec![i]).collect()
    };
    stacked(pages, spreads, |i| side_among(facing, i))
}

fn stacked(pages: &[Page], spreads: Vec<Vec<usize>>, side: impl Fn(usize) -> Side) -> Vec<(Length, Length)> {
    let mut out = vec![(Length::from_units(0), Length::from_units(0)); pages.len()];
    let gap = Length::from_mm(GAP_MM);
    let mut top = Length::from_units(0);
    for spread in spreads {
        let mut height = Length::from_units(0);
        for &i in &spread {
            let page = &pages[i];
            let left = match side(i) {
                Side::Single => Length::from_units(-page.width.units() / 2),
                Side::Left => -page.width,
                Side::Right => Length::from_units(0),
            };
            out[i] = (left, top);
            height = height.max(page.height);
        }
        top = top + height + gap;
    }
    out
}

/// The page whose area holds the canvas point (x, y), if any.
pub fn page_at(doc: &Document, x: Length, y: Length) -> Option<usize> {
    canvas_positions(doc).iter().enumerate().position(|(i, &(left, top))| {
        let page = &doc.pages[i];
        x >= left && x <= left + page.width && y >= top && y <= top + page.height
    })
}

/// The page closest to the canvas point (x, y) (0 if inside). None without pages.
pub fn nearest_page(doc: &Document, x: Length, y: Length) -> Option<usize> {
    let distance = |v: i64, low: i64, high: i64| (low - v).max(0).max(v - high);
    canvas_positions(doc)
        .iter()
        .enumerate()
        .map(|(i, &(left, top))| {
            let page = &doc.pages[i];
            let dx = distance(x.units(), left.units(), (left + page.width).units()) as i128;
            let dy = distance(y.units(), top.units(), (top + page.height).units()) as i128;
            (dx * dx + dy * dy, i)
        })
        .min()
        .map(|(_, i)| i)
}

/// The page an object is on (at any depth).
pub fn page_of_object(doc: &Document, id: Id) -> Option<usize> {
    doc.pages.iter().position(|page| {
        let mut found = false;
        crate::model::for_each_object(&page.objects, &mut |o| found |= o.id == id);
        found
    })
}

/// How far page `from`'s positions move when measured on page `to`
/// (a position on `from` plus this = the same canvas spot on `to`).
pub fn offset_between(doc: &Document, from: usize, to: usize) -> (Length, Length) {
    let positions = canvas_positions(doc);
    let (a, b) = (positions[from], positions[to]);
    (a.0 - b.0, a.1 - b.1)
}

/// After a move: if the center of the objects' combined box is now on another
/// page, the command that puts them on that page (on top, same place on the
/// canvas). Only objects lying directly on page `from` change pages; objects
/// inside groups or frames go with their group. The new page's index too.
pub fn move_to_page(doc: &Document, from: usize, ids: &[Id]) -> Option<(Command, usize)> {
    let page = doc.pages.get(from)?;
    let on_page: Vec<_> = page.objects.iter().filter(|o| ids.contains(&o.id)).collect();
    let b: Bounds = bounds_of_all(on_page.iter().copied())?;
    let positions = canvas_positions(doc);
    let (left, top) = positions[from];
    let cx = left + Length::from_units((b.left.units() + b.right.units()) / 2);
    let cy = top + Length::from_units((b.top.units() + b.bottom.units()) / 2);
    let to = page_at(doc, cx, cy).filter(|&to| to != from)?;
    let (dx, dy) = (left - positions[to].0, top - positions[to].1);
    let target = Parent::Page(doc.pages[to].id);
    let mut commands: Vec<Command> = on_page.iter().map(|o| Command::Delete { id: o.id }).collect();
    for (index, o) in (doc.pages[to].objects.len()..).zip(on_page) {
        let mut moved = o.clone();
        translate(&mut moved, dx, dy);
        commands.push(Command::Insert { parent: target, index, object: moved });
    }
    Some((Command::Batch(commands), to))
}

/// A new empty page with the same size, margins and columns as the page at
/// `index` (its own, or following the document's) and its master page,
/// without its guides and objects, ready for `Command::InsertPage`.
pub fn blank_like(doc: &mut Document, index: usize) -> Page {
    let model = &doc.pages[index];
    let (width, height, own_size, margins, grid, master) = (model.width, model.height, model.own_size, model.margins, model.grid, model.master);
    Page {
        id: doc.new_id(),
        width,
        height,
        own_size,
        margins,
        grid,
        guides: Vec::new(),
        guide_grid: None,
        export: None,
        master,
        detached: Vec::new(),
        section: None,
        added_for: None,
        objects: Vec::new(),
    }
}

/// A copy of the page at `index` with all its objects, with new IDs.
pub fn duplicate(doc: &mut Document, index: usize) -> Page {
    let mut page = doc.pages[index].clone();
    page.id = doc.new_id();
    page.section = None;
    page.added_for = None;
    for object in &mut page.objects {
        crate::flow::separate(doc, object);
        doc.renumber(object);
    }
    page
}

/// Where a page sits in its spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Facing pages are off: every page stands on its own.
    Single,
    Left,
    Right,
}

/// The number value of the page at `index` (looks back only as far as the
/// section it is in).
pub fn number_value(pages: &[Page], index: usize) -> u32 {
    let mut count = 0u32;
    for i in (0..=index).rev() {
        if let Some(s) = pages[i].section {
            return s.start.max(1).saturating_add(count);
        }
        count += 1;
    }
    count
}

/// The page number printed on the page at `index`, in its section's style.
pub fn printed_number(pages: &[Page], index: usize) -> String {
    let style = pages[..=index].iter().rev().find_map(|p| p.section).map(|s| s.style).unwrap_or_default();
    style.write(number_value(pages, index))
}

/// The side of the page at `index` among these pages, by its PLACE in the
/// document, like the sheets of a book: the first page is a right page, the
/// second a left page, and so on. Page number sections never change it
/// (owner, 23 Dec 2026: a sheet has two sides, so a page can never be missing).
pub fn side_among(facing: bool, index: usize) -> Side {
    if !facing {
        Side::Single
    } else if index.is_multiple_of(2) {
        Side::Right
    } else {
        Side::Left
    }
}

/// The side of the page at `index` (0 = first page).
pub fn side(doc: &Document, index: usize) -> Side {
    if doc.editing.is_some() && doc.facing_pages {
        // A master being edited: its left and right side as one spread; a
        // one-page master as a right page (like the first page).
        return if index == 0 && doc.pages.len() == 2 { Side::Left } else { Side::Right };
    }
    side_among(doc.facing_pages, index)
}

/// The spreads, top to bottom, each as its page indices from left to right
/// (one page each when facing pages are off): the first page alone on the
/// right, then pairs.
pub fn spreads(doc: &Document) -> Vec<Vec<usize>> {
    let count = doc.pages.len();
    if !doc.facing_pages {
        return (0..count).map(|i| vec![i]).collect();
    }
    if doc.editing.is_some() {
        return vec![(0..count).collect()];
    }
    let mut result = Vec::new();
    if count > 0 {
        result.push(vec![0]);
    }
    let mut i = 1;
    while i < count {
        result.push((i..count.min(i + 2)).collect());
        i += 2;
    }
    result
}

/// The other page of the spread of the page at `index`, and how far to the
/// right that page's positions move when measured on this page (positions on
/// the partner plus `dx` = positions on this page; tops line up, so y stays).
pub fn partner(doc: &Document, index: usize) -> Option<(usize, Length)> {
    match side(doc, index) {
        Side::Single => None,
        Side::Left => {
            let other = index + 1;
            (other < doc.pages.len() && side(doc, other) == Side::Right).then(|| (other, doc.pages[index].width))
        }
        Side::Right => {
            let other = index.checked_sub(1)?;
            (side(doc, other) == Side::Left).then(|| (other, -doc.pages[other].width))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Document;

    fn doc(pages: usize, facing: bool) -> Document {
        let mut doc = Document::sample_pages(pages);
        doc.facing_pages = facing;
        doc
    }

    #[test]
    fn without_facing_pages_every_page_stands_alone() {
        let d = doc(3, false);
        assert_eq!(spreads(&d), vec![vec![0], vec![1], vec![2]]);
        assert_eq!(side(&d, 1), Side::Single);
        assert_eq!(partner(&d, 1), None);
    }

    #[test]
    fn a_section_restarts_the_numbers_and_no_page_goes_missing() {
        use crate::model::{PageNumberStyle, Section};
        let mut d = doc(6, true);
        // i, ii, iii, then 1, 2, 3.
        d.pages[0].section = Some(Section { start: 1, style: PageNumberStyle::LowerRoman });
        let before = spreads(&d);
        d.pages[3].section = Some(Section { start: 1, style: PageNumberStyle::Decimal });
        let printed: Vec<String> = (0..6).map(|i| printed_number(&d.pages, i)).collect();
        assert_eq!(printed, ["i", "ii", "iii", "1", "2", "3"]);
        // The pages stay on their sheets: 1 is the left page beside 2.
        assert_eq!(spreads(&d), before);
        assert_eq!(before, vec![vec![0], vec![1, 2], vec![3, 4], vec![5]]);
        assert_eq!(side(&d, 3), Side::Left);
        assert_eq!(partner(&d, 3).map(|p| p.0), Some(4));
        // Undo is exact.
        let mut e = d.clone();
        let back = Command::SetSection { page: e.pages[3].id, section: None }.apply(&mut e).unwrap();
        assert_eq!(printed_number(&e.pages, 3), "iv");
        back.apply(&mut e).unwrap();
        assert_eq!(e, d);
    }

    #[test]
    fn first_page_is_alone_on_the_right_then_pairs() {
        let d = doc(5, true);
        assert_eq!(spreads(&d), vec![vec![0], vec![1, 2], vec![3, 4]]);
        assert_eq!(side(&d, 0), Side::Right);
        assert_eq!(side(&d, 1), Side::Left);
        assert_eq!(side(&d, 2), Side::Right);
        assert_eq!(partner(&d, 0), None);
    }

    #[test]
    fn an_even_page_count_ends_with_a_lone_left_page() {
        let d = doc(4, true);
        assert_eq!(spreads(&d), vec![vec![0], vec![1, 2], vec![3]]);
        assert_eq!(side(&d, 3), Side::Left);
        assert_eq!(partner(&d, 3), None);
    }

    #[test]
    fn partner_offsets_use_the_left_page_width() {
        let mut d = doc(3, true);
        d.pages[1].width = Length::from_mm(150.0);
        d.pages[1].own_size = true;
        // Page 2 (index 1) is left of page 3 (index 2).
        assert_eq!(partner(&d, 1), Some((2, Length::from_mm(150.0))));
        assert_eq!(partner(&d, 2), Some((1, Length::from_mm(-150.0))));
    }

    #[test]
    fn pages_stand_in_a_centered_column_with_gaps() {
        let d = doc(3, false);
        let p = canvas_positions(&d);
        let mm = Length::from_mm;
        assert_eq!(p[0], (mm(-105.0), mm(0.0)));
        assert_eq!(p[1], (mm(-105.0), mm(297.0 + 50.0)));
        assert_eq!(p[2], (mm(-105.0), mm(2.0 * 347.0)));
    }

    #[test]
    fn spreads_have_the_spine_in_the_middle() {
        let d = doc(4, true);
        let p = canvas_positions(&d);
        let mm = Length::from_mm;
        assert_eq!(p[0], (mm(0.0), mm(0.0)));
        assert_eq!(p[1], (mm(-210.0), mm(347.0)));
        assert_eq!(p[2], (mm(0.0), mm(347.0)));
        assert_eq!(p[3], (mm(-210.0), mm(694.0)));
        assert_eq!(page_at(&d, mm(10.0), mm(400.0)), Some(2));
        assert_eq!(page_at(&d, mm(-10.0), mm(400.0)), Some(1));
        assert_eq!(page_at(&d, mm(10.0), mm(320.0)), None); // in the gap
        assert_eq!(nearest_page(&d, mm(10.0), mm(330.0)), Some(2));
        assert_eq!(nearest_page(&d, mm(10.0), mm(310.0)), Some(0));
    }

    #[test]
    fn an_object_dropped_on_another_page_moves_there() {
        let mut d = doc(2, false);
        let id = d.pages[0].objects[0].id; // 100 x 50 mm at (20, 20)
        // Move it down by one page plus the gap: same place on page 2.
        Command::Move { ids: vec![id], dx: Length::from_units(0), dy: Length::from_mm(347.0) }
            .apply(&mut d)
            .unwrap();
        let (command, to) = move_to_page(&d, 0, &[id]).unwrap();
        assert_eq!(to, 1);
        command.apply(&mut d).unwrap();
        assert!(d.pages[0].objects.is_empty());
        let moved = d.pages[1].objects.last().unwrap();
        assert_eq!(moved.id, id);
        assert_eq!(crate::bounds::bounds(moved).unwrap().top, Length::from_mm(20.0));
    }

    #[test]
    fn an_object_in_the_gap_or_on_its_page_stays() {
        let mut d = doc(2, false);
        let id = d.pages[0].objects[0].id;
        assert!(move_to_page(&d, 0, &[id]).is_none());
        Command::Move { ids: vec![id], dx: Length::from_units(0), dy: Length::from_mm(290.0) }
            .apply(&mut d)
            .unwrap();
        assert!(move_to_page(&d, 0, &[id]).is_none());
    }
}
