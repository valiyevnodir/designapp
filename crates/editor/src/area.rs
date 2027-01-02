//! The selection box on the whole canvas (owner, 2 Jan 2027): a box dragged
//! from empty space, also from outside the pages, selects what it touches on
//! any page of any canvas, and a page or a canvas that lies completely in it.

use crate::hit::{self, Bounds};
use document::items::Found;
use document::model::{Document, Id};
use document::units::Length;

/// What a selection box selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Boxed {
    Nothing,
    /// A whole canvas, by its place.
    Canvas(usize),
    /// A page of a canvas with several.
    Page(Found),
    /// Objects, all on one page (or the loose ones).
    Objects(Found, Vec<Id>),
}

/// What the box `area` (canvas positions), dragged from `start`, selects:
/// - objects of the page it started on, if it touches any;
/// - else a canvas lying completely in it, else such a page (a box round a
///   frame selects the frame, like Figma);
/// - else what it touches on the page where it touches most.
///
/// With several that fit, the one nearest to where the box started.
pub fn in_box(doc: &Document, area: &Bounds, start: (Length, Length)) -> Boxed {
    let began = document::items::page_at(doc, start.0, start.1);
    let pages = document::items::page_areas(doc);
    let touched = |at: Found, left: Length, top: Length| -> Vec<Id> {
        let Some((_, list, _)) = doc.items().nth(at.item) else { return Vec::new() };
        let here = Bounds { left: area.left - left, right: area.right - left, top: area.top - top, bottom: area.bottom - top };
        let objects = list[at.page].objects.iter();
        objects.filter(|o| !o.locked && !o.hidden && hit::bounds(o).is_some_and(|b| b.touches(&here))).map(|o| o.id).collect()
    };
    if let Some((at, b)) = pages.iter().find(|(f, _)| Some(*f) == began) {
        let ids = touched(*at, b.left, b.top);
        if !ids.is_empty() {
            return Boxed::Objects(*at, ids);
        }
    }
    let far = |b: &Bounds| {
        let off = |v: Length, low: Length, high: Length| (low - v).units().max((v - high).units()).max(0) as i128;
        off(start.0, b.left, b.right).pow(2) + off(start.1, b.top, b.bottom).pow(2)
    };
    let inside = |b: &Bounds| b.left >= area.left && b.right <= area.right && b.top >= area.top && b.bottom <= area.bottom;
    let canvas = |item: usize| pages.iter().filter(|(f, _)| f.item == item).map(|(_, b)| *b).reduce(|a, b| a.union(b));
    let whole = (0..doc.item_count()).filter_map(|i| Some((i, canvas(i)?))).filter(|(_, b)| inside(b)).min_by_key(|(_, b)| far(b));
    if let Some((item, _)) = whole {
        return Boxed::Canvas(item);
    }
    if let Some((at, _)) = pages.iter().filter(|(_, b)| inside(b)).min_by_key(|(_, b)| far(b)) {
        return Boxed::Page(*at);
    }
    let zero = Length::default();
    let loose = document::items::loose_index(doc).map(|item| Found { item, page: 0 });
    let mut best = loose.map(|at| (at, touched(at, zero, zero), 0i128));
    for (at, b) in &pages {
        let (ids, off) = (touched(*at, b.left, b.top), far(b));
        if best.as_ref().is_none_or(|(_, most, near)| ids.len() > most.len() || (ids.len() == most.len() && off < *near)) {
            best = Some((*at, ids, off));
        }
    }
    match best {
        Some((at, ids, _)) if !ids.is_empty() => Boxed::Objects(at, ids),
        _ => Boxed::Nothing,
    }
}

