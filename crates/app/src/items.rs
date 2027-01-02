//! The project canvas in the window (`document::items`): going to another
//! item with a click, the items' names above them on the canvas (click =
//! work there, drag = move the item), the items in the left panel, and the
//! "detached" rows with "Apply to all items" and "Back to shared".

use crate::canvas::Held;
use crate::App;
use document::edit::Command;
use document::items::{self, Shared};
use document::model::Id;
use document::units::Length;
use ui::{tr, Control, Menu, MenuItem, TextField};

/// The left panel's "+" (a toolbar-like button).
pub const ITEM_ADD_BUTTON: u32 = 940;
/// The "+" of a canvas's "Pages" line: this plus the canvas's place.
pub const PAGE_ADD: u32 = 60_000;
/// The menu of an item.
const ITEM_RENAME: u32 = 960;
const ITEM_DUPLICATE: u32 = 961;
const ITEM_DELETE: u32 = 962;

pub fn is_item_menu(id: u32) -> bool {
    (ITEM_RENAME..=ITEM_DELETE).contains(&id)
}

/// The two buttons of a detached setting: "Apply to all items" (even) and
/// "Back to shared" (odd), for the unit, density, style and master.
const DETACHED: u32 = 1560;
pub const OF_UNIT: u32 = 0;
pub const OF_PPI: u32 = 1;
pub const OF_STYLE: u32 = 2;
pub const OF_MASTER: u32 = 3;

pub fn is_detached_id(id: u32) -> bool {
    (DETACHED..DETACHED + 8).contains(&id)
}

/// Between a page's top edge and the name above it (window pixels).
const NAME_ABOVE: f64 = 8.0;
/// The rulers' thickness (names never lie under them).
const RULER: f64 = 20.0;

/// An item being dragged by its name.
#[derive(Debug, Clone)]
pub struct ItemDrag {
    /// Where on the canvas (points) the press was.
    start: (f64, f64),
    /// Its place before.
    from: (Length, Length),
    moved: bool,
    /// What it can line up with, and its area at the start.
    targets: editor::snap::Targets,
    area: editor::hit::Bounds,
    /// The red lines and equal gaps now (canvas positions).
    pub lines: Vec<editor::snap::Guide>,
    pub gaps: Vec<editor::snap::EqualGap>,
    /// Alt: a copy is dragged; this stands where the original is (put among
    /// the waiting items only while dragging).
    copy: Option<items::Item>,
}

impl App {
    /// An item's name (it never changes by itself).
    pub fn item_name(&self, index: usize) -> String {
        match self.session.doc.items().nth(index) {
            Some((info, ..)) if info.loose => tr!("item-loose"),
            Some((info, ..)) => items::shown_name(info),
            None => String::new(),
        }
    }

    /// Nothing is selected: no object, no page and no canvas (after a click
    /// on the empty canvas, like Figma).
    pub fn nothing_selected(&self) -> bool {
        self.canvas.nothing && self.canvas.tool.selection.ids.is_empty() && self.typing.edit.is_none() && self.session.doc.editing.is_none()
    }

    /// The canvas itself is selected (by its name or row).
    pub fn whole_item_selected(&self) -> bool {
        let doc = &self.session.doc;
        self.canvas.item_selected && !doc.item.loose && doc.editing.is_none() && self.canvas.tool.selection.ids.is_empty() && self.typing.edit.is_none()
    }

    /// Alt shows the space from this canvas to others: it is selected, or
    /// nothing on it is.
    pub fn measures_from_item(&self) -> bool {
        let doc = &self.session.doc;
        self.whole_item_selected() || (!self.nothing_selected() && !doc.item.loose && doc.editing.is_none() && self.canvas.tool.selection.ids.is_empty() && self.typing.edit.is_none())
    }

    /// A page picture dropped in the list, before page `at` of canvas `to`.
    pub fn drop_page(&mut self, from: items::Found, to: usize, at: usize) {
        if from.item == to {
            let at = if at > from.page { at - 1 } else { at };
            if at != from.page && self.enter_item(to) {
                self.move_page(from.page, at);
            }
            return;
        }
        self.finish_text_edit();
        let Some(target) = self.session.doc.items().nth(to).map(|(i, ..)| i.id) else { return };
        let session = &mut self.session;
        let command = match items::send_page(&mut session.doc, from, to, at) {
            Ok(c) => c,
            Err(items::PageStays::Linked) => return self.toast(&tr!("page-send-linked")),
            Err(items::PageStays::NotPossible) => return,
        };
        // (First there: the canvas it leaves may go away.)
        if !self.enter_item(to) {
            return;
        }
        let session = &mut self.session;
        if session.history.execute(&mut session.doc, command).is_err() {
            return;
        }
        if let Some(index) = self.session.doc.item_index(target) {
            self.enter_item(index);
            self.viewport.go_to_page(&self.session.doc, at);
            self.pages.open_items.insert(target);
        }
        self.changed();
    }

