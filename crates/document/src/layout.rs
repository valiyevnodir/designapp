//! Auto layout: frames with a layout place their contents by themselves.
//! It runs after every change (see `edit`), so positions inside auto layout
//! frames always follow from their settings, the order, and the items' sizes.
//!
//! - Row: items left to right with `gap` between them; with `wrap` and a
//!   width that is not "hug", a full line continues below (`gap_cross` apart).
//! - Column: the same, top to bottom.
//! - Grid: `columns` items per row; each column as wide as its widest item,
//!   each row as tall as its tallest; `gap` between columns, `gap_cross`
//!   between rows.
//! - Items sit at the start, middle or end across their line (or cell).
//! - Sizes: Hug = contents plus padding; Fixed = unchanged; Fill = the size of
//!   what the frame is in (the frame or group around it, or the page).
//!
//! Sizes include outlines (like everywhere else). Middles are exact to half a
//! length unit.

use crate::bounds::{bounds, bounds_of_all, Bounds};
use crate::edit::translate;
use crate::model::{Direction, Document, Frame, ItemAlign, Layout, Object, ObjectKind, Sizing};
use crate::units::Length;

/// Lay out every auto layout frame in the document.
pub fn relayout(doc: &mut Document) {
    size_text_frames(doc);
    crate::numbers::place_all(doc);
    crate::text::sync_fonts(doc);
    place_frames(doc);
    // Texts that flow come last: where everything is decides where their
    // lines go. One that grows can move what stands beside it in auto
    // layout, which can push other text again; a few rounds settle it.
    for _ in 0..4 {
        if !crate::flow::place(doc) {
            break;
        }
        size_text_frames(doc);
        place_frames(doc);
    }
}

/// Lays out the auto layout frames of every page and master.
fn place_frames(doc: &mut Document) {
    for page in &mut doc.pages {
        let area = Bounds {
            left: Length::default(),
            top: Length::default(),
            right: page.width,
            bottom: page.height,
        };
        relayout_list(&mut page.objects, area);
    }
    for m in &mut doc.masters {
        for side in [&mut m.left, &mut m.right] {
            let area = Bounds { left: Length::default(), top: Length::default(), right: side.width, bottom: side.height };
            relayout_list(&mut side.objects, area);
        }
    }
}

/// Text frames with an automatic size take the size of their text (before
/// auto layout, which places them by their size): auto width = as wide and
/// high as the text; auto height = as high as the text at its width.
fn size_text_frames(doc: &mut Document) {
    use crate::text::TextSizing;
    let mut sizes = Vec::new();
    // Room for every text's layout (a master's text with page numbers is
    // laid out once for each page).
    let (mut texts, mut letters) = (doc.pages.len(), 0);
    for list in doc.object_lists() {
        crate::model::for_each_object(list, &mut |o| {
            if let ObjectKind::Text(t) = &o.kind {
                texts += 1;
                letters += t.story.text.len();
            }
        });
    }
    for used in doc.waiting.iter().filter_map(|i| i.text_use.0.as_ref()) {
        texts += used.1;
        letters += used.2;
    }
    crate::text::keep_layouts(texts, letters);
    // A page's text is measured with its page's number (masters with "#").
    let pages = doc.pages.len();
    for (i, list) in doc.object_lists().enumerate() {
        let page = (i < pages).then(|| doc.pages[i].id);
        crate::model::for_each_object(list, &mut |o| {
            if let ObjectKind::Text(t) = &o.kind {
                // (A text that flows round something gets its height in `flow::place`.)
                if t.sizing != TextSizing::Fixed && t.flow.placed().is_none() {
                    let l = crate::text::on_page(doc, page, || crate::text::layout(doc, t));
                    let width = if t.sizing == TextSizing::AutoWidth { Length::from_pt(l.width as f64) } else { t.width };
                    sizes.push((o.id, width, Length::from_pt(l.height as f64)));
                }
            }
        });
    }
    for (id, width, height) in sizes {
        let target = if doc.find_object(id).is_some() { doc.find_object_mut(id) } else { doc.find_master_object_mut(id) };
        if let Some(Object { kind: ObjectKind::Text(t), .. }) = target {
            if (t.width, t.height) == (width, height) {
                continue;
            }
            resize_text(t, width, height);
        }
    }
}

