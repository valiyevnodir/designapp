//! A selection across pages and canvases (owner, 2 Jan 2027: like Figma).
//!
//! Every tool and the panel work on objects of ONE page. So what is selected
//! on several pages is gathered on one: a small document (`Gathered::doc`)
//! whose only page stands exactly where the page worked in stands, holding
//! copies of everything selected, and a plain box for each selected canvas.
//! The tools work there as always; `Gathered::carry_over` then makes the same
//! change where the things really are. Nothing of this is ever saved.

use crate::hit::{self, Bounds};
use document::edit::{Command, Parent};
use document::items::{self, CopyTo, Found, Item};
use document::model::{for_each_object, BoxShape, Document, Id, Object, ObjectKind, Page, Style};
use document::units::Length;
use std::collections::{HashMap, HashSet};

/// The name of a box that stands for a canvas, before the canvas's ID.
const CANVAS: &str = "\u{0}canvas:";

/// Where something selected is: a canvas itself, or an object on a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    Canvas(usize),
    On(Found),
}

/// Where each of these is (those that exist), in the order given.
pub fn homes(doc: &Document, ids: &[Id]) -> Vec<(Id, Home)> {
    let wanted: HashSet<Id> = ids.iter().copied().collect();
    let mut found = HashMap::new();
    for (item, (info, pages, _)) in doc.items().enumerate() {
        if !info.loose && wanted.contains(&info.id) {
            found.insert(info.id, Home::Canvas(item));
        }
        for (page, p) in pages.iter().enumerate() {
            for_each_object(&p.objects, &mut |o| {
                if wanted.contains(&o.id) {
                    found.insert(o.id, Home::On(Found { item, page }));
                }
            });
        }
    }
    ids.iter().filter_map(|id| Some((*id, *found.get(id)?))).collect()
}

/// Is this more than objects of one page?
pub fn spans(homes: &[(Id, Home)]) -> bool {
    homes.iter().any(|(_, h)| matches!(h, Home::Canvas(_)) || *h != homes[0].1)
}

/// Is this object the box of a canvas?
pub fn is_canvas(o: &Object) -> bool {
    o.name.as_ref().is_some_and(|n| n.starts_with(CANVAS))
}

/// The top object under a canvas point, on any page of any canvas: loose
/// ones lie over everything.
pub fn object_at(doc: &Document, x: Length, y: Length, tol: f64) -> Option<(Found, Id)> {
    let at = |found: Found, left: Length, top: Length| {
        let (_, pages, _) = doc.items().nth(found.item)?;
        hit::top_most(&pages[found.page].objects, (x - left).to_pt(), (y - top).to_pt(), tol).map(|o| (found, o.id))
    };
    let zero = Length::default();
    let loose = items::loose_index(doc).and_then(|item| at(Found { item, page: 0 }, zero, zero));
    let under = items::page_at(doc, x, y);
    let areas = items::page_areas(doc);
    let on = |f: &Found| areas.iter().find(|(g, _)| g == f).and_then(|(f, b)| at(*f, b.left, b.top));
    // (Then objects hanging out of their page.)
    loose.or_else(|| under.as_ref().and_then(on)).or_else(|| areas.iter().rev().find_map(|(f, b)| at(*f, b.left, b.top)))
}

/// Where a gathered thing is, in a way that stays true when canvases come
/// and go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Canvas,
    On { item: Id, page: Id },
}

fn objects_on(doc: &Document, item: Id, page: Id) -> Option<&Vec<Object>> {
    let (_, pages, _) = doc.items().find(|(i, ..)| i.id == item)?;
    pages.iter().find(|p| p.id == page).map(|p| &p.objects)
}

/// What a thing was when it was gathered, or last carried over.
#[derive(Debug, Clone)]
struct Was {
    object: Object,
    place: Place,
    /// The canvas position of the page it is on.
    at: (Length, Length),
}