    /// "0" and Ctrl+0: the page (or spread) fills the view; among loose
    /// objects the selected ones do (or all of them).
    pub fn fit_view(&mut self) {
        let doc = &self.session.doc;
        if !doc.item.loose {
            self.viewport.fit();
            return;
        }
        let selected = editor::hit::bounds_of_all(self.canvas.tool.selected(doc).into_iter());
        let Some(b) = selected.or_else(|| editor::hit::bounds_of_all(doc.pages[0].objects.iter())) else { return };
        // (Never closer than for something 10 mm large.)
        let least = Length::from_mm(5.0);
        let mid = |a: Length, z: Length| Length::from_units((a.units() + z.units()) / 2);
        let (x, y) = (mid(b.left, b.right), mid(b.top, b.bottom));
        let b = [b.left.min(x - least).to_pt(), b.top.min(y - least).to_pt(), b.right.max(x + least).to_pt(), b.bottom.max(y + least).to_pt()];
        self.viewport.user_view = Some(render::View::fit_box(self.viewport.width, self.viewport.height, b));
    }

    /// The canvas under the mouse (not the active one), or a loose object:
    /// its area. `loose`: loose objects count too.
    pub fn canvas_under_mouse(&self, loose: bool) -> Option<editor::hit::Bounds> {
        let doc = &self.session.doc;
        let (x, y) = self.canvas_point(self.pointer.0, self.pointer.1)?;
        if loose {
            if let Some(b) = self.other_item_at(self.pointer.0, self.pointer.1).filter(|(i, ..)| Some(*i) == items::loose_index(doc)).and_then(|(_, _, b)| b) {
                return Some(b);
            }
        }
        let found = items::page_at(doc, x, y).filter(|f| f.item != doc.place)?;
        items::page_areas(doc).into_iter().filter(|(f, _)| f.item == found.item).map(|(_, a)| a).reduce(|a, b| a.union(b))
    }

    /// Ctrl+D with a canvas selected.
    pub fn duplicate_item(&mut self) {
        if let Some((command, id)) = items::duplicate(&mut self.session.doc) {
            self.new_item_made(command, id);
        }
    }

    /// Paste a canvas copied in this window.
    pub fn paste_item(&mut self, number: u64) {
        let Some((_, item)) = self.canvas.copied_item.clone().filter(|(n, _)| *n == number) else {
            self.toast(&tr!("item-paste-elsewhere"));
            return;
        };
        self.end_master_edit();
        let (command, id) = items::insert_copy(&mut self.session.doc, item, items::CopyTo::Beside);
        self.new_item_made(command, id);
    }

    /// Dragged layers dropped on another canvas's page (or, None, out of all
    /// pages): they go there, stay selected, and that canvas is worked in.
    pub fn send_layers(&mut self, ids: &[Id], to: Option<items::Found>) {
        let session = &mut self.session;
        let Some((command, item, page)) = items::send(&mut session.doc, ids, to) else {
            self.toast(&tr!("item-send-linked"));
            return;
        };
        if session.history.execute(&mut session.doc, command).is_err() {
            return;
        }
        if let Some(index) = self.session.doc.item_index(item) {
            if self.enter_item(index) {
                self.viewport.set_page(&self.session.doc, page);
                let doc = &self.session.doc;
                self.canvas.tool.selection.ids = ids.iter().copied().filter(|id| doc.find_object(*id).is_some()).collect();
                // (So its page opens in the list.)
                self.pages.last_selection.clear();
            }
        }
        self.changed();
        self.update_overlay();
    }

    /// After a press with the Select tool: did it land on nothing at all?
    pub fn note_empty_press(&mut self, wx: f64, wy: f64) {
        let on_page = self.canvas_point(wx, wy).is_some_and(|(x, y)| items::page_at(&self.session.doc, x, y).is_some());
        self.canvas.nothing = self.canvas.tool.selection.ids.is_empty() && !on_page;
    }