/// Gives a text frame another size.
pub(crate) fn resize_text(t: &mut crate::text::TextFrame, width: Length, height: Length) {
    // A turned frame grows from its own top-left corner, which stays
    // where it is on the page (where the text starts).
    let corner = |t: &crate::text::TextFrame| {
        let kind = ObjectKind::Text(t.clone());
        crate::turn::matrix_units(&kind).map(|m| m * kurbo::Point::new(t.x.units() as f64, t.y.units() as f64))
    };
    let before = corner(t);
    t.width = width;
    t.height = height;
    if let (Some(a), Some(b)) = (before, corner(t)) {
        t.x = t.x + Length::from_units((a.x - b.x).round() as i64);
        t.y = t.y + Length::from_units((a.y - b.y).round() as i64);
    }
}

fn relayout_list(objects: &mut [Object], area: Bounds) {
    for object in objects {
        relayout_object(object, area);
    }
}

fn relayout_object(object: &mut Object, area: Bounds) {
    match &mut object.kind {
        ObjectKind::Group(g) => {
            // A frame that fills a group fills the box of the group's other contents.
            let others = bounds_of_all(g.children.iter().filter(|c| !fills(c)));
            relayout_list(&mut g.children, others.unwrap_or(area));
        }
        ObjectKind::Frame(f) if f.turn.angle != 0 => layout_turned_frame(f, area),
        ObjectKind::Frame(f) => layout_frame(f, area),
        _ => {}
    }
}

/// A frame turned by an angle: its contents are laid out in the frame's own
/// (upright) space. A copy turned back upright round the frame's middle is
/// laid out; each item of the real frame then only MOVES by what its copy
/// moved, turned back into the page (so the shapes inside never change by
/// turning back and forth), and the frame's box follows its copy.
fn layout_turned_frame(f: &mut Frame, area: Bounds) {
    let angle = f.turn.angle;
    let pivot = ((f.x.units() as f64) + f.width.units() as f64 / 2.0, (f.y.units() as f64) + f.height.units() as f64 / 2.0);
    // The contents first (a frame inside may hug its own contents).
    let inner = inner_area(f);
    relayout_list(&mut f.children, inner);
    let Some(l) = f.layout else { return };
    let mut local = f.clone();
    local.turn.angle = 0;
    for c in &mut local.children {
        crate::turn::turn_object(c, -angle, pivot);
    }
    let middle = |o: &Object| bounds(o).map(|b| crate::turn::middle(&b));
    let before: Vec<Option<(f64, f64)>> = local.children.iter().map(middle).collect();
    if l.width == Sizing::Fill {
        (local.x, local.width) = (area.left, area.right - area.left);
    }
    if l.height == Sizing::Fill {
        (local.y, local.height) = (area.top, area.bottom - area.top);
    }
    place(&mut local, &l);
    // The movements, turned into the page. Tiny ones (rounding from turning
    // back and forth) are left out, so laying out again changes nothing.
    let turn = crate::turn::Turn { angle, ..Default::default() }.matrix((0.0, 0.0));
    let r = |v: f64| Length::from_units(v.round() as i64);
    for ((real, copy), was) in f.children.iter_mut().zip(&local.children).zip(before) {
        let (Some(a), Some(b)) = (was, middle(copy)) else { continue };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        if dx.abs() <= 2.0 && dy.abs() <= 2.0 {
            continue;
        }
        let d = turn * kurbo::Point::new(dx, dy);
        crate::edit::translate_object(real, r(d.x), r(d.y));
    }
    // The box: its size from the copy, its middle turned into the page.
    if (local.x, local.y, local.width, local.height) != (f.x, f.y, f.width, f.height) {
        let m = crate::turn::Turn { angle, ..Default::default() }.matrix(pivot);
        let lm = (local.x.units() as f64 + local.width.units() as f64 / 2.0, local.y.units() as f64 + local.height.units() as f64 / 2.0);
        let pm = m * kurbo::Point::new(lm.0, lm.1);
        f.width = local.width;
        f.height = local.height;
        f.x = r(pm.x - f.width.units() as f64 / 2.0);
        f.y = r(pm.y - f.height.units() as f64 / 2.0);
    }
}

