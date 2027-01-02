//! The selection box on the whole canvas (owner, 2 Jan 2027): a box dragged
//! from empty space, also from outside the pages, selects what it touches on
//! any page of any canvas, and a page or a canvas that lies completely in it.

use crate::hit::{self, Bounds};
use document::items::Found;
use document::model::{Document, Id};

/// What a selection box selects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Boxed {
    /// Canvases lying completely in it, by their ID.
    pub canvases: Vec<Id>,
    /// Objects it touches on the other pages, and the loose ones.
    pub objects: Vec<(Found, Vec<Id>)>,
    /// The box holds nothing but this one page of a book, completely: the
    /// page itself.
    pub page: Option<Found>,
}

impl Boxed {
    /// With what was selected before (Shift).
    pub fn with(mut self, doc: &Document, before: &[Id]) -> Boxed {
        use crate::across::Home;
        for (id, home) in crate::across::homes(doc, before) {
            match home {
                Home::Canvas(_) if !self.canvases.contains(&id) => self.canvases.push(id),
                Home::On(at) if !self.objects.iter().any(|(_, ids)| ids.contains(&id)) => self.objects.push((at, vec![id])),
                _ => {}
            }
        }
        self
    }

    /// Everything selected, canvases first.
    pub fn ids(&self) -> Vec<Id> {
        self.canvases.iter().chain(self.objects.iter().flat_map(|(_, ids)| ids)).copied().collect()
    }
}

/// What the box `area` (canvas positions) selects: a canvas lying completely
/// in it as a whole (like a frame in Figma), and of everything else each
/// object it touches, on every page.
pub fn in_box(doc: &Document, area: &Bounds) -> Boxed {
    let pages = document::items::page_areas(doc);
    let inside = |b: &Bounds| b.left >= area.left && b.right <= area.right && b.top >= area.top && b.bottom <= area.bottom;
    let mut out = Boxed::default();
    let mut whole_pages = Vec::new();
    let mut others = false;
    for (item, (info, list, _)) in doc.items().enumerate() {
        let mine: Vec<&(Found, Bounds)> = pages.iter().filter(|(f, _)| f.item == item).collect();
        if !mine.is_empty() && mine.iter().all(|(_, b)| inside(b)) {
            out.canvases.push(info.id);
            continue;
        }
        for (page, p) in list.iter().enumerate() {
            let at = Found { item, page };
            let b = mine.iter().find(|(f, _)| *f == at).map(|(_, b)| *b);
            let (left, top) = b.map_or_else(Default::default, |b| (b.left, b.top));
            let here = Bounds { left: area.left - left, right: area.right - left, top: area.top - top, bottom: area.bottom - top };
            let ids: Vec<Id> = p.objects.iter().filter(|o| !o.locked && !o.hidden && hit::bounds(o).is_some_and(|b| b.touches(&here))).map(|o| o.id).collect();
            let whole = b.is_some_and(|b| inside(&b));
            if whole {
                whole_pages.push(at);
            }
            others |= !whole && !ids.is_empty();
            if !ids.is_empty() {
                out.objects.push((at, ids));
            }
        }
    }
    if let ([at], true, false) = (&whole_pages[..], out.canvases.is_empty(), others) {
        out.page = Some(*at);
        out.objects.clear();
    }
    out
}