pub struct Gathered {
    /// The one page with everything selected.
    pub doc: Document,
    was: Vec<Was>,
    /// Where that page stands on the canvas.
    origin: (Length, Length),
    styles: Vec<document::styles::TextStyle>,
    unit: document::units::Unit,
}

/// What to do in the real document.
pub struct Carried {
    pub command: Command,
    /// Canvases that go away (the active one must be left first).
    pub deleted: Vec<Id>,
    /// Boxes of copied canvases: their ID there, and the new canvas's.
    pub renamed: Vec<(Id, Id)>,
}

/// Copies of these objects and canvases on one page, standing where the
/// page `page` of the active item stands.
pub fn gather(doc: &Document, page: usize, ids: &[Id]) -> Option<Gathered> {
    let here = doc.pages.get(page)?;
    let origin = *document::pages::canvas_positions(doc).get(page)?;
    let areas = items::page_areas(doc);
    let mut base = Page { master: None, section: None, detached: Vec::new(), added_for: None, ..blank_copy(here) };
    let mut was = Vec::new();
    for (id, home) in homes(doc, ids) {
        let (object, at, place) = match home {
            Home::Canvas(item) => {
                let b = areas.iter().filter(|(f, _)| f.item == item).map(|(_, b)| *b).reduce(|a, b| a.union(b))?;
                (canvas_box(id, &b), (Length::default(), Length::default()), Place::Canvas)
            }
            Home::On(found) => {
                let (info, pages, _) = doc.items().nth(found.item)?;
                let at = if info.loose { Default::default() } else { areas.iter().find(|(f, _)| *f == found).map(|(_, b)| (b.left, b.top))? };
                let page = &pages[found.page];
                (find(&page.objects, id)?.clone(), at, Place::On { item: info.id, page: page.id })
            }
        };
        let mut object = object;
        document::edit::translate_object(&mut object, at.0 - origin.0, at.1 - origin.1);
        // A linked frame stands alone here; its text stays where it is.
        if let ObjectKind::Text(t) = &mut object.kind {
            t.flow.links = None;
        }
        base.objects.push(object.clone());
        was.push(Was { object, place, at });
    }
    let mut small = Document::new();
    small.item = doc.item.clone();
    small.next_id = doc.next_id;
    small.display_unit = doc.display_unit;
    small.ppi = doc.ppi;
    small.page_size = here.size();
    small.margins = doc.margins;
    small.grid = doc.grid;
    small.bleed = doc.bleed;
    small.fonts = doc.fonts.clone();
    small.font_data = doc.font_data.clone();
    small.image_data = doc.image_data.clone();
    small.originals = doc.originals.clone();
    small.picture_kinds = doc.picture_kinds.clone();
    small.text_styles = doc.text_styles.clone();
    small.canvas_guides = doc.canvas_guides.clone();
    small.pages = vec![base];
    if !doc.item.loose {
        let (x, y) = document::pages::canvas_positions(&small)[0];
        small.item.x = small.item.x + origin.0 - x;
        small.item.y = small.item.y + origin.1 - y;
    }
    document::layout::relayout(&mut small);
    let mut g = Gathered { styles: small.text_styles.clone(), unit: small.display_unit, doc: small, was, origin };
    g.settle();
    Some(g)
}

fn blank_copy(p: &Page) -> Page {
    Page {
        id: p.id,
        width: p.width,
        height: p.height,
        own_size: p.own_size,
        margins: p.margins,
        grid: p.grid,
        guides: p.guides.clone(),
        guide_grid: p.guide_grid,
        export: None,
        master: None,
        detached: Vec::new(),
        section: None,
        added_for: None,
        objects: Vec::new(),
    }
}

fn canvas_box(id: Id, b: &Bounds) -> Object {
    let style = Style { fill: None, stroke: None, image: None };
    let shape = BoxShape { turn: Default::default(), x: b.left, y: b.top, width: b.width(), height: b.height(), corner: Default::default(), style };
    let mut o = Object::new(id, ObjectKind::Rect(shape));
    o.name = Some(format!("{CANVAS}{}", id.get()));
    o
}

