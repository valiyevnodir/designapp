//! The project canvas (owner, 27 Dec 2026): several frames and books in one
//! file. Each is an ITEM: one or more pages with their own page size,
//! margins, columns, bleed, facing pages and numbering, somewhere on an
//! endless canvas. Loose objects outside every item live in an item of
//! their own (`ItemInfo::loose`) that shows no paper.
//!
//! The document's own `pages`, `page_size`, `margins` ... are those of the
//! item being worked in (`Document::item`); the others wait in
//! `Document::waiting` (like the real pages while a master is edited).
//! `Document::activate` changes places. Files are saved with the first item
//! active, so a file with one item looks as it always did.
//!
//! Text styles, masters, unit and ppi are shared by all items. An item that
//! changes one keeps its own version ("detached"): while the item waits,
//! `Own` holds ITS versions; while it is active, the document's fields hold
//! them and `Own` holds the SHARED ones. Changing places swaps the two.

use crate::bounds::{bounds_of_all, Bounds};
use crate::edit::{Command, Parent};
use crate::model::{Document, Id, LayoutGrid, Margins, Master, Object, Page, Size};
use crate::styles::TextStyle;
use crate::units::{Density, Length, Unit};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;


/// What an item is besides its pages.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ItemInfo {
    /// 0 for the item a document starts with.
    #[serde(default)]
    pub id: Id,
    /// Empty: the first one, shown as "Canvas 1" (`shown_name`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Where the middle of its column of pages (the spine of a book) and its
    /// first page's top edge are on the canvas.
    #[serde(default)]
    pub x: Length,
    #[serde(default)]
    pub y: Length,
    /// The holder of the loose objects: its one page has no paper, and its
    /// top-left corner is the canvas's own 0, 0. At most one, always last.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub loose: bool,
}

impl ItemInfo {
    pub fn is_plain(&self) -> bool {
        *self == ItemInfo::default()
    }
}

/// An item's own density (which may be "not decided").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnPpi {
    pub ppi: Option<Density>,
}

/// The settings an item does not share (see the top of this file).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Own {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<Unit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ppi: Option<OwnPpi>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<TextStyle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masters: Vec<Master>,
}

impl Own {
    pub fn is_empty(&self) -> bool {
        *self == Own::default()
    }
}

/// One shared setting that an item can have its own version of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shared {
    Unit,
    Ppi,
    Style(String),
    Master(Id),
}

/// The font files an item's text uses, and how much text it has: known while
/// it waits, so a letter typed elsewhere does not go through it again.
/// (Worked out, never saved; any two count as the same.)
#[derive(Debug, Clone, Default)]
pub struct TextUse(pub(crate) Option<std::sync::Arc<(Vec<String>, usize, usize)>>);

impl PartialEq for TextUse {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// An item that waits while another one is worked in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub info: ItemInfo,
    pub page_size: Size,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub facing_pages: bool,
    pub margins: Margins,
    #[serde(default)]
    pub grid: LayoutGrid,
    pub bleed: Margins,
    pub pages: Vec<Page>,
    #[serde(default, skip_serializing_if = "Own::is_empty")]
    pub own: Own,
    #[serde(skip)]
    pub text_use: TextUse,
}

impl Item {
    /// The canvas area its pages cover (None without pages, or for loose objects).
    pub fn area(&self) -> Option<Bounds> {
        area_of(&self.info, &self.pages, self.facing_pages)
    }
}

fn area_of(info: &ItemInfo, pages: &[Page], facing: bool) -> Option<Bounds> {
    if info.loose {
        return None;
    }
    let at = crate::pages::column(pages, facing);
    let boxes = pages.iter().zip(at).map(|(p, (x, y))| Bounds {
        left: info.x + x,
        top: info.y + y,
        right: info.x + x + p.width,
        bottom: info.y + y + p.height,
    });
    boxes.reduce(Bounds::union)
}

/// The same master, whatever the page size it is shown at (automatic page
/// numbers move with the page's edges).
fn same_master(a: &Master, b: &Master) -> bool {
    let object = |x: &Object, y: &Object| match (&x.auto_number, &y.auto_number) {
        (Some(p), Some(q)) => x.id == y.id && p == q,
        _ => x == y,
    };
    let side = |x: &Page, y: &Page| {
        (x.margins, x.grid, &x.guides, x.guide_grid) == (y.margins, y.grid, &y.guides, y.guide_grid)
            && x.objects.len() == y.objects.len()
            && x.objects.iter().zip(&y.objects).all(|(p, q)| object(p, q))
    };
    (a.id, &a.name, a.one_page, a.shows_left) == (b.id, &b.name, b.one_page, b.shows_left) && side(&a.left, &b.left) && side(&a.right, &b.right)
}

/// The shared settings before a change (`Document::note_own_versions`).
pub(crate) struct Before {
    unit: Unit,
    ppi: Option<Density>,
    styles: Vec<TextStyle>,
    masters: Vec<Master>,
}

impl Document {
    /// How many items there are (loose objects count as one).
    pub fn item_count(&self) -> usize {
        self.waiting.len() + 1
    }

    /// Every item in order: its info, pages and facing pages.
    pub fn items(&self) -> impl Iterator<Item = (&ItemInfo, &[Page], bool)> {
        let (before, after) = self.waiting.split_at(self.place.min(self.waiting.len()));
        let show = |i| -> (&ItemInfo, &[Page], bool) {
            let i: &Item = i;
            (&i.info, &i.pages[..], i.facing_pages)
        };
        before.iter().map(show).chain(std::iter::once((&self.item, self.real_pages(), self.facing_pages))).chain(after.iter().map(show))
    }

    /// The place of the item with this ID.
    pub fn item_index(&self, id: Id) -> Option<usize> {
        self.items().position(|(info, _, _)| info.id == id)
    }

    /// Pages of all items together.
    pub fn page_total(&self) -> usize {
        self.items().filter(|(i, _, _)| !i.loose).map(|(_, p, _)| p.len()).sum()
    }

    /// Every object list of every item (for walks that must miss nothing:
    /// fonts and pictures), the active item's first.
    pub fn every_list(&self) -> impl Iterator<Item = &Vec<Object>> {
        fn sides(masters: &[Master]) -> impl Iterator<Item = &Vec<Object>> {
            masters.iter().flat_map(|m| [&m.left.objects, &m.right.objects])
        }
        self.object_lists()
            .chain(sides(&self.own.masters))
            .chain(self.waiting.iter().flat_map(|i| i.pages.iter().map(|p| &p.objects).chain(sides(&i.own.masters))))
    }

    /// Work in the item at `index`; the active one waits. False while a
    /// master is edited, or when there is no such item.
    pub fn activate(&mut self, index: usize) -> bool {
        if index == self.place {
            return true;
        }
        if self.editing.is_some() || index >= self.item_count() {
            return false;
        }
        self.forget_equal();
        self.swap_own();
        let me = Item {
            info: std::mem::take(&mut self.item),
            page_size: self.page_size,
            facing_pages: self.facing_pages,
            margins: self.margins,
            grid: self.grid,
            bleed: self.bleed,
            pages: std::mem::take(&mut self.pages),
            own: std::mem::take(&mut self.own),
            text_use: std::mem::take(&mut self.text_use),
        };
        self.waiting.insert(self.place, me);
        let next = self.waiting.remove(index);
        self.place = index;
        self.item = next.info;
        self.page_size = next.page_size;
        self.facing_pages = next.facing_pages;
        self.margins = next.margins;
        self.grid = next.grid;
        self.bleed = next.bleed;
        self.pages = next.pages;
        self.own = next.own;
        self.text_use = next.text_use;
        self.swap_own();
        // Master sides are as big as the active item's pages.
        for m in &mut self.masters {
            for side in [&mut m.left, &mut m.right] {
                side.width = self.page_size.width;
                side.height = self.page_size.height;
            }
        }
        crate::numbers::place_all(self);
        true
    }

    /// Swaps the active item's own versions and the shared ones.
    fn swap_own(&mut self) {
        if let Some(u) = &mut self.own.unit {
            std::mem::swap(u, &mut self.display_unit);
        }
        if let Some(p) = &mut self.own.ppi {
            std::mem::swap(&mut p.ppi, &mut self.ppi);
        }
        for s in &mut self.own.styles {
            if let Some(t) = self.text_styles.iter_mut().find(|t| t.id == s.id) {
                std::mem::swap(s, t);
            }
        }
        for m in &mut self.own.masters {
            if let Some(t) = self.masters.iter_mut().find(|t| t.id == m.id) {
                std::mem::swap(m, t);
            }
        }
    }