/// The boxes to show while it is dragged (canvas positions).
pub fn shown(doc: &Document, what: &Boxed) -> Vec<Bounds> {
    let pages = document::items::page_areas(doc);
    match what {
        Boxed::Nothing => Vec::new(),
        Boxed::Canvas(i) => pages.iter().filter(|(f, _)| f.item == *i).map(|(_, b)| *b).reduce(|a, b| a.union(b)).into_iter().collect(),
        Boxed::Page(at) => pages.iter().filter(|(f, _)| f == at).map(|(_, b)| *b).collect(),
        Boxed::Objects(at, ids) => {
            let (left, top) = pages.iter().find(|(f, _)| f == at).map_or_else(Default::default, |(_, b)| (b.left, b.top));
            let Some((_, list, _)) = doc.items().nth(at.item) else { return Vec::new() };
            let objects = list[at.page].objects.iter().filter(|o| ids.contains(&o.id)).filter_map(hit::bounds);
            objects.map(|b| Bounds { left: b.left + left, right: b.right + left, top: b.top + top, bottom: b.bottom + top }).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::edit::Command;
    use document::items;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn boxed(doc: &Document, from: (f64, f64), to: (f64, f64)) -> Boxed {
        let (a, b) = ((mm(from.0), mm(from.1)), (mm(to.0), mm(to.1)));
        in_box(doc, &Bounds::from_corners(a, b), a)
    }

    /// The sample's three pages (210 wide, from 0, 0), and the same again as
    /// a second canvas; the first is being worked in.
    fn two_canvases() -> Document {
        let mut doc = Document::sample_pages(3);
        let copy = items::snapshot(&doc).unwrap();
        let (c, _) = items::insert_copy(&mut doc, copy, items::CopyTo::Beside);
        c.apply(&mut doc).unwrap();
        doc.activate(0);
        doc
    }

    #[test]
    fn from_outside_it_selects_on_any_page_of_any_canvas() {
        let doc = two_canvases();
        let areas = items::page_areas(&doc);
        for item in [0, 1] {
            for page in [0, 2] {
                let at = Found { item, page };
                let b = areas.iter().find(|(f, _)| *f == at).unwrap().1;
                // From just left of that page into it.
                let (l, t) = (b.left.to_mm(), b.top.to_mm());
                match boxed(&doc, (l - 5.0, t + 1.0), (l + 100.0, t + 250.0)) {
                    Boxed::Objects(found, ids) => {
                        assert_eq!(found, at);
                        let page = &doc.items().nth(item).unwrap().1[page];
                        assert!(!ids.is_empty() && ids.iter().all(|id| page.objects.iter().any(|o| o.id == *id)));
                        assert_eq!(shown(&doc, &Boxed::Objects(found, ids.clone())).len(), ids.len());
                    }
                    other => panic!("{at:?}: {other:?}"),
                }
            }
        }
        assert_eq!(boxed(&doc, (-50.0, -50.0), (-20.0, -20.0)), Boxed::Nothing);
    }

    #[test]
    fn a_page_or_canvas_completely_inside_is_selected_itself() {
        let doc = two_canvases();
        let areas = items::page_areas(&doc);
        let second = areas.iter().find(|(f, _)| *f == Found { item: 0, page: 1 }).unwrap().1;
        let (top, bottom) = (second.top.to_mm() - 1.0, second.bottom.to_mm() + 1.0);
        assert_eq!(boxed(&doc, (second.left.to_mm() - 5.0, top), (second.right.to_mm() + 5.0, bottom)), Boxed::Page(Found { item: 0, page: 1 }));
        for item in [0, 1] {
            let all = areas.iter().filter(|(f, _)| f.item == item).map(|(_, b)| *b).reduce(|a, b| a.union(b)).unwrap();
            let (from, to) = ((all.left.to_mm() - 2.0, all.top.to_mm() - 2.0), (all.right.to_mm() + 2.0, all.bottom.to_mm() + 2.0));
            assert_eq!(boxed(&doc, from, to), Boxed::Canvas(item));
        }
        // Begun on a page: its own objects, however far the box goes.
        assert!(matches!(boxed(&doc, (1.0, 1.0), (900.0, 1200.0)), Boxed::Objects(Found { item: 0, page: 0 }, _)));
    }

    #[test]
    fn loose_objects_are_found_and_locked_ones_left_out() {
        let mut doc = two_canvases();
        let mut holder = items::loose_item(&mut doc);
        let mut o = doc.pages[0].objects[0].clone();
        o.id = doc.new_id();
        let b = hit::bounds(&o).unwrap();
        holder.pages[0].objects.push(o.clone());
        Command::InsertItem { index: 2, item: Box::new(holder) }.apply(&mut doc).unwrap();
        // (Away from the pages.)
        let (dx, dy) = (mm(-400.0) - b.left, Length::default());
        doc.activate(2);
        Command::Move { ids: vec![o.id], dx, dy }.apply(&mut doc).unwrap();
        doc.activate(0);
        let (t, h) = (b.top.to_mm(), b.bottom.to_mm());
        let round = |doc: &Document| boxed(doc, (-410.0, t - 5.0), (-390.0, h + 5.0));
        assert_eq!(round(&doc), Boxed::Objects(Found { item: 2, page: 0 }, vec![o.id]));
        doc.activate(2);
        doc.pages[0].objects[0].locked = true;
        doc.activate(0);
        assert_eq!(round(&doc), Boxed::Nothing);
    }
}