    /// While a selection box is dragged: what it selects on the whole canvas.
    /// (Shift adds on the page worked in; so does a box inside a group or a
    /// master.)
    pub fn box_on_canvas(&mut self) {
        self.canvas.boxed = None;
        let doc = &self.session.doc;
        let tool = &self.canvas.tool;
        let Some((from, to)) = tool.selection_box().filter(|_| !self.canvas.shift && tool.selection.scope.is_none() && doc.editing.is_none()) else { return };
        let Some(&(x, y)) = document::pages::canvas_positions(doc).get(self.viewport.page) else { return };
        let on_canvas = |p: (f64, f64)| (Length::from_pt(p.0) + x, Length::from_pt(p.1) + y);
        let (from, to) = (on_canvas(from), on_canvas(to));
        let boxed = editor::area::in_box(doc, &editor::hit::Bounds::from_corners(from, to), from);
        // (Those on this page the tool has selected already.)
        let here = items::Found { item: doc.place, page: self.viewport.page };
        if !matches!(&boxed, editor::area::Boxed::Objects(at, _) if *at == here) {
            self.canvas.tool.selection.ids.clear();
        }
        self.canvas.boxed = Some(boxed);
    }

    /// The selection box was let go: go where its things are.
    pub fn select_boxed(&mut self, boxed: editor::area::Boxed) {
        use editor::area::Boxed;
        let (at, ids) = match boxed {
            Boxed::Nothing => return,
            Boxed::Canvas(item) => (items::Found { item, page: 0 }, Vec::new()),
            Boxed::Page(at) => (at, Vec::new()),
            Boxed::Objects(at, ref ids) => (at, ids.clone()),
        };
        if !self.enter_item(at.item) {
            return;
        }
        self.viewport.set_page(&self.session.doc, at.page);
        self.canvas.tool.clear();
        self.canvas.tool.selection.ids = ids;
        self.canvas.item_selected = matches!(boxed, Boxed::Canvas(_));
        // (The view stays where it is.)
        self.viewport.user_view = self.viewport.canvas_view(&self.session.doc);
    }

    /// Work in another item; the view stays where it is. False when that is
    /// not possible.
    pub fn enter_item(&mut self, index: usize) -> bool {
        self.canvas.nothing = false;
        self.canvas.item_selected = false;
        if index == self.session.doc.place && self.session.doc.editing.is_none() {
            return true;
        }
        self.finish_text_edit();
        self.apply_rename();
        self.end_master_edit();
        self.stop_linking();
        self.canvas.adjust = None;
        self.viewport.user_view = self.viewport.canvas_view(&self.session.doc);
        self.canvas.tool.clear();
        self.canvas.hovered = None;
        if !self.session.doc.activate(index) {
            return false;
        }
        self.arrived_in_item(0);
        true
    }

    /// After the active item changed (also by undo): the window follows.
    pub fn arrived_in_item(&mut self, page: usize) {
        self.session.history.work_in(self.session.doc.item.id);
        self.viewport.page = page.min(self.session.doc.pages.len().saturating_sub(1));
        self.canvas.duplicate_memory = None;
        self.canvas.hover_elsewhere = None;
        self.pages.shown_current = None;
        self.pages.before_master = None;
        self.apply_aid_settings();
    }

    /// A canvas point (length units) of a window point.
    fn canvas_point(&self, wx: f64, wy: f64) -> Option<(Length, Length)> {
        Some(self.viewport.canvas_view(&self.session.doc)?.to_page(wx, wy))
    }