fn find(objects: &[Object], id: Id) -> Option<&Object> {
    objects.iter().find_map(|o| if o.id == id { Some(o) } else { find(o.children(), id) })
}

fn ids_in(o: &Object) -> HashSet<Id> {
    let mut out = HashSet::new();
    for_each_object(std::slice::from_ref(o), &mut |c| {
        out.insert(c.id);
    });
    out
}

impl Gathered {
    /// From here on, changes are counted from what is there now.
    fn settle(&mut self) {
        for w in &mut self.was {
            if let Some(o) = find(&self.doc.pages[0].objects, w.object.id) {
                w.object = o.clone();
            }
        }
    }

    /// The boxes of everything on the page (its own positions).
    pub fn boxes(&self) -> Vec<Bounds> {
        self.doc.pages[0].objects.iter().filter_map(hit::bounds).collect()
    }

    /// What changed since the last time, as a command for the real document
    /// (`real`; only its next free ID is changed here). None: nothing.
    pub fn carry_over(&mut self, real: &mut Document) -> Option<Carried> {
        real.next_id = real.next_id.max(self.doc.next_id);
        let now = &self.doc.pages[0].objects;
        let (mut first, mut inserts, mut deleted, mut renamed) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        // Pictures and fonts that came with the change.
        for (k, v) in &self.doc.image_data {
            real.image_data.entry(k.clone()).or_insert_with(|| v.clone());
        }
        for (k, v) in &self.doc.originals {
            real.originals.entry(k.clone()).or_insert_with(|| v.clone());
        }
        for (k, v) in &self.doc.picture_kinds {
            real.picture_kinds.entry(k.clone()).or_insert_with(|| v.clone());
        }
        for f in &self.doc.fonts {
            if !real.fonts.iter().any(|r| r.key == f.key) {
                real.fonts.push(f.clone());
            }
        }
        for (k, v) in &self.doc.font_data {
            real.font_data.entry(k.clone()).or_insert_with(|| v.clone());
        }
        if self.doc.text_styles != self.styles {
            first.push(Command::SetTextStyles { styles: self.doc.text_styles.clone() });
        }
        if self.doc.display_unit != self.unit {
            first.push(Command::SetUnit { unit: self.doc.display_unit });
        }
        let inside = |item: Id, command: Command| Command::InItem { item, command: Box::new(command) };
        let back = |o: &Object, at: (Length, Length)| {
            let mut o = o.clone();
            document::edit::translate_object(&mut o, self.origin.0 - at.0, self.origin.1 - at.1);
            o
        };
        // What was there.
        for w in &self.was {
            let top = now.iter().find(|o| o.id == w.object.id);
            match (w.place, top) {
                (Place::Canvas, None) => {
                    deleted.push(w.object.id);
                    first.push(Command::DeleteItem { id: w.object.id });
                }
                (Place::Canvas, Some(o)) => {
                    let Some((dx, dy)) = moved_only(&w.object, o).filter(|d| *d != Default::default()) else { continue };
                    let Some(info) = real.items().map(|(i, ..)| i).find(|i| i.id == o.id) else { continue };
                    first.push(Command::SetItem { info: items::ItemInfo { x: info.x + dx, y: info.y + dy, ..info.clone() } });
                }
                (Place::On { item, page }, now) => {
                    let Some(o) = now else {
                        first.push(inside(item, Command::Delete { id: w.object.id }));
                        continue;
                    };
                    if *o == w.object {
                        continue;
                    }
                    let mut o = back(o, w.at);
                    let Some(list) = objects_on(real, item, page) else { continue };
                    let Some(old) = find(list, o.id) else { continue };
                    if let (ObjectKind::Text(new), ObjectKind::Text(old)) = (&mut o.kind, &old.kind) {
                        if old.flow.links.is_some() || is_part_of_a_text(real, o.id) {
                            new.story = old.story.clone();
                            new.flow = old.flow.clone();
                            // (Alone it may have another size here than there:
                            // only what was changed counts.)
                            if let ObjectKind::Text(was) = &w.object.kind {
                                if (was.width, was.height) == (new.width, new.height) {
                                    (new.width, new.height) = (old.width, old.height);
                                }
                            }
                        }
                    }
                    if ids_in(&o) == ids_in(old) {
                        first.push(inside(item, Command::Replace { object: o }));
                    } else {
                        // (Other things inside now: put in anew at its place.)
                        let Some(index) = list.iter().position(|p| p.id == o.id) else { continue };
                        first.push(inside(item, Command::Batch(vec![Command::Delete { id: o.id }, Command::Insert { parent: Parent::Page(page), index, object: o }])));
                    }
                }
            }
        }
        // What is new: copies, and groups made of what was there.
        let mut next = Vec::new();
        let mut ends: HashMap<Id, usize> = HashMap::new();
        // (Each copied canvas must know of the one before: names and places.)
        let mut trial: Option<Document> = None;
        for o in now {
            if let Some(w) = self.was.iter().find(|w| w.object.id == o.id) {
                next.push(Was { object: o.clone(), ..w.clone() });
                continue;
            }
            if is_canvas(o) {
                let Some(from) = self.was.iter().find(|w| w.object.name == o.name) else { continue };
                let Some(item) = item_by_id(real, from.object.id) else { continue };
                let (Some(a), Some(b)) = (hit::bounds(&from.object), hit::bounds(o)) else { continue };
                let trial = trial.get_or_insert_with(|| real.clone());
                let (command, id) = items::insert_copy(trial, item, CopyTo::Moved(b.left - a.left, b.top - a.top));
                real.next_id = real.next_id.max(trial.next_id);
                if command.clone().apply(trial).is_err() {
                    continue;
                }
                inserts.push(command);
                renamed.push((o.id, id));
                continue;
            }
            let Some(b) = hit::bounds(o) else { continue };
            let Some((item, page, at)) = self.page_for(real, o, &b) else { continue };
            let Some(list) = objects_on(real, item, page) else { continue };
            let gone = self.was.iter().filter(|w| w.place == Place::On { item, page } && list.iter().any(|o| o.id == w.object.id) && !now.iter().any(|o| o.id == w.object.id)).count();
            let end = ends.entry(page).or_insert(list.len().saturating_sub(gone));
            inserts.push(inside(item, Command::Insert { parent: Parent::Page(page), index: *end, object: back(o, at) }));
            *end += 1;
            next.push(Was { object: o.clone(), place: Place::On { item, page }, at });
        }
        self.was = next;
        self.styles = self.doc.text_styles.clone();
        self.unit = self.doc.display_unit;
        self.doc.next_id = self.doc.next_id.max(real.next_id);
        // A copied canvas is known by its own ID from now on.
        for (old, new) in &renamed {
            let Some(o) = self.doc.pages[0].objects.iter_mut().find(|o| o.id == *old) else { continue };
            o.id = *new;
            o.name = Some(format!("{CANVAS}{}", new.get()));
            self.was.push(Was { object: o.clone(), place: Place::Canvas, at: Default::default() });
        }
        first.append(&mut inserts);
        (!first.is_empty()).then_some(Carried { command: Command::Batch(first), deleted, renamed })
    }

