//! Page size settings (the panel when nothing is selected): presets, upright
//! or sideways, the PDF size limits, and turning an edit into a command.
//! The document size comes first; a page can have its own size.

use crate::hit::Bounds;
use crate::snap::RefPoint;
use document::edit::Command;
use document::model::{Document, LayoutGrid, Margins, Size};
use document::units::{Length, Unit};

/// Common page sizes, upright. The A and B sizes are exact halvings (owner's
/// choice, not ISO 216's rounded-down millimetres): A4 is 210 x 297 mm and
/// each next size is the previous one cut in half, so A5 is 148.5 x 210 mm;
/// B sizes are halved from B0 = 1000 x 1414 mm, so B5 is 176.75 x 250 mm.
pub const PRESETS: [(&str, Size); 9] = [
    ("A3", mm(297.0, 420.0)),
    ("A4", mm(210.0, 297.0)),
    ("A5", mm(148.5, 210.0)),
    ("A6", mm(105.0, 148.5)),
    ("B5", mm(176.75, 250.0)),
    ("Letter", inch(8.5, 11.0)),
    ("Legal", inch(8.5, 14.0)),
    ("Tabloid", inch(11.0, 17.0)),
    ("Business card", mm(85.0, 55.0)),
];

/// Sizes in mm with at most two decimals (so the result is exact).
const fn mm(w: f64, h: f64) -> Size {
    Size {
        width: Length::from_units((w * 100.0) as i64 * Length::UNITS_PER_MM / 100),
        height: Length::from_units((h * 100.0) as i64 * Length::UNITS_PER_MM / 100),
    }
}

/// Sizes in inches (whole or half inches, so the result is exact).
const fn inch(w: f64, h: f64) -> Size {
    Size {
        width: Length::from_units((w * 2.0) as i64 * Length::UNITS_PER_INCH / 2),
        height: Length::from_units((h * 2.0) as i64 * Length::UNITS_PER_INCH / 2),
    }
}

/// PDF's limits for a page side (ISO 32000, Annex C): 3 pt to 14,400 pt
/// (about 1.06 mm to exactly 5080 mm).
pub const MIN_SIDE: Length = Length::from_units(3 * Length::UNITS_PER_POINT);
pub const MAX_SIDE: Length = Length::from_units(14_400 * Length::UNITS_PER_POINT);

pub fn within_limits(size: Size) -> bool {
    [size.width, size.height].iter().all(|s| *s >= MIN_SIDE && *s <= MAX_SIDE)
}

/// Sideways = wider than high.
pub fn is_sideways(size: Size) -> bool {
    size.width > size.height
}

/// The same size turned (width and height swapped).
pub fn turned(size: Size) -> Size {
    Size {
        width: size.height,
        height: size.width,
    }
}

/// Which preset this size is, upright or sideways.
pub fn preset_of(size: Size) -> Option<usize> {
    PRESETS
        .iter()
        .position(|(_, p)| *p == size || turned(*p) == size)
}

/// The preset list's text, for example "A4 · 210 × 297 mm" (no rounding).
pub fn preset_label(index: usize, unit: Unit) -> String {
    let (name, size) = PRESETS[index];
    format!(
        "{name} \u{00B7} {} \u{00D7} {} {}",
        unit.format(size.width),
        unit.format(size.height),
        unit.name()
    )
}

/// What the page panel shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageInfo {
    /// Counting from 1.
    pub number: usize,
    pub document: Size,
    pub page: Size,
    pub own_size: bool,
    pub facing: bool,
    /// The document's margins and columns/rows, and the page's own (if any).
    pub margins: Margins,
    pub grid: LayoutGrid,
    pub page_margins: Option<Margins>,
    pub page_grid: Option<LayoutGrid>,
    pub bleed: Margins,
}