    /// Before a press at a window point works on the active item: is the
    /// point on another one (its page, or an object of it)? Then its place
    /// and page, and the object's box on the canvas.
    pub fn other_item_at(&self, wx: f64, wy: f64) -> Option<(usize, usize, Option<editor::hit::Bounds>)> {
        let doc = &self.session.doc;
        if doc.waiting.is_empty() || doc.editing.is_some() {
            return None;
        }
        let tol = self.tolerance();
        let at = self.page_point(wx, wy)?;
        let tool = &self.canvas.tool;
        if tool.handle_at(doc, at, tol * 1.5).is_some() || tool.rotate_zone_at(doc, at, self.px_to_pt(1.0)).is_some() {
            return None;
        }
        if let Some((b, _)) = tool.selection_bounds(doc) {
            if at.0 >= b.left.to_pt() - tol && at.0 <= b.right.to_pt() + tol && at.1 >= b.top.to_pt() - tol && at.1 <= b.bottom.to_pt() + tol {
                return None;
            }
        }
        let (cx, cy) = self.canvas_point(wx, wy)?;
        // An object of an item under the point: its page and box.
        let object_at = |index: usize| -> Option<(usize, editor::hit::Bounds)> {
            let (info, pages, facing) = doc.items().nth(index)?;
            let zero = Length::default();
            let places = if info.loose { vec![(zero, zero)] } else { document::pages::column(pages, facing) };
            pages.iter().zip(places).enumerate().rev().find_map(|(i, (page, (x, y)))| {
                let (left, top) = (info.x + x, info.y + y);
                let o = editor::hit::top_most(&page.objects, (cx - left).to_pt(), (cy - top).to_pt(), tol)?;
                let b = editor::hit::bounds(o)?;
                Some((i, editor::hit::Bounds { left: b.left + left, right: b.right + left, top: b.top + top, bottom: b.bottom + top }))
            })
        };
        // Loose objects lie over everything.
        let loose = items::loose_index(doc);
        if let Some((l, (page, b))) = loose.and_then(|l| Some((l, object_at(l)?))) {
            return (l != doc.place).then_some((l, page, Some(b)));
        }
        if object_at(doc.place).is_some() {
            return None;
        }
        if let Some(found) = items::page_at(doc, cx, cy) {
            let hit = object_at(found.item).map(|(_, b)| b);
            return (found.item != doc.place).then_some((found.item, found.page, hit));
        }
        (0..doc.item_count()).filter(|&i| i != doc.place && Some(i) != loose).find_map(|i| object_at(i).map(|(page, b)| (i, page, Some(b))))
    }

    /// A press goes to the item under it.
    pub fn enter_item_at(&mut self, wx: f64, wy: f64) {
        if let Some((item, page, _)) = self.other_item_at(wx, wy) {
            if self.enter_item(item) {
                self.viewport.set_page(&self.session.doc, page);
            }
        }
    }

    /// The names above the items on the canvas: place and box (window
    /// pixels from the canvas's corner).
    fn item_names(&self) -> Vec<(usize, [f64; 4], String)> {
        let doc = &self.session.doc;
        if doc.editing.is_some() {
            return Vec::new();
        }
        let Some(view) = self.viewport.canvas_view(doc) else { return Vec::new() };
        let h = ui::text_size() * 1.2;
        let edge = if self.settings.show_rulers { RULER } else { 0.0 };
        items::page_areas(doc)
            .into_iter()
            .filter(|(f, _)| f.page == 0)
            .filter_map(|(f, area)| {
                let (x, y) = view.to_window(area.left, area.top);
                let (right, _) = view.to_window(area.right, area.top);
                let name = crate::pages_panel::fitted(&self.item_name(f.item), (right - x).max(24.0));
                let r = [x, y - NAME_ABOVE - h, x + ui::label_width(&name), y - NAME_ABOVE + 2.0];
                let shown = !name.is_empty() && r[1] >= edge && r[0] >= edge && r[0] < self.viewport.width && r[1] < self.viewport.height;
                shown.then_some((f.item, r, name))
            })
            .collect()
    }

    /// The names, to draw under the panels.
    pub fn item_name_pieces(&self) -> Vec<render::ui::UiItem> {
        let (ox, oy) = self.canvas_origin();
        let place = if self.nothing_selected() { usize::MAX } else { self.session.doc.place };
        self.item_names()
            .into_iter()
            .map(|(i, r, text)| render::ui::UiItem::Text {
                x: ox + r[0],
                y: oy + r[1],
                size: ui::text_size(),
                weight: 400,
                color: if i == place { render::ui::Rgba(90, 185, 255, 255) } else { render::ui::Rgba(215, 215, 215, 255) },
                text,
            })
            .collect()
    }