/// Does this object take its size from what it is in?
fn fills(o: &Object) -> bool {
    matches!(&o.kind, ObjectKind::Frame(Frame { layout: Some(l), .. })
        if l.width == Sizing::Fill || l.height == Sizing::Fill)
}

fn layout_frame(f: &mut Frame, area: Bounds) {
    if let Some(l) = f.layout {
        if l.width == Sizing::Fill {
            (f.x, f.width) = (area.left, area.right - area.left);
        }
        if l.height == Sizing::Fill {
            (f.y, f.height) = (area.top, area.bottom - area.top);
        }
    }
    // Contents first (a frame inside may hug its own contents).
    let inner = inner_area(f);
    relayout_list(&mut f.children, inner);
    if let Some(l) = f.layout {
        place(f, &l);
    }
}

/// The frame's box minus its padding.
fn inner_area(f: &Frame) -> Bounds {
    let p = f.layout.map(|l| l.padding).unwrap_or_default();
    Bounds {
        left: f.x + p.left,
        top: f.y + p.top,
        right: f.x + f.width - p.right,
        bottom: f.y + f.height - p.bottom,
    }
}

/// Where something of size `size` starts in `room`: start, middle or end.
fn offset(align: ItemAlign, room: i64) -> i64 {
    match align {
        ItemAlign::Start => 0,
        ItemAlign::Center => room.div_euclid(2),
        ItemAlign::End => room,
    }
}

/// Positions along one axis for blocks of the given sizes in `room` units:
/// with a fixed gap the whole run is placed by `align`; with auto gaps (and
/// room to spare) the first starts at 0, the last ends at `room`, and the gaps
/// are equal (one unit more for the first ones if it does not divide evenly).
/// Returns the start of each block and the length of the whole run.
fn spread(sizes: &[i64], gap: i64, room: Option<i64>, auto: bool, align: ItemAlign) -> (Vec<i64>, i64) {
    let total: i64 = sizes.iter().sum();
    let n = sizes.len() as i64;
    let (gaps, start) = match room {
        Some(r) if auto && n > 1 => {
            let free = (r - total).max(0);
            ((0..n - 1).map(|k| free.div_euclid(n - 1) + i64::from(k < free.rem_euclid(n - 1))).collect::<Vec<_>>(), 0)
        }
        _ => {
            let run = total + gap * (n - 1).max(0);
            (vec![gap; (n - 1).max(0) as usize], room.map_or(0, |r| offset(align, r - run)))
        }
    };
    let mut pos = start;
    let mut out = Vec::with_capacity(sizes.len());
    for (k, size) in sizes.iter().enumerate() {
        out.push(pos);
        pos += size + gaps.get(k).copied().unwrap_or(0);
    }
    let length = total + gaps.iter().sum::<i64>();
    (out, length)
}