pub fn info(doc: &Document, index: usize) -> Option<PageInfo> {
    let page = doc.pages.get(index)?;
    Some(PageInfo {
        number: index + 1,
        document: doc.page_size,
        page: page.size(),
        own_size: page.own_size,
        facing: doc.facing_pages,
        margins: fallback_margins(doc, index),
        grid: fallback_grid(doc, index),
        page_margins: page.margins,
        page_grid: page.grid,
        bleed: doc.bleed,
    })
}

/// The margins a page without its own follows: its master side's when the
/// master has its own (Step 21b), else the document's.
pub fn fallback_margins(doc: &Document, index: usize) -> Margins {
    doc.master_page(index).and_then(|m| m.margins).unwrap_or(doc.margins)
}

/// The columns and rows a page without its own follows (see `fallback_margins`).
pub fn fallback_grid(doc: &Document, index: usize) -> LayoutGrid {
    doc.master_page(index).and_then(|m| m.grid).unwrap_or(doc.grid)
}

/// One side of margins or bleed: 0 top, 1 bottom, 2 inside (left without
/// facing pages), 3 outside (right).
fn with_side(m: Margins, side: u8, value: Length, linked: bool) -> Margins {
    if linked {
        return Margins::all(value);
    }
    let mut m = m;
    match side {
        0 => m.top = value,
        1 => m.bottom = value,
        2 => m.inside = value,
        _ => m.outside = value,
    }
    m
}

/// A typed margin: the document's (`page` None) or a page's own (it then
/// gets its own margins if it had none). `linked`: all four sides. None if
/// unchanged or negative.
pub fn margin_command(doc: &Document, page: Option<usize>, side: u8, value: Length, linked: bool) -> Option<Command> {
    match page {
        None => {
            let new = with_side(doc.margins, side, value, linked);
            (new.is_valid() && new != doc.margins).then_some(Command::SetMargins { page: None, margins: Some(new) })
        }
        Some(i) => {
            let p = doc.pages.get(i)?;
            let old = p.margins.unwrap_or(fallback_margins(doc, i));
            let new = with_side(old, side, value, linked);
            (new.is_valid() && Some(new) != p.margins).then_some(Command::SetMargins { page: Some(p.id), margins: Some(new) })
        }
    }
}

/// A typed column or row setting: `which` 0 columns, 1 column gap, 2 rows,
/// 3 row gap; `count` for 0 and 2, `gap` for 1 and 3. The document's or a
/// page's own. None if unchanged or not allowed (1 to 1000, no negative gaps).
pub fn grid_command(doc: &Document, page: Option<usize>, which: u8, count: Option<u32>, gap: Option<Length>) -> Option<Command> {
    let old = match page {
        None => doc.grid,
        Some(i) => doc.pages.get(i)?.grid.unwrap_or(fallback_grid(doc, i)),
    };
    let mut new = old;
    match which {
        0 => new.columns = count?,
        1 => new.column_gap = gap?,
        2 => new.rows = count?,
        _ => new.row_gap = gap?,
    }
    if !new.is_valid() {
        return None;
    }
    match page {
        None => (new != doc.grid).then_some(Command::SetGrid { page: None, grid: Some(new) }),
        Some(i) => {
            let p = &doc.pages[i];
            (Some(new) != p.grid).then_some(Command::SetGrid { page: Some(p.id), grid: Some(new) })
        }
    }
}

/// A typed bleed side (`linked`: all four). None if unchanged or negative.
pub fn bleed_command(doc: &Document, side: u8, value: Length, linked: bool) -> Option<Command> {
    let new = with_side(doc.bleed, side, value, linked);
    (new.is_valid() && new != doc.bleed).then_some(Command::SetBleed { bleed: new })
}

/// "Own margins, columns and rows" for a page: on = it gets a copy of the
/// document's (to change on its own); off = it follows the document again.
/// One undo step. None if nothing changes.
pub fn own_aids(doc: &Document, page: usize, on: bool) -> Option<Command> {
    let p = doc.pages.get(page)?;
    let has = p.margins.is_some() || p.grid.is_some();
    if on == has {
        return None;
    }
    let (margins, grid) = if on {
        (Some(p.margins.unwrap_or(fallback_margins(doc, page))), Some(p.grid.unwrap_or(fallback_grid(doc, page))))
    } else {
        (None, None)
    };
    Some(Command::Batch(vec![
        Command::SetMargins { page: Some(p.id), margins },
        Command::SetGrid { page: Some(p.id), grid },
    ]))
}