    /// A press on an item's name: work in it, and maybe drag it.
    pub fn item_name_press(&mut self, wx: f64, wy: f64) -> bool {
        if self.canvas.draw.is_some() {
            return false;
        }
        let hit = self.item_names().into_iter().find(|(_, r, _)| wx >= r[0] - 2.0 && wx <= r[2] + 4.0 && wy >= r[1] && wy <= r[3]);
        let Some((index, ..)) = hit else { return false };
        if !self.enter_item(index) {
            return false;
        }
        self.canvas.tool.clear();
        self.canvas.item_selected = true;
        // (From here on the view must not follow the item.)
        self.viewport.user_view = self.viewport.canvas_view(&self.session.doc);
        if let (Some((x, y)), Some(area)) = (self.canvas_point(wx, wy), items::active_area(&self.session.doc)) {
            let doc = &self.session.doc;
            let targets = editor::snap::canvas_targets(doc, Some(doc.place));
            self.canvas.item_drag = Some(ItemDrag { start: (x.to_pt(), y.to_pt()), from: (doc.item.x, doc.item.y), moved: false, targets, area, lines: Vec::new(), gaps: Vec::new(), copy: None });
            self.canvas.held = Some(Held::Item);
        }
        self.update_overlay();
        true
    }

    /// The item follows the mouse: its edges and middle line up with the other
    /// canvases, else whole steps of the unit (Ctrl: freely).
    pub fn item_drag_to(&mut self, wx: f64, wy: f64) {
        let Some((x, y)) = self.canvas_point(wx, wy) else { return };
        let threshold = self.px_to_pt(3.0);
        let (step, free, snapping, distance) = (self.session.doc.unit().step(), self.canvas.ctrl, self.settings.snapping, self.snap_distance());
        let Some(drag) = self.canvas.item_drag.as_mut() else { return };
        let (dx, dy) = (x.to_pt() - drag.start.0, y.to_pt() - drag.start.1);
        if !drag.moved && dx.hypot(dy) < threshold {
            return;
        }
        if !drag.moved && self.canvas.alt {
            drag.copy = items::snapshot(&self.session.doc);
            // (The original is shown where it was.)
            self.session.doc.waiting.extend(drag.copy.clone());
        }
        drag.moved = true;
        let (rx, ry) = (Length::from_pt(dx), Length::from_pt(dy));
        let ((dx, dy), lines, gaps) = if free { ((rx, ry), Vec::new(), Vec::new()) } else { editor::snap::move_item(&drag.area, &drag.targets, rx, ry, distance, step, snapping) };
        (drag.lines, drag.gaps) = (lines, gaps);
        self.session.doc.item.x = drag.from.0 + dx;
        self.session.doc.item.y = drag.from.1 + dy;
        self.update_overlay();
    }

    /// Let go of an item: it stays, or slides to the nearest free place.
    /// `cancel` (Esc): back where it was.
    pub fn item_drag_end(&mut self, cancel: bool) {
        let Some(drag) = self.canvas.item_drag.take() else { return };
        let session = &mut self.session;
        if drag.copy.is_some() {
            session.doc.waiting.pop();
        }
        let (dx, dy) = (session.doc.item.x - drag.from.0, session.doc.item.y - drag.from.1);
        (session.doc.item.x, session.doc.item.y) = drag.from;
        if let Some(copy) = drag.copy {
            if !cancel {
                let (command, id) = items::insert_copy(&mut session.doc, copy, items::CopyTo::Moved(dx, dy));
                self.new_item_made(command, id);
            }
            self.update_overlay();
            return;
        }
        if drag.moved && !cancel {
            if let (Some(a), Some(p)) = (items::active_area(&session.doc), session.doc.pages.first()) {
                let there = editor::hit::Bounds { left: a.left + dx, right: a.right + dx, top: a.top + dy, bottom: a.top + dy + p.height };
                if items::into_canvas(&there) != Default::default() {
                    self.toast(&tr!("canvas-ends"));
                }
            }
            let session = &mut self.session;
            if let Some(c) = items::move_item(&session.doc, dx, dy) {
                if session.history.execute(&mut session.doc, c).is_ok() {
                    self.changed();
                }
            }
        }
        self.update_overlay();
    }

    /// After objects were dropped or drawn: when they left their item (onto
    /// another one's page, or away from every page), they go there, in the
    /// same undo step, and stay selected.
    pub fn settle_on_item(&mut self) {
        let ids = self.canvas.tool.selection.ids.clone();
        let session = &mut self.session;
        // (A drag records its own step: the end of the canvas comes here.)
        if let Some(back) = items::keep_inside(&session.doc, &ids) {
            if session.history.execute_joined(&mut session.doc, back).is_ok() {
                self.toast(&tr!("canvas-ends"));
            }
        }
        let from = self.viewport.page;
        let session = &mut self.session;
        let Some((command, item, page)) = items::rehome(&mut session.doc, from, &ids) else { return };
        if session.history.execute_joined(&mut session.doc, command).is_err() {
            return;
        }
        let Some(index) = self.session.doc.item_index(item) else { return };
        if self.enter_item(index) {
            self.viewport.set_page(&self.session.doc, page);
            self.canvas.tool.selection.ids = ids;
        }
    }