    /// Own versions that are the same as the shared ones again (after an
    /// undo) are shared again. (While the item is active.)
    fn forget_equal(&mut self) {
        let mut own = std::mem::take(&mut self.own);
        own.unit = own.unit.filter(|_| self.is_detached_in(&own, &Shared::Unit));
        own.ppi = own.ppi.filter(|_| self.is_detached_in(&own, &Shared::Ppi));
        let keep: Vec<bool> = own.styles.iter().map(|s| self.is_detached_in(&own, &Shared::Style(s.id.clone()))).collect();
        let mut k = keep.iter();
        own.styles.retain(|_| *k.next().unwrap_or(&false));
        let keep: Vec<bool> = own.masters.iter().map(|m| self.is_detached_in(&own, &Shared::Master(m.id))).collect();
        let mut k = keep.iter();
        own.masters.retain(|_| *k.next().unwrap_or(&false));
        self.own = own;
    }

    fn is_detached_in(&self, own: &Own, what: &Shared) -> bool {
        match what {
            Shared::Unit => own.unit.is_some_and(|u| u != self.display_unit),
            Shared::Ppi => own.ppi.is_some_and(|p| p.ppi != self.ppi),
            Shared::Style(id) => own.styles.iter().find(|s| s.id == *id).is_some_and(|s| self.text_styles.iter().any(|t| t.id == *id && t != s)),
            Shared::Master(id) => own.masters.iter().find(|m| m.id == *id).is_some_and(|m| {
                self.masters.iter().find(|t| t.id == *id).is_some_and(|t| self.is_being_edited(*id) || !same_master(m, t))
            }),
        }
    }

    fn is_being_edited(&self, master: Id) -> bool {
        self.editing.as_ref().is_some_and(|e| e.master == master)
    }

    /// Has the active item its own version of this?
    pub fn is_detached(&self, what: &Shared) -> bool {
        if let (Shared::Master(id), true) = (what, self.editing.is_some()) {
            // (Its sides are the pages now.)
            return self.is_being_edited(*id) && self.own.masters.iter().any(|m| m.id == *id) && self.saved_form_here().is_detached(what);
        }
        self.is_detached_in(&self.own, what)
    }

    fn saved_form_here(&self) -> Document {
        let mut doc = self.clone();
        doc.leave_editing();
        doc
    }

    /// The document as it is saved: the first item active, no master being
    /// edited, nothing kept that is the same as the shared version.
    pub fn saved_form(&self) -> Cow<'_, Document> {
        if self.editing.is_none() && self.place == 0 && self.own.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut doc = self.clone();
        doc.leave_editing();
        doc.activate(0);
        doc.forget_equal();
        Cow::Owned(doc)
    }

    /// Only a file with several items has anything to detach from.
    /// (A command that sets the own versions itself is left alone.)
    pub(crate) fn before_change(&self, command: &Command) -> Option<Before> {
        fn sets_own(c: &Command) -> bool {
            match c {
                Command::SetOwn { .. } | Command::SetWhole { .. } => true,
                Command::Batch(all) => all.iter().any(sets_own),
                _ => false,
            }
        }
        (!self.waiting.is_empty() && !sets_own(command)).then(|| Before { unit: self.display_unit, ppi: self.ppi, styles: self.text_styles.clone(), masters: self.masters.clone() })
    }

    /// After a change: every shared setting that now differs from `before`
    /// becomes the active item's own; the shared version stays as it was.
    pub(crate) fn note_own_versions(&mut self, before: Before) {
        if self.waiting.is_empty() {
            return;
        }
        if before.unit != self.display_unit && self.own.unit.is_none() {
            self.own.unit = Some(before.unit);
        }
        if before.ppi != self.ppi && self.own.ppi.is_none() {
            self.own.ppi = Some(OwnPpi { ppi: before.ppi });
        }
        for old in before.styles {
            let changed = self.text_styles.iter().any(|s| s.id == old.id && *s != old);
            if changed && !self.own.styles.iter().any(|s| s.id == old.id) {
                self.own.styles.push(old);
            }
        }
        for old in before.masters {
            let changed = self.masters.iter().any(|m| m.id == old.id && !same_master(m, &old));
            if changed && !self.own.masters.iter().any(|m| m.id == old.id) {
                self.own.masters.push(old);
            }
        }
    }
}

/// An item's name; it never changes by itself.
pub fn shown_name(info: &ItemInfo) -> String {
    if info.name.is_empty() { "Canvas 1".to_string() } else { info.name.clone() }
}

fn is_plain_name(name: &str) -> bool {
    name.strip_prefix("Canvas ").is_some_and(|n| n.parse::<u32>().is_ok())
}

/// "Canvas 2", "Canvas 3" ...: the number after the highest one in use.
fn next_name(doc: &Document) -> String {
    let highest = doc.items().filter(|(i, ..)| !i.loose).filter_map(|(i, ..)| shown_name(i).strip_prefix("Canvas ")?.parse::<u32>().ok()).max();
    format!("Canvas {}", highest.unwrap_or(0).saturating_add(1))
}

/// Items saved without a name (before 28 Dec 2026) get theirs.
pub(crate) fn name_all(doc: &mut Document) {
    for i in 0..doc.waiting.len() {
        if doc.waiting[i].info.name.is_empty() && !doc.waiting[i].info.loose {
            doc.waiting[i].info.name = next_name(doc);
        }
    }
}

/// What lies on the canvas itself: the items, and each loose object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    Item(usize),
    Loose(Id),
}

/// Everything on the canvas in the order it was made.
pub fn top_level(doc: &Document) -> Vec<Top> {
    let mut all: Vec<(Id, Top)> = Vec::new();
    for (index, (info, pages, _)) in doc.items().enumerate() {
        if info.loose {
            all.extend(pages[0].objects.iter().map(|o| (o.id, Top::Loose(o.id))));
        } else {
            all.push((info.id, Top::Item(index)));
        }
    }
    all.sort_by_key(|(id, _)| *id);
    all.into_iter().map(|(_, t)| t).collect()
}

/// The area of the active item's pages on the canvas.
pub fn active_area(doc: &Document) -> Option<Bounds> {
    area_of(&doc.item, doc.real_pages(), doc.facing_pages)
}

/// Where the pages of every item lie on the canvas, and what is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub item: usize,
    pub page: usize,
}

/// The page (of any item) under a canvas point.
pub fn page_at(doc: &Document, x: Length, y: Length) -> Option<Found> {
    for (item, (info, pages, facing)) in doc.items().enumerate() {
        if info.loose {
            continue;
        }
        for (page, (p, (px, py))) in pages.iter().zip(crate::pages::column(pages, facing)).enumerate() {
            let (left, top) = (info.x + px, info.y + py);
            if x >= left && x <= left + p.width && y >= top && y <= top + p.height {
                return Some(Found { item, page });
            }
        }
    }
    None
}

/// Every page of every item (no loose holder) with its canvas area.
pub fn page_areas(doc: &Document) -> Vec<(Found, Bounds)> {
    let mut out = Vec::new();
    for (item, (info, pages, facing)) in doc.items().enumerate().filter(|(_, (i, _, _))| !i.loose) {
        for (page, (p, (px, py))) in pages.iter().zip(crate::pages::column(pages, facing)).enumerate() {
            let (left, top) = (info.x + px, info.y + py);
            out.push((Found { item, page }, Bounds { left, top, right: left + p.width, bottom: top + p.height }));
        }
    }
    out
}

/// The page closest to a box on the canvas (its middle).
pub fn nearest_page(doc: &Document, b: &Bounds) -> Option<(Found, Bounds)> {
    let mid = |a: Length, z: Length| (a.units() + z.units()) / 2;
    let (x, y) = (mid(b.left, b.right), mid(b.top, b.bottom));
    let off = |v: i64, low: Length, high: Length| (low.units() - v).max(0).max(v - high.units()) as i128;
    page_areas(doc).into_iter().min_by_key(|(_, p)| off(x, p.left, p.right).pow(2) + off(y, p.top, p.bottom).pow(2))
}