/// A change in the page panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SizeChange {
    /// A preset, keeping the current orientation.
    Preset(usize),
    Width(Length),
    Height(Length),
    /// Both sides at once (a linked width and height).
    Exact(Size),
    Sideways(bool),
}

/// The new size after a change, or None if it is outside PDF's limits.
pub fn changed(size: Size, change: SizeChange) -> Option<Size> {
    let new = match change {
        SizeChange::Preset(i) => {
            let p = PRESETS.get(i)?.1;
            if is_sideways(size) != is_sideways(p) { turned(p) } else { p }
        }
        SizeChange::Width(w) => Size { width: w, ..size },
        SizeChange::Height(h) => Size { height: h, ..size },
        SizeChange::Exact(new) => new,
        SizeChange::Sideways(s) if s != is_sideways(size) && size.width != size.height => turned(size),
        SizeChange::Sideways(_) => size,
    };
    within_limits(new).then_some(new)
}

/// How far the objects move when a page goes from `old` to `new`, so that
/// they keep their place relative to the reference point (top-left: they
/// stay; center: they stay centered; bottom-right: they keep their distance
/// to the bottom-right corner).
fn shift(old: Size, new: Size, anchor: RefPoint) -> (Length, Length) {
    let box_of = |s: Size| Bounds {
        left: Length::from_units(0),
        top: Length::from_units(0),
        right: s.width,
        bottom: s.height,
    };
    let (a, b) = (anchor.of(&box_of(old)), anchor.of(&box_of(new)));
    (b.0 - a.0, b.1 - a.1)
}

/// The size command, then the move of the objects on the resized pages (one step).
fn with_shift(doc: &Document, size: Command, pages: Vec<usize>, old: Size, new: Size, anchor: RefPoint) -> Command {
    let (dx, dy) = shift(old, new, anchor);
    let ids: Vec<_> = pages
        .iter()
        .flat_map(|&i| doc.pages[i].objects.iter().map(|o| o.id))
        .collect();
    if ids.is_empty() || (dx.units() == 0 && dy.units() == 0) {
        return size;
    }
    Command::Batch(vec![size, Command::Move { ids, dx, dy }])
}

/// The command for a change of the document size (`page` None) or of one
/// page's size (it gets its own size). The objects keep their place relative
/// to the reference point `anchor`. None if nothing changes or the size is
/// outside PDF's limits.
pub fn command(doc: &Document, page: Option<usize>, change: SizeChange, anchor: RefPoint) -> Option<Command> {
    match page {
        None => {
            let old = doc.page_size;
            let new = changed(old, change)?;
            let following = (0..doc.pages.len()).filter(|&i| !doc.pages[i].own_size).collect();
            (new != old).then(|| with_shift(doc, Command::SetDocumentPageSize { size: new }, following, old, new, anchor))
        }
        Some(i) => {
            let p = doc.pages.get(i)?;
            let new = changed(p.size(), change)?;
            (new != p.size() || !p.own_size).then(|| {
                with_shift(doc, Command::SetPageSize { id: p.id, size: Some(new) }, vec![i], p.size(), new, anchor)
            })
        }
    }
}