/// The boxes to show while it is dragged (canvas positions).
pub fn shown(doc: &Document, what: &Boxed) -> Vec<Bounds> {
    let pages = document::items::page_areas(doc);
    let mut out: Vec<Bounds> = pages.iter().filter(|(f, _)| Some(*f) == what.page).map(|(_, b)| *b).collect();
    for id in &what.canvases {
        let item = doc.item_index(*id);
        out.extend(pages.iter().filter(|(f, _)| Some(f.item) == item).map(|(_, b)| *b).reduce(|a, b| a.union(b)));
    }
    for (at, ids) in &what.objects {
        let (left, top) = pages.iter().find(|(f, _)| f == at).map_or_else(Default::default, |(_, b)| (b.left, b.top));
        let Some((_, list, _)) = doc.items().nth(at.item) else { continue };
        let boxes = list[at.page].objects.iter().filter(|o| ids.contains(&o.id)).filter_map(hit::bounds);
        out.extend(boxes.map(|b| Bounds { left: b.left + left, right: b.right + left, top: b.top + top, bottom: b.bottom + top }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::edit::Command;
    use document::items;
    use document::units::Length;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn boxed(doc: &Document, from: (f64, f64), to: (f64, f64)) -> Boxed {
        in_box(doc, &Bounds::from_corners((mm(from.0), mm(from.1)), (mm(to.0), mm(to.1))))
    }

    /// The sample's three pages, and the same again as a second canvas.
    fn two_canvases() -> Document {
        let mut doc = Document::sample_pages(3);
        let copy = items::snapshot(&doc).unwrap();
        let (c, _) = items::insert_copy(&mut doc, copy, items::CopyTo::Beside);
        c.apply(&mut doc).unwrap();
        doc.activate(0);
        doc
    }

    fn area(doc: &Document, item: usize, page: usize) -> [f64; 4] {
        let b = items::page_areas(doc).into_iter().find(|(f, _)| *f == Found { item, page }).unwrap().1;
        [b.left.to_mm(), b.top.to_mm(), b.right.to_mm(), b.bottom.to_mm()]
    }

    #[test]
    fn it_selects_on_every_page_it_touches() {
        let doc = two_canvases();
        // From inside page 1 of the first canvas to inside page 2 of the second.
        let (a, b) = (area(&doc, 0, 0), area(&doc, 1, 1));
        let got = boxed(&doc, (a[0] + 1.0, a[1] + 1.0), (b[0] + 150.0, b[1] + 290.0));
        let places: Vec<Found> = got.objects.iter().map(|(f, _)| *f).collect();
        let want: Vec<Found> = [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(item, page)| Found { item, page }).to_vec();
        assert_eq!(places, want);
        assert!(got.canvases.is_empty() && got.page.is_none());
        assert_eq!(shown(&doc, &got).len(), got.ids().len());
        assert_eq!(boxed(&doc, (-500.0, -500.0), (-400.0, -400.0)), Boxed::default());
    }

    #[test]
    fn whole_canvases_and_a_single_whole_page() {
        let doc = two_canvases();
        let p = area(&doc, 0, 1);
        let one = boxed(&doc, (p[0] - 2.0, p[1] - 2.0), (p[2] + 2.0, p[3] + 2.0));
        assert_eq!((one.page, one.ids()), (Some(Found { item: 0, page: 1 }), Vec::new()));
        let all = boxed(&doc, (-5000.0, -5000.0), (5000.0, 5000.0));
        let ids: Vec<Id> = doc.items().map(|(i, ..)| i.id).collect();
        assert_eq!((all.canvases, all.objects.len()), (ids, 0));
    }

    #[test]
    fn loose_objects_are_found_and_locked_ones_left_out() {
        let mut doc = two_canvases();
        let mut holder = items::loose_item(&mut doc);
        let mut o = doc.pages[0].objects[0].clone();
        o.id = doc.new_id();
        let b = hit::bounds(&o).unwrap();
        document::edit::translate_object(&mut o, mm(-900.0) - b.left, Length::default());
        holder.pages[0].objects.push(o.clone());
        Command::InsertItem { index: 2, item: Box::new(holder) }.apply(&mut doc).unwrap();
        let round = |doc: &Document| boxed(doc, (-910.0, b.top.to_mm() - 5.0), (-890.0, b.bottom.to_mm() + 5.0)).ids();
        assert_eq!(round(&doc), vec![o.id]);
        doc.activate(2);
        doc.pages[0].objects[0].locked = true;
        doc.activate(0);
        assert!(round(&doc).is_empty());
    }
}