/// The commands' own holder of loose objects: an item with one paperless page.
pub fn loose_item(doc: &mut Document) -> Item {
    let one = Length::from_mm(1.0);
    let size = Size { width: one, height: one };
    let zero = Length::from_units(0);
    let none = Margins::all(zero);
    let page = Page::blank(doc.new_id(), size, Vec::new());
    Item {
        info: ItemInfo { id: doc.new_id(), loose: true, ..ItemInfo::default() },
        page_size: size,
        facing_pages: false,
        margins: none,
        grid: LayoutGrid::default(),
        bleed: none,
        pages: vec![page],
        own: Own::default(),
        text_use: TextUse::default(),
    }
}

/// Where the holder of the loose objects is, if there is one.
pub fn loose_index(doc: &Document) -> Option<usize> {
    doc.items().position(|(i, _, _)| i.loose)
}

/// A new item with one empty page like the active item's (its size,
/// margins, columns and bleed; A4 when loose objects are worked in), to the
/// right of everything.
pub fn new_item(doc: &mut Document) -> (Command, Id) {
    let plain = Document::new();
    let from = if doc.item.loose { &plain } else { &*doc };
    let (page_size, margins, grid, bleed) = (from.page_size, from.margins, from.grid, from.bleed);
    let id = doc.new_id();
    let page = Page::blank(doc.new_id(), page_size, Vec::new());
    let name = next_name(doc);
    let item = Item { info: ItemInfo { id, name, ..ItemInfo::default() }, page_size, facing_pages: false, margins, grid, bleed, pages: vec![page], own: Own::default(), text_use: TextUse::default() };
    (insert_right(doc, item, None), id)
}

/// The active item as it would wait: for the clipboard, or to copy it.
pub fn snapshot(doc: &Document) -> Option<Item> {
    if doc.item.loose || doc.editing.is_some() {
        return None;
    }
    let mut waiting = doc.clone();
    waiting.forget_equal();
    waiting.swap_own();
    Some(Item {
        info: waiting.item,
        page_size: doc.page_size,
        facing_pages: doc.facing_pages,
        margins: doc.margins,
        grid: doc.grid,
        bleed: doc.bleed,
        pages: waiting.pages,
        own: waiting.own,
        text_use: TextUse::default(),
    })
}

/// New IDs for an item's pages and objects. (Its own versions of masters
/// keep the shared ones' IDs.) Linked frames keep pointing at each other.
fn new_ids(doc: &mut Document, item: &mut Item) {
    let mut new_ids = std::collections::HashMap::new();
    for page in &mut item.pages {
        page.id = doc.new_id();
        for o in &mut page.objects {
            let mut old = Vec::new();
            crate::model::for_each_object(std::slice::from_ref(o), &mut |x| old.push(x.id));
            doc.renumber(o);
            let mut i = 0;
            crate::model::for_each_object(std::slice::from_ref(o), &mut |x| {
                new_ids.insert(old[i], x.id);
                i += 1;
            });
        }
    }
    crate::flow::renamed(&mut item.pages, &new_ids);
}

/// `now` with one item as it was in `then` (another version of the same
/// file): in the place of the one it is now, or (`beside`: its name) as a
/// new item. Shared styles, masters, unit and ppi that are different now
/// become its own; those deleted since come back. None: `then` has no such
/// item, or (in its place) `now` has none.
pub fn with_item_from(now: &Document, then: &Document, id: Id, beside: Option<String>) -> Option<Document> {
    let mut new = now.clone();
    new.leave_editing();
    let mut then = then.clone();
    then.leave_editing();
    let index = then.item_index(id)?;
    then.activate(index);
    let here = new.item_index(id);
    if beside.is_none() && here.is_none() {
        return None;
    }
    // The versions shared now (the active item may show its own).
    let shared = |list: &[TextStyle], own: &[TextStyle]| -> Vec<TextStyle> { list.iter().map(|s| own.iter().find(|o| o.id == s.id).unwrap_or(s).clone()).collect() };
    let styles = shared(&new.text_styles, &new.own.styles);
    let masters: Vec<Master> = new.masters.iter().map(|m| new.own.masters.iter().find(|o| o.id == m.id).unwrap_or(m).clone()).collect();
    let unit = new.own.unit.unwrap_or(new.display_unit);
    let ppi = new.own.ppi.map_or(new.ppi, |p| p.ppi);
    let own = Own {
        unit: (then.display_unit != unit).then_some(then.display_unit),
        ppi: (then.ppi != ppi).then_some(OwnPpi { ppi: then.ppi }),
        styles: then.text_styles.iter().filter(|s| styles.iter().any(|t| t.id == s.id && t != *s)).cloned().collect(),
        masters: then.masters.iter().filter(|m| masters.iter().any(|t| t.id == m.id && !same_master(m, t))).cloned().collect(),
    };
    new.text_styles.extend(then.text_styles.iter().filter(|s| !styles.iter().any(|t| t.id == s.id)).cloned());
    let back: Vec<Master> = then.masters.iter().filter(|m| !masters.iter().any(|t| t.id == m.id) && then.pages.iter().any(|p| p.master == Some(m.id))).cloned().collect();
    new.masters.extend(back);
    let mut item = Item {
        info: then.item.clone(),
        page_size: then.page_size,
        facing_pages: then.facing_pages,
        margins: then.margins,
        grid: then.grid,
        bleed: then.bleed,
        pages: then.pages.clone(),
        own,
        text_use: TextUse::default(),
    };
    if let Some(name) = beside {
        // (Loose objects have one holder in a file: theirs cannot be beside.)
        if item.info.loose {
            return None;
        }
        let (command, id) = insert_copy(&mut new, item, CopyTo::Beside);
        command.apply(&mut new).ok()?;
        let index = new.item_index(id)?;
        new.activate(index);
        new.item.name = name;
        return Some(new);
    }
    let here = here?;
    // It keeps the place and name it has now.
    let info = new.items().nth(here)?.0.clone();
    item.info = info;
    // Take out what is there now.
    if here == new.place {
        new.waiting.insert(here, item);
        new.activate(here + 1);
        // (The old one waits where it was.)
        new.waiting.remove(here);
        new.place = here;
    } else {
        let at = if here < new.place { here } else { here - 1 };
        new.waiting[at] = item;
        new.activate(here);
    }
    // An object that is on another canvas now cannot have the same ID twice.
    let mut mine = Vec::new();
    for p in &new.pages {
        mine.push(p.id);
        crate::model::for_each_object(&p.objects, &mut |o| mine.push(o.id));
    }
    let mut others = std::collections::HashSet::new();
    for i in &new.waiting {
        for p in &i.pages {
            others.insert(p.id);
            crate::model::for_each_object(&p.objects, &mut |o| {
                others.insert(o.id);
            });
        }
    }
    new.next_id = new.next_id.max(then.next_id);
    if mine.iter().any(|id| others.contains(id)) {
        let mut me = snapshot_pages(&mut new);
        new_ids(&mut new, &mut me);
        new.pages = me.pages;
    }
    let place = new.place;
    place_text_of(&mut new, place);
    Some(new)
}

/// The active item's pages, taken out for `new_ids`.
fn snapshot_pages(doc: &mut Document) -> Item {
    Item {
        info: doc.item.clone(),
        page_size: doc.page_size,
        facing_pages: doc.facing_pages,
        margins: doc.margins,
        grid: doc.grid,
        bleed: doc.bleed,
        pages: std::mem::take(&mut doc.pages),
        own: Own::default(),
        text_use: TextUse::default(),
    }
}

/// Where a copied item goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyTo {
    /// Right of the item it was copied from (or the nearest free place).
    Beside,
    /// Moved this far from it (Alt+drag), sliding to a free place.
    Moved(Length, Length),
}

/// A copy of an item of this file (`snapshot`) with new IDs.
pub fn insert_copy(doc: &mut Document, mut item: Item, to: CopyTo) -> (Command, Id) {
    // Masters deleted since it was copied: its pages do without.
    let known: Vec<Id> = doc.masters.iter().map(|m| m.id).collect();
    item.own.masters.retain(|m| known.contains(&m.id));
    for page in &mut item.pages {
        page.master = page.master.filter(|m| known.contains(m));
    }
    new_ids(doc, &mut item);
    let from = item.area();
    let id = doc.new_id();
    if is_plain_name(&shown_name(&item.info)) {
        item.info.name = next_name(doc);
    }
    item.info.id = id;
    if let (CopyTo::Moved(dx, dy), Some(a)) = (to, from) {
        let there = Bounds { left: a.left + dx, right: a.right + dx, top: a.top + dy, bottom: a.bottom + dy };
        let slide = free_place(&taken_by_others(doc, id), &there, item.pages.len() > 1, -dx);
        (item.info.x, item.info.y) = (item.info.x + dx + slide, item.info.y + dy);
        let index = loose_index(doc).unwrap_or(doc.item_count());
        return (Command::InsertItem { index, item: Box::new(item) }, id);
    }
    (insert_right(doc, item, from), id)
}