    // --- The left panel ------------------------------------------------------

    /// "+": a new item with one page, right of the others, and go there.
    pub fn add_item(&mut self) {
        self.end_master_edit();
        self.finish_text_edit();
        let (command, id) = items::new_item(&mut self.session.doc);
        self.new_item_made(command, id);
        self.viewport.go_to_page(&self.session.doc, 0);
        self.update_overlay();
    }

    /// Whether a canvas is dragged as a copy (Alt): then the last waiting
    /// item only stands for the original.
    pub fn copying_item(&self) -> bool {
        self.canvas.item_drag.as_ref().is_some_and(|d| d.copy.is_some())
    }

    /// A new or copied canvas goes in and is selected; the view moves only
    /// when it would be out of sight.
    fn new_item_made(&mut self, command: Command, id: Id) {
        let session = &mut self.session;
        if session.history.execute(&mut session.doc, command).is_ok() {
            if let Some(index) = session.doc.item_index(id) {
                self.enter_item(index);
                self.canvas.item_selected = true;
                self.show_active_item();
            }
            self.changed();
        }
        self.update_overlay();
    }

    /// Scrolls (never zooms) so that the active canvas can be seen.
    fn show_active_item(&mut self) {
        let doc = &self.session.doc;
        let (Some(view), Some(a)) = (self.viewport.canvas_view(doc), items::active_area(doc)) else { return };
        let ((l, t), (r, b)) = (view.to_window(a.left, a.top), view.to_window(a.right, a.bottom));
        self.viewport.user_view = Some(view);
        let (w, h) = (self.viewport.width, self.viewport.height);
        if r < 40.0 || l > w - 40.0 || b < 40.0 || t > h - 40.0 {
            // Its first page's top into the upper middle.
            self.viewport.scroll_by(&self.session.doc, w / 2.0 - (l + r) / 2.0, h / 4.0 - t);
        }
    }

    /// "+" beside "Pages": a new page after a canvas's last one.
    pub fn add_page_to(&mut self, index: usize) {
        if self.enter_item(index) {
            let last = self.session.doc.pages.len().saturating_sub(1);
            self.viewport.set_page(&self.session.doc, last);
            self.add_page(false);
        }
    }

    /// Go to an item from the list: it opens there, its first page fitted
    /// (loose objects: the box around them).
    pub fn open_item(&mut self, index: usize) {
        if !self.enter_item(index) {
            return;
        }
        if self.session.doc.item.loose {
            if let Some(b) = editor::hit::bounds_of_all(self.session.doc.pages[0].objects.iter()) {
                let b = [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
                self.viewport.user_view = Some(render::View::fit_box(self.viewport.width, self.viewport.height, b));
            }
        } else {
            self.viewport.go_to_page(&self.session.doc, 0);
            self.canvas.item_selected = true;
        }
        self.update_overlay();
    }

    /// A loose object's row was clicked: it is selected (Shift: added).
    pub fn select_loose(&mut self, id: Id, shift: bool) {
        let Some(holder) = items::loose_index(&self.session.doc) else { return };
        if self.enter_item(holder) {
            self.select_from_list(0, id, shift);
        }
    }

    pub fn open_item_menu(&mut self, index: usize, p: (f64, f64)) {
        if !self.enter_item(index) || self.session.doc.item.loose {
            return;
        }
        let last = self.session.doc.items().filter(|(i, ..)| !i.loose).count() < 2;
        let item = |id, label: String, enabled| MenuItem { id, label, shortcut: String::new(), enabled, picture: None };
        let entries = vec![item(ITEM_RENAME, tr!("item-rename"), true), item(ITEM_DUPLICATE, tr!("item-duplicate"), true), item(ITEM_DELETE, tr!("item-delete"), !last)];
        self.pages.menu = Some(Menu::new(p, entries, self.window_size()));
    }

    pub fn item_menu_choose(&mut self, id: u32) {
        match id {
            ITEM_RENAME => self.start_item_rename(),
            ITEM_DUPLICATE => self.duplicate_item(),
            ITEM_DELETE => self.delete_item(),
            _ => {}
        }
        self.update_overlay();
    }

    /// The active item's name can be typed in its row.
    pub fn start_item_rename(&mut self) {
        if self.session.doc.item.loose {
            return;
        }
        let mut field = TextField::new(self.item_name(self.session.doc.place));
        field.key(ui::FieldKey::SelectAll, false, false);
        self.pages.item_rename = Some(field);
        self.update_overlay();
    }

    /// Delete the active item with everything on it (Ctrl+Z brings it back).
    pub fn delete_item(&mut self) {
        let doc = &self.session.doc;
        let (id, place) = (doc.item.id, doc.place);
        // The one before it (else after it) opens.
        let next = (0..place).rev().chain(place + 1..doc.item_count()).find(|&i| doc.items().nth(i).is_some_and(|(info, ..)| !info.loose));
        let Some(next) = next else {
            self.toast(&tr!("item-last"));
            return;
        };
        if !self.enter_item(next) {
            return;
        }
        let session = &mut self.session;
        if items::delete(&session.doc, id).is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok()) {
            // Nothing is selected then, and the view stays.
            self.canvas.nothing = true;
            self.changed();
        }
    }