    /// The page a new object goes to: the one under its middle, else one it
    /// touches, else where the first thing in it was, else the loose objects
    /// or the page worked in.
    fn page_for(&self, real: &Document, o: &Object, b: &Bounds) -> Option<(Id, Id, (Length, Length))> {
        let on = Bounds { left: b.left + self.origin.0, right: b.right + self.origin.0, top: b.top + self.origin.1, bottom: b.bottom + self.origin.1 };
        let mid = |a: Length, z: Length| Length::from_units((a.units() + z.units()) / 2);
        let areas = items::page_areas(real);
        let ids = |f: Found| real.items().nth(f.item).map(|(i, pages, _)| (i.id, pages[f.page].id));
        let corner = |f: Found| {
            let (_, b) = areas.iter().find(|(g, _)| *g == f)?;
            ids(f).map(|(item, page)| (item, page, (b.left, b.top)))
        };
        let inside = ids_in(o);
        items::page_at(real, mid(on.left, on.right), mid(on.top, on.bottom))
            .and_then(corner)
            .or_else(|| areas.iter().find(|(_, a)| a.touches(&on)).and_then(|(f, _)| corner(*f)))
            .or_else(|| {
                let w = self.was.iter().find(|w| inside.contains(&w.object.id))?;
                let Place::On { item, page } = w.place else { return None };
                Some((item, page, w.at))
            })
            .or_else(|| items::loose_index(real).and_then(|item| ids(Found { item, page: 0 })).map(|(item, page)| (item, page, Default::default())))
            .or_else(|| corner(Found { item: real.place, page: 0 }))
    }
}