/// "Reset": the page follows the document size again (objects as in `command`).
pub fn reset(doc: &Document, page: usize, anchor: RefPoint) -> Option<Command> {
    let p = doc.pages.get(page)?;
    p.own_size.then(|| {
        with_shift(doc, Command::SetPageSize { id: p.id, size: None }, vec![page], p.size(), doc.page_size, anchor)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm_size(w: f64, h: f64) -> Size {
        Size::mm(w, h)
    }

    #[test]
    fn presets_are_exact() {
        assert_eq!(PRESETS[1].1, Size::a4());
        assert_eq!(PRESETS[0].1, mm_size(297.0, 420.0));
        assert_eq!(PRESETS[2].1, mm_size(148.5, 210.0));
        assert_eq!(PRESETS[3].1, mm_size(105.0, 148.5));
        assert_eq!(PRESETS[4].1, mm_size(176.75, 250.0));
        assert_eq!(PRESETS[5].1, mm_size(215.9, 279.4)); // Letter
        assert_eq!(PRESETS[6].1.height, Length::from_mm(355.6)); // Legal
        assert_eq!(PRESETS[7].1, mm_size(279.4, 431.8)); // Tabloid
    }

    #[test]
    fn labels_show_every_decimal() {
        assert_eq!(preset_label(1, Unit::Mm), "A4 \u{00B7} 210 \u{00D7} 297 mm");
        assert_eq!(preset_label(2, Unit::Mm), "A5 \u{00B7} 148.5 \u{00D7} 210 mm");
        assert_eq!(preset_label(5, Unit::Mm), "Letter \u{00B7} 215.9 \u{00D7} 279.4 mm");
        assert_eq!(preset_label(5, Unit::In), "Letter \u{00B7} 8.5 \u{00D7} 11 in");
    }

    #[test]
    fn sideways_sizes_are_the_same_preset() {
        assert_eq!(preset_of(Size::a4()), Some(1));
        assert_eq!(preset_of(turned(Size::a4())), Some(1));
        assert_eq!(preset_of(mm_size(200.0, 200.0)), None);
    }

    #[test]
    fn a_preset_keeps_the_orientation() {
        let sideways = turned(Size::a4());
        assert_eq!(changed(sideways, SizeChange::Preset(2)), Some(turned(PRESETS[2].1)));
        assert_eq!(changed(Size::a4(), SizeChange::Sideways(true)), Some(sideways));
        assert_eq!(changed(sideways, SizeChange::Sideways(true)), Some(sideways));
    }

    #[test]
    fn sizes_outside_pdf_limits_are_refused() {
        let a4 = Size::a4();
        assert_eq!(changed(a4, SizeChange::Width(Length::from_mm(1.0))), None);
        assert!(changed(a4, SizeChange::Width(Length::from_mm(1.06))).is_some());
        assert!(changed(a4, SizeChange::Width(Length::from_mm(5080.0))).is_some());
        assert_eq!(changed(a4, SizeChange::Width(Length::from_mm(5080.0001))), None);
    }

    #[test]
    fn page_changes_give_the_page_its_own_size() {
        let mut doc = Document::sample_pages(2);
        let c = command(&doc, Some(1), SizeChange::Preset(2), RefPoint::TopLeft).unwrap();
        c.apply(&mut doc).unwrap();
        assert!(doc.pages[1].own_size);
        assert_eq!(doc.pages[1].size(), PRESETS[2].1);
        assert_eq!(doc.pages[0].size(), Size::a4());
        // The document size changes the other page only.
        command(&doc, None, SizeChange::Preset(5), RefPoint::TopLeft).unwrap().apply(&mut doc).unwrap();
        assert_eq!(doc.pages[0].size(), PRESETS[5].1);
        assert_eq!(doc.pages[1].size(), PRESETS[2].1);
        reset(&doc, 1, RefPoint::TopLeft).unwrap().apply(&mut doc).unwrap();
        assert_eq!(doc.pages[1].size(), PRESETS[5].1);
        assert!(reset(&doc, 1, RefPoint::TopLeft).is_none());
        assert!(command(&doc, None, SizeChange::Preset(5), RefPoint::TopLeft).is_none());
    }

    #[test]
    fn objects_keep_their_place_relative_to_the_reference_point() {
        let mut doc = Document::sample_pages(1); // rectangle at (20, 20) mm, 100 x 50
        let x = |doc: &Document| crate::hit::bounds(&doc.pages[0].objects[0]).unwrap().left;
        let y = |doc: &Document| crate::hit::bounds(&doc.pages[0].objects[0]).unwrap().top;
        // A4 -> A5 (61.5 mm narrower, 87 mm lower), centered: half of that.
        let c = command(&doc, None, SizeChange::Preset(2), RefPoint::Center).unwrap();
        c.clone().apply(&mut doc).unwrap();
        assert_eq!(x(&doc), Length::from_mm(20.0 - 30.75));
        assert_eq!(y(&doc), Length::from_mm(20.0 - 43.5));
        // Undo gives back exactly the start.
        let mut start = Document::sample_pages(1);
        let undo = c.apply(&mut start).unwrap();
        undo.apply(&mut start).unwrap();
        assert_eq!(start, Document::sample_pages(1));
        // Bottom-right: the distance to the bottom-right corner stays.
        let mut doc = Document::sample_pages(1);
        command(&doc, None, SizeChange::Preset(2), RefPoint::BottomRight).unwrap().apply(&mut doc).unwrap();
        assert_eq!(x(&doc), Length::from_mm(20.0 - 61.5));
        // Top-left: nothing moves.
        let mut doc = Document::sample_pages(1);
        command(&doc, None, SizeChange::Preset(2), RefPoint::TopLeft).unwrap().apply(&mut doc).unwrap();
        assert_eq!(x(&doc), Length::from_mm(20.0));
    }

    #[test]
    fn margins_columns_and_bleed_from_the_panel() {
        let mut doc = Document::sample_pages(2);
        let mm = Length::from_mm;
        margin_command(&doc, None, 0, mm(15.0), false).unwrap().apply(&mut doc).unwrap();
        assert_eq!(doc.margins.top, mm(15.0));
        assert_eq!(doc.margins.bottom, mm(10.0));
        margin_command(&doc, None, 2, mm(12.0), true).unwrap().apply(&mut doc).unwrap();
        assert_eq!(doc.margins, Margins::all(mm(12.0)), "linked: all four");
        assert!(margin_command(&doc, None, 0, mm(-1.0), false).is_none(), "negative");
        assert!(margin_command(&doc, None, 0, mm(12.0), false).is_none(), "unchanged");
        grid_command(&doc, None, 0, Some(3), None).unwrap().apply(&mut doc).unwrap();
        grid_command(&doc, None, 3, None, Some(mm(4.0))).unwrap().apply(&mut doc).unwrap();
        assert_eq!((doc.grid.columns, doc.grid.row_gap), (3, mm(4.0)));
        assert!(grid_command(&doc, None, 0, Some(0), None).is_none(), "at least one column");
        bleed_command(&doc, 1, mm(5.0), false).unwrap().apply(&mut doc).unwrap();
        assert_eq!((doc.bleed.bottom, doc.bleed.top), (mm(5.0), mm(3.0)));
    }

    #[test]
    fn a_page_gets_its_own_margins_and_can_follow_again() {
        let mut doc = Document::sample_pages(2);
        let mm = Length::from_mm;
        own_aids(&doc, 1, true).unwrap().apply(&mut doc).unwrap();
        assert_eq!(doc.pages[1].margins, Some(doc.margins));
        margin_command(&doc, Some(1), 0, mm(30.0), false).unwrap().apply(&mut doc).unwrap();
        assert_eq!(doc.pages[1].margins.unwrap().top, mm(30.0));
        assert_eq!(doc.margins.top, mm(10.0), "the document is unchanged");
        // Typing into a page without own margins also gives it its own.
        margin_command(&doc, Some(0), 1, mm(25.0), false).unwrap().apply(&mut doc).unwrap();
        assert_eq!(doc.pages[0].margins.unwrap().bottom, mm(25.0));
        own_aids(&doc, 1, false).unwrap().apply(&mut doc).unwrap();
        assert_eq!((doc.pages[1].margins, doc.pages[1].grid), (None, None));
        assert!(own_aids(&doc, 1, false).is_none());
    }
}