/// A copy of the active item with new IDs, to its right (or the nearest
/// free place).
pub fn duplicate(doc: &mut Document) -> Option<(Command, Id)> {
    let item = snapshot(doc)?;
    Some(insert_copy(doc, item, CopyTo::Beside))
}

/// Puts an item right of `beside` (else right of everything), sliding to
/// the nearest free place.
fn insert_right(doc: &Document, mut item: Item, beside: Option<Bounds>) -> Command {
    let gap = Length::from_mm(crate::pages::GAP_MM);
    let all: Vec<Bounds> = doc.items().filter_map(|(i, p, f)| area_of(i, p, f)).collect();
    let right = beside.map(|b| b.right).or(all.iter().map(|b| b.right).max()).unwrap_or_default();
    let top = beside.map(|b| b.top).or(area_of(&doc.item, doc.real_pages(), doc.facing_pages).map(|b| b.top)).unwrap_or_default();
    (item.info.x, item.info.y) = (Length::from_units(0), top);
    if let Some(own) = item.area() {
        item.info.x = right + gap - own.left;
    }
    // Always on to the right, until there is room.
    let taken = taken_by_others(doc, item.info.id);
    let strip = item.pages.len() > 1;
    while let Some((t, a)) = item.area().and_then(|a| Some((taken.iter().find(|t| in_the_way(t, &(a, strip)))?.0, a))) {
        item.info.x = item.info.x + t.right + gap - a.left;
    }
    // No room before the canvas ends: the nearest free place instead.
    if let Some(a) = item.area() {
        let (dx, _) = into_canvas(&a);
        if dx != Length::default() {
            let there = Bounds { left: a.left + dx, right: a.right + dx, ..a };
            item.info.x = item.info.x + dx + free_place(&taken, &there, strip, Length::default());
        }
    }
    let index = loose_index(doc).unwrap_or(doc.item_count());
    Command::InsertItem { index, item: Box::new(item) }
}

/// An item's area, and whether the strip below it is kept for its pages.
type Taken = (Bounds, bool);

fn taken_by_others(doc: &Document, except: Id) -> Vec<Taken> {
    doc.items().filter(|(i, _, _)| i.id != except).filter_map(|(i, p, f)| Some((area_of(i, p, f)?, p.len() > 1))).collect()
}

/// Are these in each other's way (one over the other, or in the strip below
/// the other's pages)? Touching is fine.
fn in_the_way(a: &Taken, b: &Taken) -> bool {
    let beside = a.0.right <= b.0.left || b.0.right <= a.0.left;
    let above = |p: &Taken, q: &Taken| !p.1 && p.0.bottom <= q.0.top;
    !beside && !above(a, b) && !above(b, a)
}

/// How far sideways an item at `area` has to slide to the nearest free
/// place (0 when it is free where it is). `lean`: where it came from, so
/// that of two places equally near the one on that side wins.
fn free_place(taken: &[Taken], area: &Bounds, strip: bool, lean: Length) -> Length {
    let moved = |dx: Length| Bounds { left: area.left + dx, right: area.right + dx, ..*area };
    let free = |dx: Length| into_canvas(&moved(dx)).0 == Length::default() && !taken.iter().any(|t| in_the_way(t, &(moved(dx), strip)));
    let zero = Length::from_units(0);
    if free(zero) {
        return zero;
    }
    let gap = Length::from_mm(crate::pages::GAP_MM);
    taken
        .iter()
        .flat_map(|(t, _)| [t.right + gap - area.left, t.left - gap - area.right])
        .filter(|dx| free(*dx))
        .min_by_key(|dx| (dx.units().abs(), (*dx - lean).units().abs()))
        .unwrap_or(zero)
}

/// The canvas ends this far from its middle, each way: 1 x 1 km (owner,
/// 29 Dec 2026).
pub const CANVAS_HALF_MM: f64 = 500_000.0;
/// Farther than this from every page, a loose object's size can be visibly
/// off in other programs that open the file.
pub const FAR_MM: f64 = 30_000.0;

/// How far a box has to move to be on the canvas (one larger than the
/// canvas: its left and top edge are).
pub fn into_canvas(b: &Bounds) -> (Length, Length) {
    let end = Length::from_mm(CANVAS_HALF_MM);
    let zero = Length::default();
    let axis = |lo: Length, hi: Length| {
        let back = (end - hi).min(zero);
        back + (-end - (lo + back)).max(zero)
    };
    (axis(b.left, b.right), axis(b.top, b.bottom))
}

/// What of the canvas can be looked at: all of it, and the books that go on
/// below its end.
pub fn canvas_limits(doc: &Document) -> Bounds {
    let end = Length::from_mm(CANVAS_HALF_MM);
    let all = Bounds { left: -end, top: -end, right: end, bottom: end };
    doc.items().filter_map(|(i, p, f)| area_of(i, p, f)).fold(all, Bounds::union)
}

/// The objects a change was about, from its reverse.
pub(crate) fn touched(undo: &Command, out: &mut Vec<Id>) {
    match undo {
        Command::Move { ids, .. } => out.extend(ids),
        Command::Delete { id } => out.push(*id),
        Command::Replace { object } => out.push(object.id),
        Command::InItem { command, .. } => touched(command, out),
        Command::Batch(all) => all.iter().for_each(|c| touched(c, out)),
        _ => {}
    }
}

