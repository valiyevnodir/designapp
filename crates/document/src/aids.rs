//! Layout aids on a page: margins, columns and rows, bleed. None of them
//! print; they are worked out here once, for the screen and for snapping.
//! Positions are page positions (top-left origin), exact to the length unit.

use crate::bounds::Bounds;
use crate::model::{Document, GridFit, GridPattern, Guide, LayoutGrid, Margins, Slant};
use crate::pages::{self, Side};
use crate::units::Length;

/// Distances from the four page edges, as left/top/right/bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sides {
    pub left: Length,
    pub top: Length,
    pub right: Length,
    pub bottom: Length,
}

/// The margins that apply to the page at `index`: its own, its master's
/// (Step 21b), or the document's.
pub fn margins_of(doc: &Document, index: usize) -> Margins {
    let page = &doc.pages[index];
    page.margins.or_else(|| doc.master_page(index).and_then(|m| m.margins)).unwrap_or(doc.margins)
}

/// The columns and rows that apply to the page at `index`.
pub fn grid_of(doc: &Document, index: usize) -> LayoutGrid {
    let page = &doc.pages[index];
    page.grid.or_else(|| doc.master_page(index).and_then(|m| m.grid)).unwrap_or(doc.grid)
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
    // A gap too big for the area shrinks the columns to nothing, never
    // pushes them past the end (owner, 25 Nov 2026).
    let gap = if count > 1 { Length::from_units((gap.units() as i128).min(total / (count - 1)).max(0) as i64) } else { gap };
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

/// The bleed on all four sides of a page printed on its own (Export for
/// print, Step 18b): inside/outside by the page's place, also at the spine.
pub fn print_bleed(doc: &Document, index: usize) -> Sides {
    sides(doc, index, doc.bleed)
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

/// The hand-made guides of the master side the page at `index` shows (Step
/// 21b): drawn and snapped to on the page, moved only on the master.
pub fn master_guides(doc: &Document, index: usize) -> &[Guide] {
    doc.master_page(index).map_or(&[], |m| &m.guides[..])
}

/// The golden ratio's small part: 1 - 1/phi = (3 - sqrt 5) / 2.
const GOLDEN_SMALL: f64 = 0.381_966_011_250_105_1;

/// The lines of the page's guide grid, worked out for its size and margins
/// now (so they adapt when those change). Exact to the length unit.
pub fn grid_guides(doc: &Document, index: usize) -> Vec<Guide> {
    let Some(grid) = doc.pages.get(index).and_then(|p| p.guide_grid.or_else(|| doc.master_page(index).and_then(|m| m.guide_grid))) else {
        return Vec::new();
    };
    let page = &doc.pages[index];
    let zero = Length::from_units(0);
    let area = match grid.fit {
        GridFit::Margins => margin_box(doc, index),
        GridFit::Page => Bounds { left: zero, top: zero, right: page.width, bottom: page.height },
    };
    let mut out: Vec<Guide> = Vec::new();
    let mut push = |vertical: bool, at: Length| {
        let g = Guide { vertical, at, spread: false, slant: None };
        if !out.contains(&g) {
            out.push(g);
        }
    };
    // n/d of the way, in whole numbers.
    let frac = |a: Length, b: Length, n: i128, d: i128| Length::from_units(a.units() + ((b - a).units() as i128 * n / d) as i64);
    let golden = |a: Length, b: Length, f: f64| Length::from_units(a.units() + ((b - a).units() as f64 * f).round() as i64);
    match grid.pattern {
        GridPattern::Divide { columns, column_gap, rows, row_gap } => {
            for (a, b) in split(area.left, area.right, columns, column_gap) {
                push(true, a);
                push(true, b);
            }
            for (a, b) in split(area.top, area.bottom, rows, row_gap) {
                push(false, a);
                push(false, b);
            }
        }
        GridPattern::Halves => {
            push(true, frac(area.left, area.right, 1, 2));
            push(false, frac(area.top, area.bottom, 1, 2));
        }
        GridPattern::Thirds => {
            for n in [1, 2] {
                push(true, frac(area.left, area.right, n, 3));
            }
            for n in [1, 2] {
                push(false, frac(area.top, area.bottom, n, 3));
            }
        }
        GridPattern::Golden => {
            for f in [GOLDEN_SMALL, 1.0 - GOLDEN_SMALL] {
                push(true, golden(area.left, area.right, f));
            }
            for f in [GOLDEN_SMALL, 1.0 - GOLDEN_SMALL] {
                push(false, golden(area.top, area.bottom, f));
            }
        }
    }
    out
}

/// Where a guide of the page at `index` is drawn: its two end points in that
/// page's points. Straight guides cross the page (a horizontal spread guide
/// the whole spread); diagonal ones are cut at the page (spread) edges.
pub fn guide_segment(doc: &Document, index: usize, g: &Guide) -> Option<((f64, f64), (f64, f64))> {
    let page = doc.pages.get(index)?;
    let (w, h) = (page.width.to_pt(), page.height.to_pt());
    let (mut left, mut right) = (0.0, w);
    if g.spread {
        if let Some((other, dx)) = pages::partner(doc, index) {
            let ow = doc.pages[other].width.to_pt();
            if dx.units() > 0 { right += ow } else { left -= ow }
        }
    }
    if let Some(s) = g.slant {
        return clip_slant(&s, [left, 0.0, right, h]);
    }
    let at = g.at.to_pt();
    Some(if g.vertical { ((at, 0.0), (at, h)) } else { ((left, at), (right, at)) })
}

/// The part of a diagonal guide inside a box (points: left, top, right,
/// bottom): its two end points, or None if the line misses the box.
pub fn clip_slant(s: &Slant, b: [f64; 4]) -> Option<((f64, f64), (f64, f64))> {
    let (px, py) = (s.x.to_pt(), s.y.to_pt());
    let (dx, dy) = s.direction();
    // The line is p + t * d; keep the t where it is inside the box.
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for (p, d, lo, hi) in [(px, dx, b[0], b[2]), (py, dy, b[1], b[3])] {
        if d.abs() < 1e-12 {
            if p < lo || p > hi {
                return None;
            }
        } else {
            let (a, c) = ((lo - p) / d, (hi - p) / d);
            t0 = t0.max(a.min(c));
            t1 = t1.min(a.max(c));
        }
    }
    (t0 <= t1).then_some(((px + t0 * dx, py + t0 * dy), (px + t1 * dx, py + t1 * dy)))
}

/// The point of a diagonal guide's line nearest to `p` (points).
pub fn slant_nearest(s: &Slant, p: (f64, f64)) -> (f64, f64) {
    let (px, py) = (s.x.to_pt(), s.y.to_pt());
    let (dx, dy) = s.direction();
    let t = (p.0 - px) * dx + (p.1 - py) * dy;
    (px + t * dx, py + t * dy)
}

/// How far `p` is from a diagonal guide's line (points).
pub fn slant_distance(s: &Slant, p: (f64, f64)) -> f64 {
    let q = slant_nearest(s, p);
    (p.0 - q.0).hypot(p.1 - q.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Document;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    #[test]
    fn a_gap_too_big_never_pushes_columns_past_the_end() {
        let mm = Length::from_mm;
        let cols = split(mm(0.0), mm(100.0), 3, mm(80.0));
        assert!(cols.iter().all(|&(a, b)| a >= mm(0.0) && b <= mm(100.0)), "{cols:?}");
        assert_eq!(cols.last().unwrap().1, mm(100.0), "the last ends at the edge");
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

    #[test]
    fn guide_grids_adapt_to_the_page() {
        use crate::model::{GuideGrid, Size};
        let mut doc = Document::sample_pages(1);
        let pattern = GridPattern::Divide { columns: 3, column_gap: mm(5.0), rows: 1, row_gap: mm(0.0) };
        doc.pages[0].guide_grid = Some(GuideGrid { pattern, fit: GridFit::Margins });
        let xs = |doc: &Document| -> Vec<Length> { grid_guides(doc, 0).iter().filter(|g| g.vertical).map(|g| g.at).collect() };
        // A4 margins 10..200: 60 mm columns.
        assert_eq!(xs(&doc), vec![mm(10.0), mm(70.0), mm(75.0), mm(135.0), mm(140.0), mm(200.0)]);
        // Wider page (310 mm): still 3 columns and 5 mm gaps, now 93.33 mm wide.
        doc.pages[0].width = mm(310.0);
        doc.pages[0].own_size = true;
        let wide = xs(&doc);
        assert_eq!(wide.len(), 6);
        assert_eq!((wide[0], wide[5]), (mm(10.0), mm(300.0)));
        assert_eq!(wide[2] - wide[1], mm(5.0), "the gap stays");
        // Golden ratio of the whole page.
        doc.pages[0].guide_grid = Some(GuideGrid { pattern: GridPattern::Golden, fit: GridFit::Page });
        doc.pages[0].width = Size::a4().width;
        let g = grid_guides(&doc, 0);
        assert!((g[0].at.to_mm() - 80.21286).abs() < 0.0001);
        assert_eq!(g.len(), 4);
    }

    #[test]
    fn diagonal_guides_are_cut_at_the_page_and_measured() {
        // 45 degrees counter-clockwise through the middle of a 100 x 100 pt box.
        let g = Guide::at_angle(Length::from_pt(50.0), Length::from_pt(50.0), 45.0, false);
        let s = g.slant.unwrap();
        let ((x0, y0), (x1, y1)) = clip_slant(&s, [0.0, 0.0, 100.0, 100.0]).unwrap();
        // Counter-clockwise on a page with y downward: from bottom-left to top-right.
        assert!((x0 - 0.0).abs() < 1e-9 && (y0 - 100.0).abs() < 1e-9, "{x0} {y0}");
        assert!((x1 - 100.0).abs() < 1e-9 && (y1 - 0.0).abs() < 1e-9, "{x1} {y1}");
        assert!(clip_slant(&s, [200.0, 0.0, 300.0, 10.0]).is_none(), "misses");
        assert!((slant_distance(&s, (0.0, 0.0)) - 50.0 * 2f64.sqrt()).abs() < 1e-9);
        // Straight angles give straight guides; angles wrap at 180.
        assert_eq!(Guide::at_angle(Length::from_pt(5.0), Length::from_pt(7.0), 90.0, false), Guide::straight(true, Length::from_pt(5.0)));
        assert_eq!(Guide::at_angle(Length::from_pt(5.0), Length::from_pt(7.0), 180.0, false), Guide::straight(false, Length::from_pt(7.0)));
        assert_eq!(Guide::at_angle(Length::from_pt(5.0), Length::from_pt(7.0), -30.0, false).slant.unwrap().angle, 150_000);
    }
}