/// How far a canvas's box was moved; None when anything else of it changed
/// (a canvas is not resized or turned this way).
fn moved_only(was: &Object, now: &Object) -> Option<(Length, Length)> {
    let (ObjectKind::Rect(a), ObjectKind::Rect(b)) = (&was.kind, &now.kind) else { return None };
    ((a.width, a.height, a.turn) == (b.width, b.height, b.turn)).then(|| (b.x - a.x, b.y - a.y))
}

/// Does this frame continue another frame's text?
fn is_part_of_a_text(doc: &Document, id: Id) -> bool {
    let mut part = false;
    for (_, pages, _) in doc.items() {
        for p in pages {
            for_each_object(&p.objects, &mut |o| {
                if let ObjectKind::Text(t) = &o.kind {
                    part |= t.flow.links.as_ref().is_some_and(|l| l.frames.contains(&id));
                }
            });
        }
    }
    part
}

/// A canvas as it would wait, by its ID.
pub fn item_by_id(doc: &Document, id: Id) -> Option<Item> {
    if doc.item.id == id {
        return items::snapshot(doc);
    }
    doc.waiting.iter().find(|i| i.info.id == id && !i.info.loose).cloned()
}

/// The reverses of a drag's many small steps, kept as one: only the first
/// reverse of each thing matters.
#[derive(Default)]
pub struct Undone(Vec<Command>);