/// What went past the end of the canvas comes back to its edge: items (their
/// first pages; a long book may go on below) and objects on no page. Those
/// of `together` keep their places to each other.
pub fn keep_inside(doc: &Document, together: &[Id]) -> Option<Command> {
    if doc.editing.is_some() {
        return None;
    }
    let zero = Length::default();
    let mut commands = Vec::new();
    for (info, pages, facing) in doc.items() {
        if !info.loose {
            let Some(mut a) = area_of(info, pages, facing) else { continue };
            a.bottom = a.bottom.min(a.top + pages[0].height);
            let (dx, dy) = into_canvas(&a);
            if (dx, dy) != (zero, zero) {
                let there = Bounds { left: a.left + dx, right: a.right + dx, top: a.top + dy, bottom: a.bottom + dy };
                let slide = free_place(&taken_by_others(doc, info.id), &there, pages.len() > 1, zero);
                commands.push(Command::SetItem { info: ItemInfo { x: info.x + dx + slide, y: info.y + dy, ..info.clone() } });
            }
        }
        if !info.loose && info.id != doc.item.id {
            continue;
        }
        // Objects on no page: loose ones, and those beside their page.
        let places = if info.loose { vec![(zero, zero)] } else { crate::pages::column(pages, facing) };
        let mut moves = Vec::new();
        for (page, (x, y)) in pages.iter().zip(places) {
            let (left, top) = (info.x + x, info.y + y);
            let paper = Bounds { left: zero, top: zero, right: page.width, bottom: page.height };
            let out: Vec<(Id, Bounds)> = page
                .objects
                .iter()
                .filter_map(|o| Some((o.id, crate::bounds::bounds(o)?)))
                .filter(|(_, b)| info.loose || !crate::pdf::overlaps(b, &paper))
                .map(|(id, b)| (id, Bounds { left: b.left + left, right: b.right + left, top: b.top + top, bottom: b.bottom + top }))
                .collect();
            let (group, single): (Vec<_>, Vec<_>) = out.into_iter().partition(|(id, _)| together.contains(id));
            for set in std::iter::once(group).chain(single.into_iter().map(|s| vec![s])) {
                let Some(b) = set.iter().map(|s| s.1).reduce(Bounds::union) else { continue };
                let (dx, dy) = into_canvas(&b);
                if (dx, dy) != (zero, zero) {
                    moves.push(Command::Move { ids: set.iter().map(|s| s.0).collect(), dx, dy });
                }
            }
        }
        if !moves.is_empty() {
            commands.push(Command::InItem { item: info.id, command: Box::new(Command::Batch(moves)) });
        }
    }
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

/// Are any of these loose objects farther than `FAR_MM` from every page?
pub fn far_from_pages(doc: &Document, ids: &[Id]) -> bool {
    let far = Length::from_mm(FAR_MM);
    doc.item.loose
        && doc.pages[0].objects.iter().filter(|o| ids.contains(&o.id)).filter_map(crate::bounds::bounds).any(|b| {
            nearest_page(doc, &b).is_some_and(|(_, a)| (a.left - b.right).max(b.left - a.right).max(a.top - b.bottom).max(b.top - a.bottom) > far)
        })
}

/// The active item moved by a distance, sliding to the nearest free place.
pub fn move_item(doc: &Document, dx: Length, dy: Length) -> Option<Command> {
    let info = &doc.item;
    let a = area_of(info, doc.real_pages(), doc.facing_pages)?;
    let there = Bounds { left: a.left + dx, right: a.right + dx, top: a.top + dy, bottom: a.bottom + dy };
    let first = Bounds { bottom: there.top + doc.real_pages()[0].height, ..there };
    let (back, up) = into_canvas(&first);
    let (dx, dy) = (dx + back, dy + up);
    let there = Bounds { left: there.left + back, right: there.right + back, top: there.top + up, bottom: there.bottom + up };
    let slide = free_place(&taken_by_others(doc, info.id), &there, doc.real_pages().len() > 1, -dx);
    let new = ItemInfo { x: info.x + dx + slide, y: info.y + dy, ..info.clone() };
    (new != *info).then_some(Command::SetItem { info: new })
}

/// After a change of the active item (more or wider pages): the others that
/// are in its way now move aside.
pub fn make_room(doc: &Document) -> Option<Command> {
    if doc.waiting.is_empty() || doc.item.loose || doc.editing.is_some() {
        return None;
    }
    let me = area_of(&doc.item, &doc.pages, doc.facing_pages)?;
    let mut placed: Vec<Taken> = vec![(me, doc.pages.len() > 1)];
    let mut others: Vec<(&Item, Bounds)> = doc.waiting.iter().filter_map(|i| Some((i, i.area()?))).collect();
    let middle = |b: &Bounds| (b.left.units() + b.right.units()) / 2;
    others.sort_by_key(|(_, b)| (middle(b) - middle(&me)).abs());
    let mut commands = Vec::new();
    for (item, area) in others {
        let strip = item.pages.len() > 1;
        // It goes on to the side it is on.
        let gap = Length::from_mm(crate::pages::GAP_MM);
        let to_right = middle(&area) >= middle(&me);
        let mut a = area;
        // (Each step clears one of the placed ones for good.)
        for _ in 0..=placed.len() {
            let Some((t, _)) = placed.iter().find(|t| in_the_way(t, &(a, strip))) else { break };
            let dx = if to_right { t.right + gap - a.left } else { t.left - gap - a.right };
            (a.left, a.right) = (a.left + dx, a.right + dx);
        }
        placed.push((a, strip));
        if a != area {
            commands.push(Command::SetItem { info: ItemInfo { x: item.info.x + (a.left - area.left), ..item.info.clone() } });
        }
    }
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

/// "Apply to all items": the active item's version becomes the shared one,
/// also where another item had its own.
pub fn apply_to_all(doc: &Document, what: &Shared) -> Option<Command> {
    if !doc.is_detached(what) {
        return None;
    }
    let commands = doc
        .items()
        .filter_map(|(info, _, _)| {
            let own = if info.id == doc.item.id { &doc.own } else { &doc.waiting.iter().find(|i| i.info.id == info.id)?.own };
            let new = without(own, what);
            (new != *own).then_some(Command::SetOwn { item: info.id, own: Box::new(new) })
        })
        .collect();
    Some(Command::Batch(commands))
}

/// "Back to shared": the active item gives up its own version. (Styles: the
/// text that uses them is `editor::text_styles`'s job.)
pub fn back_to_shared(doc: &Document, what: &Shared) -> Option<Command> {
    if !doc.is_detached(what) {
        return None;
    }
    let mut commands = match what {
        Shared::Unit => vec![Command::SetUnit { unit: doc.own.unit? }],
        Shared::Ppi => vec![Command::SetPpi { ppi: doc.own.ppi?.ppi }],
        Shared::Style(id) => {
            let shared = doc.own.styles.iter().find(|s| s.id == *id)?;
            let styles = doc.text_styles.iter().map(|s| if s.id == *id { shared.clone() } else { s.clone() }).collect();
            vec![Command::SetTextStyles { styles }]
        }
        Shared::Master(id) => {
            let mut shared = doc.own.masters.iter().find(|m| m.id == *id)?.clone();
            for side in [&mut shared.left, &mut shared.right] {
                (side.width, side.height) = (doc.page_size.width, doc.page_size.height);
            }
            vec![Command::SetMaster { master: Box::new(shared) }]
        }
    };
    commands.push(Command::SetOwn { item: doc.item.id, own: Box::new(without(&doc.own, what)) });
    Some(Command::Batch(commands))
}

fn without(own: &Own, what: &Shared) -> Own {
    let mut own = own.clone();
    match what {
        Shared::Unit => own.unit = None,
        Shared::Ppi => own.ppi = None,
        Shared::Style(id) => own.styles.retain(|s| s.id != *id),
        Shared::Master(id) => own.masters.retain(|m| m.id != *id),
    }
    own
}

/// After objects of page `page` (of the active item) were dropped: when the
/// middle of their box is on another item's page, or they touch no page at
/// all any more, the command that takes them there (another item, or the
/// loose objects), staying where they are on the canvas. The command works
/// from any active item. Also the item (by ID) and page they are on then.
/// Linked text frames stay with their item.
pub fn rehome(doc: &mut Document, page: usize, ids: &[Id]) -> Option<(Command, Id, usize)> {
    if doc.editing.is_some() {
        return None;
    }
    let moving: Vec<Object> = doc.pages.get(page)?.objects.iter().filter(|o| ids.contains(&o.id)).cloned().collect();
    let mut linked = false;
    crate::model::for_each_object(&moving, &mut |o| linked |= crate::flow::is_linked(doc, o.id));
    if linked {
        return None;
    }
    let b = bounds_of_all(moving.iter())?;
    let (px, py) = crate::pages::canvas_positions(doc)[page];
    let on_canvas = Bounds { left: b.left + px, right: b.right + px, top: b.top + py, bottom: b.bottom + py };
    let mid = |a: Length, z: Length| Length::from_units((a.units() + z.units()) / 2);
    let target = match page_at(doc, mid(on_canvas.left, on_canvas.right), mid(on_canvas.top, on_canvas.bottom)) {
        Some(f) => Some(f),
        // Off every middle: a page they still touch keeps (or gets) them.
        None => {
            let touched: Vec<Found> = page_areas(doc).into_iter().filter(|(_, a)| crate::pdf::overlaps(a, &on_canvas)).map(|(f, _)| f).collect();
            if touched.iter().any(|f| f.item == doc.place) {
                return None;
            }
            touched.first().copied()
        }
    };
    match target {
        Some(f) if f.item == doc.place => None,
        None if doc.item.loose => None,
        to => hand_over(doc, moving, to, |at, _| (px - at.0, py - at.1)),
    }
}

/// The objects taken out of the active item and put on a page of another
/// item (`to`), or (None) among the loose objects. `shift` says how far they
/// move, from where that page's corner lies on the canvas and its size.
fn hand_over(doc: &mut Document, moving: Vec<Object>, to: Option<Found>, shift: impl Fn((Length, Length), Size) -> (Length, Length)) -> Option<(Command, Id, usize)> {
    let mut commands: Vec<Command> = moving.iter().map(|o| Command::Delete { id: o.id }).collect();
    let mut first = Vec::new();
    let zero = (Length::from_units(0), Length::from_units(0));
    let (item, page_id, count, at, size, index) = match to {
        Some(f) => {
            let (info, pages, facing) = doc.items().nth(f.item)?;
            let page = pages.get(f.page)?;
            let (x, y) = crate::pages::column(pages, facing)[f.page];
            (info.id, page.id, page.objects.len(), (info.x + x, info.y + y), page.size(), f.page)
        }
        None => match loose_index(doc).and_then(|i| doc.items().nth(i)) {
            Some((info, pages, _)) => (info.id, pages[0].id, pages[0].objects.len(), zero, pages[0].size(), 0),
            None => {
                let holder = loose_item(doc);
                let found = (holder.info.id, holder.pages[0].id, 0, zero, holder.page_size, 0);
                first.push(Command::InsertItem { index: doc.item_count(), item: Box::new(holder) });
                found
            }
        },
    };
    let (dx, dy) = shift(at, size);
    let there = (count..)
        .zip(moving)
        .map(|(index, mut o)| {
            crate::edit::translate(&mut o, dx, dy);
            o.from_master = None;
            Command::Insert { parent: Parent::Page(page_id), index, object: o }
        })
        .collect();
    commands.push(Command::InItem { item, command: Box::new(Command::Batch(there)) });
    first.append(&mut commands);
    Some((Command::InItem { item: doc.item.id, command: Box::new(Command::Batch(first)) }, item, index))
}

/// Objects of the active item (at any depth) sent somewhere else from the
/// layer list: onto a page of another item, or (None) out of every page.
/// On a page they keep their place on the page; loose ones keep their place
/// on the canvas if that is on the page, else they go to its middle. Sent
/// out of the pages they go right of everything. Linked frames stay.
pub fn send(doc: &mut Document, ids: &[Id], to: Option<Found>) -> Option<(Command, Id, usize)> {
    if doc.editing.is_some() || to.is_some_and(|f| f.item == doc.place) || (to.is_none() && doc.item.loose) {
        return None;
    }
    fn outermost(list: &[Object], ids: &[Id], out: &mut Vec<Object>) {
        for o in list {
            if ids.contains(&o.id) {
                out.push(o.clone());
            } else {
                outermost(o.children(), ids, out);
            }
        }
    }
    let mut moving = Vec::new();
    let page = doc.pages.iter().position(|p| {
        outermost(&p.objects, ids, &mut moving);
        !moving.is_empty()
    })?;
    let mut linked = false;
    crate::model::for_each_object(&moving, &mut |o| linked |= crate::flow::is_linked(doc, o.id));
    if linked {
        return None;
    }
    let b = bounds_of_all(moving.iter())?;
    let (px, py) = crate::pages::canvas_positions(doc)[page];
    let half = |v: Length| Length::from_units(v.units() / 2);
    if to.is_none() {
        let right = doc.items().filter_map(|(i, p, f)| area_of(i, p, f)).map(|a| a.right).max().unwrap_or_default();
        let x = right + Length::from_mm(20.0);
        return hand_over(doc, moving, None, |_, _| (x - b.left, py));
    }
    let loose = doc.item.loose;
    hand_over(doc, moving, to, |at, size| {
        if !loose {
            return (Length::from_units(0), Length::from_units(0));
        }
        let (dx, dy) = (px - at.0, py - at.1);
        let on = |lo: Length, hi: Length, end: Length| hi > Length::from_units(0) && lo < end;
        if on(b.left + dx, b.right + dx, size.width) && on(b.top + dy, b.bottom + dy, size.height) {
            return (dx, dy);
        }
        (half(size.width) - half(b.left + b.right), half(size.height) - half(b.top + b.bottom))
    })
}

/// A copied item came in: its texts go on from frame to frame right away
/// (else only a later change of that item would place them).
pub(crate) fn place_text_of(doc: &mut Document, index: usize) {
    let home = doc.place;
    if doc.editing.is_some() || !doc.items().nth(index).is_some_and(|(_, pages, _)| crate::flow::unplaced(pages)) {
        return;
    }
    if doc.activate(index) {
        crate::layout::relayout(doc);
        doc.activate(home);
    }
}

/// Why a page cannot go to another item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageStays {
    /// Its text goes on in other frames.
    Linked,
    NotPossible,
}

/// A page (of any item) moved into another item, before its page `at`. It
/// keeps its size and everything on it; what followed its old item (margins,
/// columns) follows the new one. An item whose only page left goes away.
/// Works from any active item; the new one is worked in afterwards.
pub fn send_page(doc: &mut Document, from: Found, to: usize, at: usize) -> Result<Command, PageStays> {
    let no = PageStays::NotPossible;
    let home = doc.place;
    if doc.editing.is_some() || from.item == to {
        return Err(no);
    }
    let (target, count, size) = match doc.items().nth(to) {
        Some((info, pages, _)) if !info.loose => (info.id, pages.len(), if to == home { doc.page_size } else { doc.waiting[to - (to > home) as usize].page_size }),
        _ => return Err(no),
    };
    if at > count || !doc.activate(from.item) {
        return Err(no);
    }
    let (source, loose, only) = (doc.item.id, doc.item.loose, doc.pages.len() == 1);
    let page = doc.pages.get(from.page).cloned();
    let mut linked = false;
    if let Some(page) = &page {
        crate::model::for_each_object(&page.objects, &mut |o| linked |= crate::flow::is_linked(doc, o.id));
    }
    doc.activate(home);
    let mut page = page.filter(|_| !loose).ok_or(no)?;
    if linked {
        return Err(PageStays::Linked);
    }
    page.own_size = page.size() != size;
    page.added_for = None;
    let leave = if only { Command::DeleteItem { id: source } } else { Command::InItem { item: source, command: Box::new(Command::DeletePage { id: page.id }) } };
    Ok(Command::InItem { item: target, command: Box::new(Command::Batch(vec![leave, Command::InsertPage { index: at, page }])) })
}

/// Remove an item. It must not be the active one, nor the last with pages.
pub fn delete(doc: &Document, id: Id) -> Option<Command> {
    let left = doc.items().filter(|(i, _, _)| !i.loose && i.id != id).count();
    (left > 0 && doc.item.id != id).then_some(Command::DeleteItem { id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    /// The sample as the first item, and a new page beside it.
    fn two() -> (Document, History, Id) {
        let mut doc = Document::sample();
        let mut h = History::new();
        let (c, id) = new_item(&mut doc);
        h.execute(&mut doc, c).unwrap();
        (doc, h, id)
    }

    fn rect(doc: &mut Document, x: f64) -> Object {
        let mut o = Document::sample().pages[0].objects[0].clone();
        o.id = doc.new_id();
        if let crate::model::ObjectKind::Rect(b) = &mut o.kind {
            (b.x, b.y, b.width, b.height) = (mm(x), mm(20.0), mm(30.0), mm(10.0));
        }
        o
    }

    #[test]
    fn a_new_item_stands_beside_and_changing_places_loses_nothing() {
        let (mut doc, _, id) = two();
        assert_eq!(doc.waiting[0].area().unwrap().left, mm(105.0 + 50.0));
        let start = doc.clone();
        assert!(doc.activate(1));
        assert_eq!((doc.item.id, doc.pages[0].objects.len(), doc.item_count()), (id, 0, 2));
        assert_eq!(*doc.saved_form(), start);
        assert!(doc.activate(0));
        assert_eq!(doc, start);
        doc.check_ids().unwrap();
    }

    #[test]
    fn undo_works_in_the_item_the_step_was_made_in() {
        let (mut doc, mut h, _) = two();
        doc.activate(1);
        h.work_in(doc.item.id);
        let o = rect(&mut doc, 10.0);
        let parent = Parent::Page(doc.pages[0].id);
        h.execute(&mut doc, Command::Insert { parent, index: 0, object: o }).unwrap();
        doc.activate(0);
        h.work_in(doc.item.id);
        h.undo(&mut doc).unwrap();
        assert_eq!((doc.place, doc.pages[0].objects.len()), (1, 0), "it shows where the change was");
        h.redo(&mut doc).unwrap();
        assert_eq!(doc.pages[0].objects.len(), 1);
        h.undo(&mut doc).unwrap();
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.item_count(), 1);
    }

    #[test]
    fn several_items_and_loose_objects_are_saved_and_read_back() {
        let (mut doc, _, _) = two();
        doc.activate(1);
        Command::SetFacingPages { on: true }.apply(&mut doc).unwrap();
        let page = crate::pages::blank_like(&mut doc, 0);
        Command::InsertPage { index: 1, page }.apply(&mut doc).unwrap();
        Command::SetUnit { unit: Unit::Pt }.apply(&mut doc).unwrap();
        let o = rect(&mut doc, 900.0);
        let (id, parent) = (o.id, Parent::Page(doc.pages[0].id));
        Command::Insert { parent, index: 0, object: o }.apply(&mut doc).unwrap();
        let (c, ..) = rehome(&mut doc, 0, &[id]).unwrap();
        c.apply(&mut doc).unwrap();
        assert_eq!((doc.item_count(), doc.page_total()), (3, 3));
        let bytes = crate::pdf::to_pdf_bytes(&doc.saved_form()).unwrap();
        let pdf = lopdf::Document::load_mem(&bytes).unwrap();
        assert_eq!(pdf.get_pages().len(), 3, "loose objects have no page of their own");
        let last = *pdf.get_pages().get(&2).unwrap();
        assert!(String::from_utf8_lossy(&pdf.get_page_content(last)).contains(" cm"), "but are drawn beside the closest one");
        let back = crate::load::from_pdf_bytes_checked(&bytes).unwrap();
        assert_eq!(back.status, crate::load::ContentStatus::Unchanged);
        let (mut a, mut b) = (doc.saved_form().into_owned(), back.document);
        a.font_data.clear();
        b.font_data.clear();
        assert_eq!(a, b);
    }

    #[test]
    fn an_object_dropped_outside_every_page_is_loose_and_comes_back() {
        let (mut doc, mut h, other) = two();
        let id = doc.pages[0].objects[0].id;
        // Still touching its page: it stays.
        h.execute(&mut doc, Command::Move { ids: vec![id], dx: mm(-110.0), dy: mm(0.0) }).unwrap();
        assert!(rehome(&mut doc, 0, &[id]).is_none());
        h.execute(&mut doc, Command::Move { ids: vec![id], dx: mm(-300.0), dy: mm(0.0) }).unwrap();
        let before = doc.clone();
        let (c, holder, _) = rehome(&mut doc, 0, &[id]).unwrap();
        h.execute(&mut doc, c).unwrap();
        assert!(doc.find_object(id).is_none());
        let i = doc.item_index(holder).unwrap();
        doc.activate(i);
        // On the canvas it is where it was (the page's left edge is at -105).
        assert_eq!(crate::bounds::bounds(doc.find_object(id).unwrap()).unwrap().left, mm(20.0 - 410.0 - 105.0));
        // Dropped onto the second item.
        Command::Move { ids: vec![id], dx: mm(20.0 - (20.0 - 515.0) + 155.0), dy: mm(-200.0) }.apply(&mut doc).unwrap();
        let (_, to, page) = rehome(&mut doc, 0, &[id]).unwrap();
        assert_eq!((to, page), (other, 0));
        h.undo(&mut doc).unwrap();
        doc.next_id = before.next_id;
        assert_eq!(doc.pages, before.pages);
    }

    #[test]
    fn items_slide_out_of_a_books_strip_and_move_aside_for_it() {
        let (mut doc, mut h, _) = two();
        assert_eq!((shown_name(&doc.item), shown_name(&doc.waiting[0].info)), ("Canvas 1".into(), "Canvas 2".into()));
        // One page each: the second may stand below the first.
        doc.activate(1);
        h.work_in(doc.item.id);
        let c = move_item(&doc, mm(-260.0), mm(400.0)).unwrap();
        h.execute(&mut doc, c).unwrap();
        assert_eq!((doc.item.x, doc.item.y), (mm(0.0), mm(400.0)));
        // The first becomes a book: the second leaves its strip.
        doc.activate(0);
        h.work_in(doc.item.id);
        let page = crate::pages::blank_like(&mut doc, 0);
        h.execute(&mut doc, Command::InsertPage { index: 1, page }).unwrap();
        assert_eq!(doc.waiting[0].area().unwrap().left, mm(155.0));
        // Wider pages push it further; one undo step takes both back.
        h.execute(&mut doc, Command::SetFacingPages { on: true }).unwrap();
        assert_eq!(doc.waiting[0].area().unwrap().left, mm(260.0));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.waiting[0].area().unwrap().left, mm(155.0));
        // Dropped into the strip: it slides back beside the book.
        doc.activate(1);
        assert!(move_item(&doc, mm(-200.0), mm(0.0)).is_none(), "back where it was");
        let c = move_item(&doc, mm(-200.0), mm(30.0)).unwrap();
        c.apply(&mut doc).unwrap();
        assert_eq!(area_of(&doc.item, &doc.pages, false).unwrap().left, mm(155.0));
    }

    #[test]
    fn shared_settings_detach_in_one_item_only() {
        let (mut doc, _, _) = two();
        let style = Shared::Style(doc.text_styles[0].id.clone());
        doc.activate(1);
        Command::SetUnit { unit: Unit::Pt }.apply(&mut doc).unwrap();
        let mut styles = doc.text_styles.clone();
        styles[0].settings.pop();
        let changed = styles[0].clone();
        let undo = Command::SetTextStyles { styles }.apply(&mut doc).unwrap();
        assert!(doc.is_detached(&Shared::Unit) && doc.is_detached(&style));
        doc.activate(0);
        assert_eq!(doc.display_unit, Unit::Mm);
        assert!(doc.text_styles[0] != changed && !doc.is_detached(&style));
        doc.activate(1);
        assert_eq!((doc.display_unit, &doc.text_styles[0]), (Unit::Pt, &changed));
        // Apply to all items, and back again.
        let start = doc.clone();
        let back = apply_to_all(&doc, &style).unwrap().apply(&mut doc).unwrap();
        assert!(!doc.is_detached(&style));
        doc.activate(0);
        assert_eq!(doc.text_styles[0], changed);
        doc.activate(1);
        back.apply(&mut doc).unwrap();
        assert_eq!(doc, start);
        // Back to shared.
        back_to_shared(&doc, &Shared::Unit).unwrap().apply(&mut doc).unwrap();
        assert_eq!((doc.display_unit, doc.is_detached(&Shared::Unit)), (Unit::Mm, false));
        // Undoing the change makes it shared again by itself.
        undo.apply(&mut doc).unwrap();
        assert!(!doc.is_detached(&style));
    }

    #[test]
    fn a_master_changed_in_one_item_stays_as_it_was_in_the_others() {
        let mut doc = Document::sample();
        let size = doc.page_size;
        let (l, r, id) = (doc.new_id(), doc.new_id(), doc.new_id());
        let o = rect(&mut doc, 5.0);
        let oid = o.id;
        let master = Master { id, name: "A-Master".into(), left: Page::blank(l, size, vec![]), right: Page::blank(r, size, vec![o]), one_page: true, shows_left: false };
        Command::InsertMaster { index: 0, master }.apply(&mut doc).unwrap();
        let (c, _) = new_item(&mut doc);
        c.apply(&mut doc).unwrap();
        doc.activate(1);
        // Another page size alone detaches nothing.
        Command::SetDocumentPageSize { size: Size { width: mm(100.0), height: mm(100.0) } }.apply(&mut doc).unwrap();
        assert!(!doc.is_detached(&Shared::Master(id)));
        doc.start_editing(id);
        let undo = Command::Move { ids: vec![oid], dx: mm(7.0), dy: mm(0.0) }.apply(&mut doc).unwrap();
        assert!(doc.is_detached(&Shared::Master(id)));
        doc.leave_editing();
        let left = |doc: &Document| crate::bounds::bounds(&doc.masters[0].right.objects[0]).unwrap().left;
        assert_eq!(left(&doc), mm(12.0));
        doc.check_ids().unwrap();
        doc.activate(0);
        assert_eq!((left(&doc), doc.masters[0].right.width), (mm(5.0), mm(210.0)));
        doc.activate(1);
        assert_eq!((left(&doc), doc.masters[0].right.width), (mm(12.0), mm(100.0)));
        let c = back_to_shared(&doc, &Shared::Master(id)).unwrap();
        c.apply(&mut doc).unwrap();
        assert_eq!(left(&doc), mm(5.0));
        let _ = undo;
    }

    #[test]
    fn objects_are_sent_between_items_from_the_list() {
        let (mut doc, mut h, other) = two();
        let id = doc.pages[0].objects[0].id;
        let left = |doc: &Document| crate::bounds::bounds(doc.find_object(id).unwrap()).unwrap().left;
        let was = left(&doc);
        let (c, item, _) = send(&mut doc, &[id], Some(Found { item: 1, page: 0 })).unwrap();
        h.execute(&mut doc, c).unwrap();
        assert_eq!(item, other);
        doc.activate(1);
        h.work_in(doc.item.id);
        assert_eq!(left(&doc), was, "the same place on the page");
        // Out of the pages: right of everything; and back, to the middle.
        let (c, ..) = send(&mut doc, &[id], None).unwrap();
        h.execute(&mut doc, c).unwrap();
        doc.activate(2);
        h.work_in(doc.item.id);
        assert_eq!(left(&doc), mm(365.0 + 20.0));
        assert!(send(&mut doc, &[id], None).is_none());
        let (c, ..) = send(&mut doc, &[id], Some(Found { item: 0, page: 0 })).unwrap();
        h.execute(&mut doc, c).unwrap();
        doc.activate(0);
        assert_eq!(left(&doc), mm(105.0 - 50.0), "100 mm wide, in the middle");
        for _ in 0..3 {
            h.undo(&mut doc).unwrap();
        }
        doc.activate(0);
        assert_eq!(left(&doc), was);
    }

    #[test]
    fn nothing_leaves_the_canvas() {
        let (mut doc, mut h, _) = two();
        let end = mm(CANVAS_HALF_MM);
        // A canvas dragged far away stops at the edge; one undo step.
        let mut start = doc.clone();
        let c = move_item(&doc, mm(9e8), mm(-9e8)).unwrap();
        h.execute(&mut doc, c).unwrap();
        let a = active_area(&doc).unwrap();
        assert_eq!((a.right, a.top), (end, -end));
        // A new one has no room to its right and stands elsewhere, free.
        let (c, id) = new_item(&mut doc);
        h.execute(&mut doc, c).unwrap();
        let b = doc.waiting.iter().find(|i| i.info.id == id).unwrap().area().unwrap();
        assert!(into_canvas(&b) == Default::default() && !crate::pdf::overlaps(&a, &b));
        h.undo(&mut doc).unwrap();
        h.undo(&mut doc).unwrap();
        // (IDs are never given twice.)
        start.next_id = doc.next_id;
        assert_eq!(doc, start);
        // Two loose objects sent past the edge keep their distance.
        let (o, p) = (rect(&mut doc, 900.0), rect(&mut doc, 960.0));
        let ids = [o.id, p.id];
        let parent = Parent::Page(doc.pages[0].id);
        for object in [o, p] {
            h.execute(&mut doc, Command::Insert { parent, index: 0, object }).unwrap();
        }
        let (c, holder, _) = rehome(&mut doc, 0, &ids).unwrap();
        h.execute(&mut doc, c).unwrap();
        let i = doc.item_index(holder).unwrap();
        doc.activate(i);
        h.work_in(holder);
        assert!(!far_from_pages(&doc, &ids));
        let before = doc.clone();
        h.execute(&mut doc, Command::Move { ids: ids.to_vec(), dx: end - mm(810.0), dy: mm(0.0) }).unwrap();
        let at = |doc: &Document, i: usize| crate::bounds::bounds(doc.find_object(ids[i]).unwrap()).unwrap();
        assert_eq!((at(&doc, 1).right, at(&doc, 1).left - at(&doc, 0).left), (end, mm(60.0)));
        assert!(far_from_pages(&doc, &ids));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, before);
    }

    #[test]
    fn a_page_goes_to_another_item_and_back() {
        let (mut doc, mut h, other) = two();
        let page = crate::pages::blank_like(&mut doc, 0);
        h.execute(&mut doc, Command::InsertPage { index: 1, page }).unwrap();
        let (first, before) = (doc.pages[0].clone(), doc.clone());
        // The other item is wider: the page keeps its own size there.
        let c = send_page(&mut doc, Found { item: 0, page: 0 }, 1, 1).unwrap();
        assert_eq!(doc, before, "asking changes nothing");
        h.execute(&mut doc, c).unwrap();
        doc.check_ids().unwrap();
        assert_eq!((doc.pages.len(), doc.waiting[0].pages.len()), (1, 2));
        assert_eq!((doc.waiting[0].pages[1].id, &doc.waiting[0].pages[1].objects), (first.id, &first.objects));
        h.undo(&mut doc).unwrap();
        assert_eq!(*doc.saved_form(), *before.saved_form());
        // An only page: its item goes with it.
        doc.activate(0);
        let c = send_page(&mut doc, Found { item: 1, page: 0 }, 0, 0).unwrap();
        h.execute(&mut doc, c).unwrap();
        doc.check_ids().unwrap();
        assert_eq!((doc.item_count(), doc.pages.len()), (1, 3));
        h.undo(&mut doc).unwrap();
        assert_eq!(*doc.saved_form(), *before.saved_form());
        // From the item worked in, its only page.
        let i = doc.item_index(other).unwrap();
        doc.activate(i);
        let c = send_page(&mut doc, Found { item: i, page: 0 }, 0, 2).unwrap();
        h.execute(&mut doc, c).unwrap();
        assert_eq!((doc.item_count(), doc.page_total()), (1, 3));
        h.undo(&mut doc).unwrap();
        doc.activate(0);
        assert_eq!(*doc.saved_form(), *before.saved_form());
    }

    #[test]
    fn a_copied_book_has_its_text_on_all_pages_and_linked_pages_stay() {
        use crate::flow::Links;
        let (mut doc, mut h, _) = two();
        let page = crate::pages::blank_like(&mut doc, 0);
        h.execute(&mut doc, Command::InsertPage { index: 1, page }).unwrap();
        let frame = |text: &str| {
            let f = crate::text::TextFrame {
                x: mm(10.0),
                y: mm(10.0),
                width: mm(60.0),
                height: mm(30.0),
                sizing: crate::text::TextSizing::Fixed,
                valign: Default::default(),
                trim: Default::default(),
                story: crate::text::Story::plain(text, crate::text::CharStyle::standard(), crate::text::ParagraphStyle::standard()),
                flow: Default::default(),
                turn: Default::default(),
            };
            crate::model::ObjectKind::Text(f)
        };
        let ids = [doc.new_id(), doc.new_id()];
        for (i, text) in ["word ".repeat(100), String::new()].iter().enumerate() {
            let parent = Parent::Page(doc.pages[i].id);
            h.execute(&mut doc, Command::Insert { parent, index: 0, object: Object::new(ids[i], frame(text)) }).unwrap();
        }
        h.execute(&mut doc, Command::SetLinks { id: ids[0], links: Some(Links { frames: vec![ids[1]], add_pages: false }) }).unwrap();
        let shown = |pages: &[crate::model::Page]| -> Vec<std::ops::Range<usize>> {
            let mut out = Vec::new();
            for p in pages {
                crate::model::for_each_object(&p.objects, &mut |o| {
                    if let crate::model::ObjectKind::Text(t) = &o.kind {
                        out.extend(t.flow.placed().map(|p| p.shown.clone()));
                    }
                });
            }
            out
        };
        let original = shown(&doc.pages);
        assert!(original.len() == 2 && !original[1].is_empty());
        let (c, id) = duplicate(&mut doc).unwrap();
        h.execute(&mut doc, c).unwrap();
        let copy = doc.waiting.iter().find(|i| i.info.id == id).unwrap();
        assert_eq!(shown(&copy.pages), original);
        assert_eq!(send_page(&mut doc, Found { item: 0, page: 1 }, 1, 0), Err(PageStays::Linked));
    }

    #[test]
    fn a_copied_item_can_come_back_after_it_was_deleted() {
        let (mut doc, mut h, _) = two();
        let copied = snapshot(&doc).unwrap();
        doc.activate(1);
        h.work_in(doc.item.id);
        let c = delete(&doc, Id::default()).unwrap();
        h.execute(&mut doc, c).unwrap();
        let (c, id) = insert_copy(&mut doc, copied.clone(), CopyTo::Beside);
        h.execute(&mut doc, c).unwrap();
        let i = doc.item_index(id).unwrap();
        doc.activate(i);
        assert_eq!((shown_name(&doc.item), doc.pages[0].objects.len()), ("Canvas 3".into(), copied.pages[0].objects.len()));
        doc.check_ids().unwrap();
        // Alt+drag: this far from the original, sliding when it is taken.
        let copied = snapshot(&doc).unwrap();
        let (x, y) = (copied.info.x, copied.info.y);
        let (c, id) = insert_copy(&mut doc, copied, CopyTo::Moved(mm(0.0), mm(400.0)));
        h.execute(&mut doc, c).unwrap();
        let info = doc.items().find(|(i, ..)| i.id == id).unwrap().0.clone();
        assert_eq!((info.x, info.y), (x, y + mm(400.0)));
    }
}
