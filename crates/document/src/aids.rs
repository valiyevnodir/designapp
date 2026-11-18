//! Layout aids on a page: margins, columns and rows, bleed. None of them
//! print; they are worked out here once, for the screen and for snapping.
//! Positions are page positions (top-left origin), exact to the length unit.

use crate::bounds::Bounds;
use crate::model::{Document, LayoutGrid, Margins};
use crate::pages::{self, Side};
use crate::units::Length;

/// Distances from the four page edges, as left/top/right/bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sides {
    pub left: Length,
    pub top: Length,
    pub right: Length,
    pub bottom: Length,
}

/// The margins that apply to the page at `index`: its own, or the document's.
pub fn margins_of(doc: &Document, index: usize) -> Margins {
    doc.pages[index].margins.unwrap_or(doc.margins)
}

/// The columns and rows that apply to the page at `index`.
pub fn grid_of(doc: &Document, index: usize) -> LayoutGrid {
    doc.pages[index].grid.unwrap_or(doc.grid)
}

/// Inside/outside as left/right for the page's place: on a left page of a
/// spread the inside is its right side; otherwise (right page, or no facing
/// pages) the inside is the left side.
fn sides(doc: &Document, index: usize, m: Margins) -> Sides {
    let (left, right) = match pages::side(doc, index) {
        Side::Left => (m.outside, m.inside),
        Side::Right | Side::Single => (m.inside, m.outside),
    };
    Sides { left, top: m.top, right, bottom: m.bottom }
}

/// The page's margins as distances from its left/top/right/bottom edges.
pub fn margin_sides(doc: &Document, index: usize) -> Sides {
    sides(doc, index, margins_of(doc, index))
}

/// The area inside the margins (empty margins that cross give a zero box).
pub fn margin_box(doc: &Document, index: usize) -> Bounds {
    let page = &doc.pages[index];
    let m = margin_sides(doc, index);
    let left = m.left.min(page.width);
    let top = m.top.min(page.height);
    Bounds {
        left,
        top,
        right: (page.width - m.right).max(left),
        bottom: (page.height - m.bottom).max(top),
    }
}

/// Split `start..end` into `count` equal parts with `gap` between them:
/// each part's start and end. Every edge is worked out on its own from whole
/// numbers, so nothing drifts (at most one length unit of rounding).
pub fn split(start: Length, end: Length, count: u32, gap: Length) -> Vec<(Length, Length)> {
    let count = count.max(1) as i128;
    let total = (end - start).units() as i128;
    let space = total - gap.units() as i128 * (count - 1);
    (0..count)
        .map(|i| {
            let a = start.units() as i128 + space * i / count + gap.units() as i128 * i;
            let b = start.units() as i128 + space * (i + 1) / count + gap.units() as i128 * i;
            (Length::from_units(a as i64), Length::from_units(b.max(a) as i64))
        })
        .collect()
}

/// The page's columns (left, right) inside its margins.
pub fn columns(doc: &Document, index: usize) -> Vec<(Length, Length)> {
    let b = margin_box(doc, index);
    let g = grid_of(doc, index);
    split(b.left, b.right, g.columns, g.column_gap)
}

/// The page's rows (top, bottom) inside its margins.
pub fn rows(doc: &Document, index: usize) -> Vec<(Length, Length)> {
    let b = margin_box(doc, index);
    let g = grid_of(doc, index);
    split(b.top, b.bottom, g.rows, g.row_gap)
}

/// The bleed around the page as distances outside its edges. Where the other
/// page of a spread touches (the spine) there is no bleed.
pub fn bleed_sides(doc: &Document, index: usize) -> Sides {
    let mut s = sides(doc, index, doc.bleed);
    if let Some((_, dx)) = pages::partner(doc, index) {
        if dx.units() > 0 {
            s.right = Length::from_units(0); // a left page: its partner is on the right
        } else {
            s.left = Length::from_units(0);
        }
    }
    s
}

/// The bleed box: the page grown by its bleed (page positions).
pub fn bleed_box(doc: &Document, index: usize) -> Bounds {
    let page = &doc.pages[index];
    let b = bleed_sides(doc, index);
    Bounds {
        left: -b.left,
        top: -b.top,
        right: page.width + b.right,
        bottom: page.height + b.bottom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Document;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    #[test]
    fn margins_use_inside_and_outside_with_facing_pages() {
        let mut doc = Document::sample_pages(3);
        doc.margins = Margins { top: mm(10.0), bottom: mm(20.0), inside: mm(25.0), outside: mm(15.0) };
        // Without facing pages: inside = left.
        assert_eq!(margin_sides(&doc, 1).left, mm(25.0));
        doc.facing_pages = true;
        // Page 2 is a left page: its inside is on the right.
        let left_page = margin_sides(&doc, 1);
        assert_eq!((left_page.left, left_page.right), (mm(15.0), mm(25.0)));
        let right_page = margin_sides(&doc, 2);
        assert_eq!((right_page.left, right_page.right), (mm(25.0), mm(15.0)));
        assert_eq!(margin_box(&doc, 2), Bounds { left: mm(25.0), top: mm(10.0), right: mm(195.0), bottom: mm(277.0) });
    }

    #[test]
    fn a_page_can_have_its_own_margins() {
        let mut doc = Document::sample_pages(2);
        doc.pages[1].margins = Some(Margins::all(mm(5.0)));
        assert_eq!(margin_sides(&doc, 0).top, mm(10.0));
        assert_eq!(margin_sides(&doc, 1).top, mm(5.0));
    }

    #[test]
    fn columns_and_rows_split_the_margin_box_exactly() {
        let mut doc = Document::sample_pages(1);
        doc.grid = LayoutGrid { columns: 3, column_gap: mm(5.0), rows: 2, row_gap: mm(7.0) };
        // 190 mm wide: (190 - 2 * 5) / 3 = 60 mm columns.
        assert_eq!(columns(&doc, 0), vec![(mm(10.0), mm(70.0)), (mm(75.0), mm(135.0)), (mm(140.0), mm(200.0))]);
        // 277 mm high: (277 - 7) / 2 = 135 mm rows.
        assert_eq!(rows(&doc, 0), vec![(mm(10.0), mm(145.0)), (mm(152.0), mm(287.0))]);
        // The last edge always lands exactly on the margin, even when the
        // parts are not whole numbers.
        let parts = split(mm(0.0), mm(100.0), 3, mm(0.0));
        assert_eq!(parts[2].1, mm(100.0));
    }

    #[test]
    fn no_bleed_at_the_spine() {
        let mut doc = Document::sample_pages(3);
        doc.facing_pages = true;
        let left = bleed_sides(&doc, 1);
        assert_eq!((left.left, left.right), (mm(3.0), mm(0.0)));
        let right = bleed_sides(&doc, 2);
        assert_eq!((right.left, right.right), (mm(0.0), mm(3.0)));
        // Page 1 stands alone: bleed all round.
        assert_eq!(bleed_sides(&doc, 0).left, mm(3.0));
        assert_eq!(bleed_box(&doc, 0).left, mm(-3.0));
    }
}