impl Undone {
    /// The reverse of the newest step.
    pub fn add(&mut self, undo: Command) {
        let mut flat = Vec::new();
        flatten(undo, None, &mut flat);
        for c in flat {
            let known = what(&c).is_some_and(|w| self.0.iter().any(|old| what(old).is_some_and(|o| o == w) || removes(old, w.1)));
            if !known {
                // (A reverse is run from the newest step to the oldest.)
                self.0.insert(0, c);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn take(&mut self) -> Command {
        Command::Batch(std::mem::take(&mut self.0))
    }
}

/// The single steps of a command, LAST first, each with the item it is for.
fn flatten(c: Command, item: Option<Id>, out: &mut Vec<Command>) {
    match c {
        Command::Batch(list) => list.into_iter().rev().for_each(|c| flatten(c, item, out)),
        Command::InItem { item, command } => flatten(*command, Some(item), out),
        c => out.push(match item {
            Some(item) => Command::InItem { item, command: Box::new(c) },
            None => c,
        }),
    }
}

/// What a step puts back as a whole: an object (true) or a canvas's place.
fn what(c: &Command) -> Option<(bool, Id)> {
    match c {
        Command::InItem { command, .. } => what(command),
        Command::Replace { object } => Some((true, object.id)),
        Command::SetItem { info } => Some((false, info.id)),
        _ => None,
    }
}

/// Does this step take away the thing itself (it was made in this drag)?
fn removes(c: &Command, id: Id) -> bool {
    match c {
        Command::InItem { command, .. } => removes(command, id),
        Command::Delete { id: d } | Command::DeleteItem { id: d } => *d == id,
        _ => false,
    }
}

/// What a drag of these can line up with besides the page worked in: every
/// other page and object in `view` (canvas positions), as seen from `origin`.
pub fn others(doc: &Document, ids: &[Id], view: &Bounds, origin: (Length, Length)) -> Vec<Bounds> {
    let zero = Length::default();
    let chosen: HashSet<Id> = ids.iter().copied().collect();
    let seen = |b: Bounds| b.touches(view).then(|| Bounds { left: b.left - origin.0, right: b.right - origin.0, top: b.top - origin.1, bottom: b.bottom - origin.1 });
    let areas = items::page_areas(doc);
    let mut out = Vec::new();
    for (item, (info, pages, _)) in doc.items().enumerate() {
        if chosen.contains(&info.id) && !info.loose {
            continue;
        }
        for (page, p) in pages.iter().enumerate() {
            let (left, top) = if info.loose {
                (zero, zero)
            } else {
                let Some((_, b)) = areas.iter().find(|(f, _)| *f == Found { item, page }) else { continue };
                out.extend(seen(*b));
                (b.left, b.top)
            };
            for b in p.objects.iter().filter(|o| !chosen.contains(&o.id) && !o.hidden).filter_map(hit::bounds) {
                out.extend(seen(Bounds { left: b.left + left, right: b.right + left, top: b.top + top, bottom: b.bottom + top }));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::Keys;
    use crate::select::SelectTool;
    use document::history::History;

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    /// Two canvases of two pages; the first is worked in.
    fn doc() -> Document {
        let mut doc = Document::sample_pages(2);
        let copy = items::snapshot(&doc).unwrap();
        let (c, _) = items::insert_copy(&mut doc, copy, CopyTo::Beside);
        c.apply(&mut doc).unwrap();
        doc.activate(0);
        doc
    }

    fn first_on(doc: &Document, item: usize, page: usize) -> Id {
        doc.items().nth(item).unwrap().1[page].objects[0].id
    }

    fn on_canvas(doc: &Document, id: Id) -> Bounds {
        let (_, home) = homes(doc, &[id])[0];
        let areas = items::page_areas(doc);
        match home {
            Home::Canvas(i) => areas.iter().filter(|(f, _)| f.item == i).map(|(_, b)| *b).reduce(|a, b| a.union(b)).unwrap(),
            Home::On(at) => {
                let page = areas.iter().find(|(f, _)| *f == at).map(|(_, b)| (b.left, b.top)).unwrap_or_default();
                let b = hit::bounds(find(&doc.items().nth(at.item).unwrap().1[at.page].objects, id).unwrap()).unwrap();
                Bounds { left: b.left + page.0, right: b.right + page.0, top: b.top + page.1, bottom: b.bottom + page.1 }
            }
        }
    }

    fn by(b: Bounds, dx: f64, dy: f64) -> Bounds {
        Bounds { left: b.left + mm(dx), right: b.right + mm(dx), top: b.top + mm(dy), bottom: b.bottom + mm(dy) }
    }

    /// Runs something on the gathered page and carries it over, as one step.
    fn run(doc: &mut Document, h: &mut History, ids: &[Id], f: impl FnOnce(&mut Document, &mut History)) -> Carried {
        let mut g = gather(doc, 0, ids).unwrap();
        f(&mut g.doc, &mut History::new());
        let c = g.carry_over(doc).unwrap();
        h.execute(doc, c.command.clone()).unwrap();
        assert!(g.carry_over(doc).is_none(), "nothing more to do");
        c
    }

    #[test]
    fn a_drag_moves_things_on_three_pages_as_one_step() {
        let mut doc = doc();
        let before = doc.clone();
        let ids = [first_on(&doc, 0, 0), first_on(&doc, 0, 1), first_on(&doc, 1, 1)];
        assert!(spans(&homes(&doc, &ids)) && !spans(&homes(&doc, &ids[..1])));
        let boxes = ids.map(|id| on_canvas(&doc, id));
        let mut tool = SelectTool::new();
        tool.snapping = false;
        tool.selection.ids = ids.to_vec();
        let mut undone = Undone::default();
        // Every mouse movement gathers anew and is carried over.
        tool.press_selection((10.0, 10.0));
        for mouse in [4.0, 9.0, 12.0] {
            let mut g = gather(&doc, 0, &ids).unwrap();
            let at = (10.0 + mm(mouse).to_pt(), 10.0 + mm(-mouse).to_pt());
            tool.drag_with(&mut g.doc, 0, at, 1.0, mm(1.0), Keys::default());
            undone.add(g.carry_over(&mut doc).unwrap().command.apply(&mut doc).unwrap());
        }
        for (id, was) in ids.iter().zip(boxes) {
            assert_eq!(on_canvas(&doc, *id), by(was, 12.0, -12.0));
        }
        let mut h = History::new();
        let Command::Batch(steps) = undone.take() else { panic!() };
        assert_eq!(steps.len(), 3, "one reverse for each, not for each movement");
        h.record_done(Command::Batch(steps));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, before);
    }

    #[test]
    fn canvases_and_objects_move_together() {
        let mut doc = doc();
        let second = doc.waiting[0].info.id;
        let ids = [second, first_on(&doc, 0, 0)];
        let was = ids.map(|id| on_canvas(&doc, id));
        let mut h = History::new();
        run(&mut doc, &mut h, &ids, |d, h| h.execute(d, Command::Move { ids: ids.to_vec(), dx: mm(30.0), dy: mm(5.0) }).unwrap());
        assert_eq!(ids.map(|id| on_canvas(&doc, id)), was.map(|b| by(b, 30.0, 5.0)));
        h.undo(&mut doc).unwrap();
        assert_eq!(ids.map(|id| on_canvas(&doc, id)), was);
    }

    #[test]
    fn deleting_takes_objects_and_canvases() {
        let mut doc = doc();
        let second = doc.waiting[0].info.id;
        let object = first_on(&doc, 0, 1);
        let before = doc.clone();
        let mut h = History::new();
        let c = run(&mut doc, &mut h, &[second, object], |d, h| {
            let all = d.pages[0].objects.iter().map(|o| Command::Delete { id: o.id }).collect();
            h.execute(d, Command::Batch(all)).unwrap()
        });
        assert_eq!(c.deleted, vec![second]);
        assert!(doc.item_count() == 1 && homes(&doc, &[object]).is_empty());
        h.undo(&mut doc).unwrap();
        assert_eq!(doc, before);
    }

    #[test]
    fn copies_land_on_the_page_they_lie_on() {
        let mut doc = doc();
        let second = doc.waiting[0].info.id;
        let ids = [first_on(&doc, 0, 1), second];
        let was = ids.map(|id| on_canvas(&doc, id));
        let mut h = History::new();
        let mut copies = Vec::new();
        let c = run(&mut doc, &mut h, &ids, |d, h| {
            let (c, new) = crate::clipboard::duplicate(d, &ids, (mm(0.0), mm(0.0))).unwrap();
            h.execute(d, c).unwrap();
            copies = new;
        });
        assert_eq!(doc.item_count(), 3);
        let new: Vec<Id> = copies.iter().map(|id| c.renamed.iter().find(|(a, _)| a == id).map_or(*id, |(_, b)| *b)).collect();
        let there = homes(&doc, &new);
        assert_eq!(there.len(), 2);
        assert!(there.iter().any(|(_, h)| *h == Home::On(Found { item: 0, page: 1 })));
        assert_eq!(on_canvas(&doc, new[0]), was[0]);
        // (A canvas never lies on another: the copy stands beside it.)
        assert_eq!(on_canvas(&doc, new[1]).width(), was[1].width());
    }

    #[test]
    fn two_copied_canvases_get_two_names_and_two_places() {
        let mut doc = doc();
        let ids = [doc.item.id, doc.waiting[0].info.id];
        let mut h = History::new();
        run(&mut doc, &mut h, &ids, |d, h| {
            let (c, _) = crate::clipboard::duplicate(d, &ids, (mm(0.0), mm(0.0))).unwrap();
            h.execute(d, c).unwrap();
        });
        let names: HashSet<String> = doc.items().map(|(i, ..)| items::shown_name(i)).collect();
        assert_eq!((doc.item_count(), names.len()), (4, 4));
        let all: Vec<Id> = doc.items().map(|(i, ..)| i.id).collect();
        let boxes: Vec<Bounds> = all.iter().map(|id| on_canvas(&doc, *id)).collect();
        for (n, a) in boxes.iter().enumerate() {
            assert!(boxes[n + 1..].iter().all(|b| a.right <= b.left || b.right <= a.left));
        }
    }

    #[test]
    fn a_group_made_across_pages_goes_to_one_page_and_undo_takes_it_apart() {
        let mut doc = doc();
        let ids = [first_on(&doc, 0, 0), first_on(&doc, 1, 0)];
        let was = ids.map(|id| on_canvas(&doc, id));
        let before = doc.clone();
        let mut h = History::new();
        let mut group = Id::default();
        run(&mut doc, &mut h, &ids, |d, h| {
            let (c, g) = crate::group::group(d, &ids).unwrap();
            h.execute(d, c).unwrap();
            group = g;
        });
        assert_eq!(homes(&doc, &ids)[0].1, homes(&doc, &ids)[1].1);
        assert_eq!(on_canvas(&doc, group), was[0].union(was[1]));
        h.undo(&mut doc).unwrap();
        // (Numbers handed out are never used again.)
        doc.next_id = before.next_id;
        assert_eq!(doc, before);
    }

    #[test]
    fn a_canvas_is_not_resized_this_way_and_reading_changes_nothing() {
        let mut doc = doc();
        let second = doc.waiting[0].info.id;
        let mut g = gather(&doc, 1, &[second, first_on(&doc, 0, 0)]).unwrap();
        let before = doc.clone();
        assert!(g.carry_over(&mut doc).is_none());
        let id = second;
        let mut o = g.doc.find_object(id).unwrap().clone();
        if let ObjectKind::Rect(r) = &mut o.kind {
            r.width = mm(20.0);
        }
        Command::Replace { object: o }.apply(&mut g.doc).unwrap();
        assert!(g.carry_over(&mut doc).is_none());
        assert_eq!(doc, before);
    }

    #[test]
    fn a_linked_text_keeps_its_words_and_links() {
        use document::flow;
        let mut doc = Document::sample_pages(1);
        let mut h = History::new();
        let (c, id) = crate::flow::fill_pages(&mut doc, 0).unwrap();
        h.execute(&mut doc, c).unwrap();
        let mut e = crate::text_edit::TextEdit::new(&doc, id, 0, false).unwrap();
        e.paste_text(&mut doc, &mut h, &"some words in a line of text\n".repeat(400));
        let chain = flow::chain_of(&doc, id);
        let words = |d: &Document| {
            let ObjectKind::Text(t) = &d.find_object(id).unwrap().kind else { panic!() };
            (t.story.text.clone(), t.flow.clone())
        };
        let (was, ids) = (words(&doc), [chain[0], chain[2]]);
        let boxes = ids.map(|id| on_canvas(&doc, id));
        run(&mut doc, &mut h, &ids, |d, h| h.execute(d, Command::Move { ids: ids.to_vec(), dx: mm(3.0), dy: mm(0.0) }).unwrap());
        // (More pages may follow: a long text gets a few at each step.)
        assert!(words(&doc).0 == was.0 && flow::chain_of(&doc, id).starts_with(&chain));
        assert_eq!(ids.map(|id| on_canvas(&doc, id)), boxes.map(|b| by(b, 3.0, 0.0)));
    }
}