    /// The name typed for the active item (empty: it keeps its name).
    pub fn apply_item_rename(&mut self, text: &str) {
        let usual = self.item_name(self.session.doc.place);
        let session = &mut self.session;
        let name = text.trim();
        if name == usual || name.is_empty() {
            return;
        }
        let info = items::ItemInfo { name: name.to_string(), ..session.doc.item.clone() };
        if session.history.execute(&mut session.doc, Command::SetItem { info }).is_ok() {
            self.changed();
        }
    }

    // --- Detached settings -----------------------------------------------------

    fn detached_what(&self, of: u32) -> Option<Shared> {
        Some(match of {
            OF_UNIT => Shared::Unit,
            OF_PPI => Shared::Ppi,
            OF_STYLE => {
                let edit = self.typing.edit.as_ref();
                let state = editor::text_styles::read(&self.session.doc, &self.canvas.tool.selection.ids, edit)?;
                Shared::Style(state.style.same()?.clone())
            }
            _ => Shared::Master(self.session.doc.editing.as_ref()?.master),
        })
    }

    /// "Detached from the other items" and its two buttons, when the active
    /// item has its own version. Returns where the next row starts.
    pub fn detached_rows(&self, c: &mut Vec<Control>, of: u32, y: f64, left: f64, right: f64) -> f64 {
        const ROW: f64 = 32.0;
        if !self.detached_what(of).is_some_and(|w| self.session.doc.is_detached(&w)) {
            return y;
        }
        c.push(Control::Note { rect: [left, y, right, y + 24.0], text: tr!("detached-note"), dim: true });
        let (top, half) = (y + 24.0, (right - left - 8.0) / 2.0);
        c.push(Control::Button { id: DETACHED + of * 2, rect: [left, top, left + half, top + 26.0], text: tr!("detached-apply") });
        c.push(Control::Button { id: DETACHED + of * 2 + 1, rect: [left + half + 8.0, top, right, top + 26.0], text: tr!("detached-back") });
        top + ROW
    }

    pub fn detached_click(&mut self, id: u32) {
        let (of, all) = ((id - DETACHED) / 2, (id - DETACHED).is_multiple_of(2));
        let Some(what) = self.detached_what(of) else { return };
        let editing = self.session.doc.editing.as_ref().map(|e| e.master);
        let session = &mut self.session;
        let done = if let Shared::Style(style) = &what {
            editor::text_styles::share(&mut session.doc, &mut session.history, style, all)
        } else {
            // (A master being edited is put back first, then shown again.)
            session.doc.leave_editing();
            let command = if all { items::apply_to_all(&session.doc, &what) } else { items::back_to_shared(&session.doc, &what) };
            let done = command.is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok());
            if let Some(master) = editing {
                session.doc.start_editing(master);
            }
            done
        };
        if done {
            self.canvas.tool.forget_missing(&self.session.doc);
            self.viewport.page = self.viewport.page.min(self.session.doc.pages.len().saturating_sub(1));
            self.changed();
        }
        self.update_overlay();
    }
}