/// Place the frame's contents, then set its hugging sizes.
fn place(f: &mut Frame, l: &Layout) {
    let sizes: Vec<(i64, i64)> = f
        .children
        .iter()
        .map(|c| bounds(c).map_or((0, 0), |b| (b.width().units(), b.height().units())))
        .collect();
    let (gap, gap_cross) = (l.gap.units(), l.gap_cross.units());
    let start_x = (f.x + l.padding.left).units();
    let start_y = (f.y + l.padding.top).units();
    // The room inside the padding, along a side that is not hugging.
    let room_w = (l.width != Sizing::Hug).then(|| (f.width - l.padding.left - l.padding.right).units());
    let room_h = (l.height != Sizing::Hug).then(|| (f.height - l.padding.top - l.padding.bottom).units());

    // Each item's top-left, relative to the inside of the padding; and the
    // content's size.
    let mut spots = vec![(0i64, 0i64); sizes.len()];
    let (content_w, content_h) = match l.direction {
        Direction::Grid { columns } => {
            let cols = (columns.max(1) as usize).min(sizes.len().max(1));
            let rows = sizes.len().div_ceil(cols);
            let mut col_w = vec![0i64; cols];
            let mut row_h = vec![0i64; rows];
            for (k, (w, h)) in sizes.iter().enumerate() {
                col_w[k % cols] = col_w[k % cols].max(*w);
                row_h[k / cols] = row_h[k / cols].max(*h);
            }
            let (col_x, width) = spread(&col_w, gap, room_w, l.auto_gap, l.align_x);
            let (row_y, height) = spread(&row_h, gap_cross, room_h, l.auto_gap, l.align_y);
            for (k, (w, h)) in sizes.iter().enumerate() {
                let (c, r) = (k % cols, k / cols);
                spots[k] = (
                    col_x[c] + offset(l.align_x, col_w[c] - w),
                    row_y[r] + offset(l.align_y, row_h[r] - h),
                );
            }
            (width, height)
        }
        Direction::Row | Direction::Column => {
            let row = l.direction == Direction::Row;
            // Along = the direction items follow; across = the other one.
            let along = |s: &(i64, i64)| if row { s.0 } else { s.1 };
            let across = |s: &(i64, i64)| if row { s.1 } else { s.0 };
            let (room_along, room_across) = if row { (room_w, room_h) } else { (room_h, room_w) };
            let (align_along, align_across) = if row { (l.align_x, l.align_y) } else { (l.align_y, l.align_x) };
            let limit = if l.wrap { room_along } else { None };
            // Break into lines.
            let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
            let mut used = 0i64;
            for (k, s) in sizes.iter().enumerate() {
                let line = lines.last_mut().expect("there is always a line");
                let needed = if line.is_empty() { along(s) } else { used + gap + along(s) };
                if limit.is_some_and(|max| needed > max) && !line.is_empty() {
                    lines.push(vec![k]);
                    used = along(s);
                } else {
                    line.push(k);
                    used = needed;
                }
            }
            // The lines themselves are placed across like items in a column.
            let thick: Vec<i64> = lines
                .iter()
                .map(|line| line.iter().map(|k| across(&sizes[*k])).max().unwrap_or(0))
                .collect();
            let (line_pos, depth) = spread(&thick, gap_cross, room_across, false, align_across);
            let mut length = 0i64;
            for (n, line) in lines.iter().enumerate() {
                let line_sizes: Vec<i64> = line.iter().map(|k| along(&sizes[*k])).collect();
                let (pos, len) = spread(&line_sizes, gap, room_along, l.auto_gap, align_along);
                length = length.max(len);
                for (m, k) in line.iter().enumerate() {
                    let cross = line_pos[n] + offset(align_across, thick[n] - across(&sizes[*k]));
                    spots[*k] = if row { (pos[m], cross) } else { (cross, pos[m]) };
                }
            }
            if row { (length, depth) } else { (depth, length) }
        }
    };

    for (child, (sx, sy)) in f.children.iter_mut().zip(spots) {
        if let Some(b) = bounds(child) {
            let dx = Length::from_units(start_x + sx) - b.left;
            let dy = Length::from_units(start_y + sy) - b.top;
            if dx.units() != 0 || dy.units() != 0 {
                translate(child, dx, dy);
            }
        }
    }
    if l.width == Sizing::Hug {
        f.width = Length::from_units(content_w) + l.padding.left + l.padding.right;
    }
    if l.height == Sizing::Hug {
        f.height = Length::from_units(content_h) + l.padding.top + l.padding.bottom;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoxShape, Color, Corner, Padding, Style};

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn square(doc: &mut Document, x: f64, w: f64, h: f64) -> Object {
        Object::new(
            doc.new_id(),
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: mm(x),
                y: mm(x),
                width: mm(w),
                height: mm(h),
                corner: Corner::default(),
                style: Style::fill(Color { r: 0, g: 0, b: 0 }),
            }),
        )
    }

    fn layout(direction: Direction) -> Layout {
        Layout {
            direction,
            wrap: false,
            gap: mm(5.0),
            gap_cross: mm(3.0),
            padding: Padding { top: mm(2.0), right: mm(2.0), bottom: mm(2.0), left: mm(2.0) },
            auto_gap: false,
            align_x: ItemAlign::Start,
            align_y: ItemAlign::Start,
            width: Sizing::Hug,
            height: Sizing::Hug,
        }
    }

    /// A page with one frame at (10, 10) holding squares of the given sizes.
    fn page_with(l: Layout, sizes: &[(f64, f64)]) -> Document {
        let mut doc = Document::new();
        let children: Vec<Object> = sizes.iter().enumerate().map(|(k, (w, h))| square(&mut doc, 50.0 * k as f64, *w, *h)).collect();
        let id = doc.new_id();
        doc.add_page(mm(210.0), mm(297.0)).objects.push(Object::new(
            id,
            ObjectKind::Frame(Frame { turn: Default::default(),
                x: mm(10.0),
                y: mm(10.0),
                width: mm(50.0),
                height: mm(50.0),
                corner: Corner::default(),
                style: Style { fill: None, stroke: None, image: None },
                layout: Some(l),
                children,
            }),
        ));
        relayout(&mut doc);
        doc
    }

    fn frame(doc: &Document) -> &Frame {
        match &doc.pages[0].objects[0].kind {
            ObjectKind::Frame(f) => f,
            _ => panic!("not a frame"),
        }
    }

    fn boxes(doc: &Document) -> Vec<(Length, Length)> {
        frame(doc).children.iter().map(|c| { let b = bounds(c).unwrap(); (b.left, b.top) }).collect()
    }

    #[test]
    fn a_turned_frame_lays_out_along_its_own_direction() {
        let mut doc = page_with(layout(Direction::Row), &[(10.0, 10.0), (20.0, 6.0)]);
        // A quarter turn round the frame's middle: its row now runs upward.
        let f = frame(&doc).clone();
        let pivot = ((f.x.units() + f.width.units() / 2) as f64, (f.y.units() + f.height.units() / 2) as f64);
        crate::turn::turn_object(&mut doc.pages[0].objects[0], 90_000, pivot);
        relayout(&mut doc);
        let once = doc.clone();
        relayout(&mut doc);
        assert_eq!(doc, once, "laying out again changes nothing");
        let middle = |d: &Document, k: usize| crate::turn::middle(&bounds(&frame(d).children[k]).unwrap());
        let (a, b) = (middle(&doc, 0), middle(&doc, 1));
        // A bigger gap pushes the second item further UP the page, not sideways.
        if let ObjectKind::Frame(f) = &mut doc.pages[0].objects[0].kind {
            f.layout.as_mut().unwrap().gap = mm(15.0);
        }
        relayout(&mut doc);
        let (a2, b2) = (middle(&doc, 0), middle(&doc, 1));
        let ten = mm(10.0).units() as f64;
        assert!((b2.1 - (b.1 - ten)).abs() <= 3.0 && (b2.0 - b.0).abs() <= 3.0, "{b:?} -> {b2:?}");
        // The frame hugs: it grew from its own start, so the first item stays.
        assert!((a2.0 - a.0).abs() <= 3.0 && (a2.1 - a.1).abs() <= 3.0, "{a:?} -> {a2:?}");
        let f = frame(&doc);
        assert_eq!((f.width, f.height), (mm(2.0 + 10.0 + 15.0 + 20.0 + 2.0), mm(14.0)), "its own size");
    }

    #[test]
    fn a_row_hugs_its_contents() {
        let doc = page_with(layout(Direction::Row), &[(10.0, 10.0), (20.0, 6.0)]);
        assert_eq!(boxes(&doc), vec![(mm(12.0), mm(12.0)), (mm(27.0), mm(12.0))]);
        let f = frame(&doc);
        assert_eq!((f.width, f.height), (mm(2.0 + 10.0 + 5.0 + 20.0 + 2.0), mm(14.0)));
    }

    #[test]
    fn a_column_with_items_centered_across() {
        let mut l = layout(Direction::Column);
        l.align_x = ItemAlign::Center;
        let doc = page_with(l, &[(10.0, 10.0), (20.0, 6.0)]);
        assert_eq!(boxes(&doc), vec![(mm(17.0), mm(12.0)), (mm(12.0), mm(27.0))]);
    }

    #[test]
    fn a_grid_lines_up_columns_and_rows() {
        let doc = page_with(layout(Direction::Grid { columns: 2 }), &[(10.0, 10.0), (20.0, 6.0), (4.0, 8.0)]);
        // Columns 10 and 20 wide (5 apart); rows 10 and 8 tall (3 apart).
        assert_eq!(boxes(&doc), vec![(mm(12.0), mm(12.0)), (mm(27.0), mm(12.0)), (mm(12.0), mm(25.0))]);
        let f = frame(&doc);
        assert_eq!((f.width, f.height), (mm(39.0), mm(25.0)));
    }

    #[test]
    fn a_fixed_row_wraps() {
        let mut l = layout(Direction::Row);
        l.wrap = true;
        l.width = Sizing::Fixed; // 50 mm: room for 46 inside the padding
        let doc = page_with(l, &[(20.0, 10.0), (20.0, 10.0), (20.0, 10.0)]);
        assert_eq!(boxes(&doc)[2], (mm(12.0), mm(25.0)), "the third goes to the next line");
        assert_eq!(frame(&doc).width, mm(50.0));
    }

    #[test]
    fn fill_takes_the_page_width() {
        let mut l = layout(Direction::Row);
        l.width = Sizing::Fill;
        let doc = page_with(l, &[(10.0, 10.0)]);
        let f = frame(&doc);
        assert_eq!((f.x, f.width), (mm(0.0), mm(210.0)));
    }

    #[test]
    fn layout_is_kept_through_changes_and_undo() {
        let doc = page_with(layout(Direction::Row), &[(10.0, 10.0), (20.0, 6.0)]);
        let first = frame(&doc).children[0].id;
        // Deleting the first item: the second moves to the front, the frame shrinks.
        crate::edit::tests::assert_reversible(&doc, crate::edit::Command::Delete { id: first });
        let mut after = doc.clone();
        crate::edit::Command::Delete { id: first }.apply(&mut after).unwrap();
        assert_eq!(boxes(&after), vec![(mm(12.0), mm(12.0))]);
        assert_eq!(frame(&after).width, mm(24.0));
    }

    #[test]
    fn auto_gaps_spread_items_edge_to_edge() {
        let mut l = layout(Direction::Row);
        l.width = Sizing::Fixed; // 50 mm wide: 46 mm inside the padding
        l.auto_gap = true;
        let doc = page_with(l, &[(10.0, 10.0), (10.0, 10.0), (10.0, 10.0)]);
        // 46 - 30 = 16 mm of room: two gaps of 8 mm.
        assert_eq!(boxes(&doc).iter().map(|b| b.0).collect::<Vec<_>>(), vec![mm(12.0), mm(30.0), mm(48.0)]);
    }

    #[test]
    fn contents_align_inside_a_bigger_frame() {
        let mut l = layout(Direction::Row);
        l.width = Sizing::Fixed;
        l.height = Sizing::Fixed;
        l.align_x = ItemAlign::End;
        l.align_y = ItemAlign::Center;
        let doc = page_with(l, &[(10.0, 10.0), (10.0, 6.0)]);
        // 46 x 46 inside: the 25 mm run ends at the right, centered up/down.
        assert_eq!(boxes(&doc), vec![(mm(33.0), mm(30.0)), (mm(48.0), mm(32.0))]);
    }

    #[test]
    fn auto_sized_text_frames_take_the_size_of_their_text() {
        use crate::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
        let mut doc = Document::sample_pages(1);
        let id = doc.new_id();
        let frame = TextFrame { flow: Default::default(), turn: Default::default(),
            x: mm(10.0),
            y: mm(10.0),
            width: mm(1.0),
            height: mm(1.0),
            sizing: TextSizing::AutoWidth,
            valign: crate::text::VerticalAlign::Top, trim: Default::default(),
            story: Story::plain("Hello\nworld", CharStyle::standard(), ParagraphStyle::standard()),
        };
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Text(frame)));
        relayout(&mut doc);
        let Some(Object { kind: ObjectKind::Text(t), .. }) = doc.find_object(id) else { panic!() };
        // Two lines at 120% of 12 pt = 28.8 pt.
        assert_eq!(t.height, Length::from_pt(28.8));
        assert!(t.width.to_pt() > 20.0 && t.width.to_pt() < 40.0, "{}", t.width.to_pt());
    }
}
