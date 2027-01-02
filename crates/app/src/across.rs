//! Working with a selection across pages and canvases (`editor::across`):
//! for the moment something is done with it, the window's document is the
//! small one where everything selected lies on one page, so every tool and
//! the panel work as always; then the change is carried over to the real
//! document. A drag is one undo step.

use crate::canvas::Held;
use crate::App;
use document::history::History;
use document::items::{self, Found};
use document::model::Id;
use document::units::Length;
use editor::across::{self, Gathered, Home, Undone};
use ui::{tr, Widgets};
use winit::event::{ElementState, WindowEvent};

/// The selection across pages (part of the canvas's state).
#[derive(Default)]
pub struct Wide {
    /// What is selected may lie on several pages (`App::wide_now` looks).
    pub on: bool,
    /// The window's document is the small one right now.
    pub inside: bool,
    /// The small document, kept while something is held.
    gathered: Option<Kept>,
    /// The page worked in, meanwhile.
    page: usize,
    /// A drag of the whole selection is going on.
    pub dragging: bool,
    /// The drag moved or changed things: they go to the page they lie on.
    pub dropped: bool,
    /// The open menu belongs to the right panel.
    menu: bool,
    /// What was selected before a selection box drawn with Shift.
    pub before: Vec<Id>,
    /// For this picture: the right panel, and the selection's box and number.
    pub panel: std::cell::RefCell<Option<Widgets>>,
    pub numbers: Option<(editor::hit::Bounds, usize)>,
}

struct Kept {
    gathered: Gathered,
    history: History,
    undone: Undone,
}

impl App {
    /// Is the selection more than objects of one page, and can it be worked
    /// with as a whole now?
    pub fn wide_now(&self) -> bool {
        self.canvas.wide.on
            && !self.canvas.wide.inside
            && self.canvas.tool.selection.scope.is_none()
            && self.typing.edit.is_none()
            && self.session.doc.editing.is_none()
            && across::spans(&across::homes(&self.session.doc, &self.canvas.tool.selection.ids))
    }

    /// Does something with a selection across pages; any other selection
    /// just as it is.
    pub fn across<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        if !self.wide_now() || !self.go_inside() {
            return f(self);
        }
        let r = f(self);
        self.come_out();
        r
    }

    /// Changes places with the small document (also back).
    fn swap_documents(&mut self) {
        let Some(k) = self.canvas.wide.gathered.as_mut() else { return };
        std::mem::swap(&mut self.session.doc, &mut k.gathered.doc);
        std::mem::swap(&mut self.session.history, &mut k.history);
        std::mem::swap(&mut self.viewport.page, &mut self.canvas.wide.page);
        self.canvas.wide.inside = !self.canvas.wide.inside;
    }

    fn go_inside(&mut self) -> bool {
        // (The view must not follow the small document.)
        self.viewport.user_view = self.viewport.canvas_view(&self.session.doc);
        if self.canvas.wide.gathered.is_none() {
            let Some(gathered) = across::gather(&self.session.doc, self.viewport.page, &self.canvas.tool.selection.ids) else { return false };
            self.canvas.wide.gathered = Some(Kept { gathered, history: History::new(), undone: Undone::default() });
        }
        self.canvas.wide.page = 0;
        self.swap_documents();
        true
    }

    /// Back in the real document: the change is made there.
    fn come_out(&mut self) {
        self.swap_documents();
        let Some(mut kept) = self.canvas.wide.gathered.take() else { return };
        let carried = kept.gathered.carry_over(&mut self.session.doc);
        let mut changed = false;
        let mut ended = false;
        if let Some(mut c) = carried {
            self.leave_deleted(&mut c);
            match c.command.apply(&mut self.session.doc) {
                Ok(undo) => {
                    kept.undone.add(undo);
                    changed = true;
                    for id in &mut self.canvas.tool.selection.ids {
                        if let Some((_, new)) = c.renamed.iter().find(|(old, _)| old == id) {
                            *id = *new;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Not changed: {e}");
                    ended = true;
                }
            }
        }
        let held = (self.canvas.wide.dragging && self.canvas.held.is_some()) || self.right_holding();
        if held && !ended {
            self.canvas.wide.gathered = Some(kept);
            if changed {
                self.session.mark_changed();
                self.update_overlay();
            }
            return;
        }
        self.canvas.wide.dragging = false;
        self.canvas.tool.more.clear();
        if !kept.undone.is_empty() {
            let session = &mut self.session;
            session.history.record_done(kept.undone.take());
            session.history.settle(&mut session.doc);
            changed = true;
        }
        if std::mem::take(&mut self.canvas.wide.dropped) {
            self.settle_wide();
        }
        if changed {
            let homes = across::homes(&self.session.doc, &self.canvas.tool.selection.ids);
            self.canvas.tool.selection.ids = homes.iter().map(|(id, _)| *id).collect();
            if !across::spans(&homes) {
                let ids = std::mem::take(&mut self.canvas.tool.selection.ids);
                self.select_anywhere(ids, None);
            }
            self.changed();
        }
    }

    /// Before canvases are deleted: one of them always stays, and the one
    /// worked in is left first.
    fn leave_deleted(&mut self, c: &mut across::Carried) {
        use document::edit::Command;
        if c.deleted.is_empty() {
            return;
        }
        let pages: Vec<(usize, Id)> = self.session.doc.items().enumerate().filter(|(_, (i, ..))| !i.loose).map(|(n, (i, ..))| (n, i.id)).collect();
        if pages.iter().all(|(_, id)| c.deleted.contains(id)) {
            let stays = self.session.doc.item.id;
            let stays = if c.deleted.contains(&stays) { stays } else { pages[0].1 };
            c.deleted.retain(|id| *id != stays);
            if let Command::Batch(list) = &mut c.command {
                list.retain(|c| !matches!(c, Command::DeleteItem { id } if *id == stays));
            }
            self.toast(&tr!("item-last"));
        }
        if c.deleted.contains(&self.session.doc.item.id) {
            if let Some((next, _)) = pages.iter().find(|(_, id)| !c.deleted.contains(id)) {
                self.session.doc.activate(*next);
                self.arrived_in_item(0);
                self.canvas.nothing = true;
            }
        }
    }

    /// After a drag: each thing goes to the page it lies on now (or among
    /// the loose objects), and canvases make room for each other.
    fn settle_wide(&mut self) {
        use document::edit::Command;
        let ids = self.canvas.tool.selection.ids.clone();
        let session = &mut self.session;
        let primary = session.doc.item.id;
        for id in ids {
            let Some(&(_, home)) = across::homes(&session.doc, &[id]).first() else { continue };
            let item = match home {
                Home::Canvas(i) => i,
                Home::On(f) => f.item,
            };
            if !session.doc.activate(item) {
                continue;
            }
            let doc = &mut session.doc;
            let here = doc.item.id;
            let command = match home {
                Home::Canvas(_) => items::move_item(doc, Length::default(), Length::default()),
                Home::On(f) => match document::pages::move_to_page(doc, f.page, &[id]) {
                    Some((c, _)) => Some(Command::InItem { item: here, command: Box::new(c) }),
                    None => items::rehome(doc, f.page, &[id]).map(|(c, ..)| c),
                },
            };
            if let Some(back) = doc.item_index(primary) {
                doc.activate(back);
            }
            if let Some(c) = command {
                if let Err(e) = session.history.execute_joined(&mut session.doc, c) {
                    eprintln!("Not moved to its page: {e}");
                }
            }
        }
    }

    /// Selects these objects and canvases, wherever they are. `page`: when
    /// there are none, the page itself.
    pub fn select_anywhere(&mut self, ids: Vec<Id>, page: Option<Found>) {
        let homes = across::homes(&self.session.doc, &ids);
        self.canvas.wide.on = false;
        self.canvas.item_selected = false;
        let view = self.viewport.canvas_view(&self.session.doc);
        let at = match (homes.first(), page) {
            (Some((_, Home::Canvas(item))), _) => Found { item: *item, page: 0 },
            (Some((_, Home::On(at))), _) => *at,
            (None, Some(at)) => at,
            (None, None) => {
                self.canvas.tool.clear();
                return;
            }
        };
        let wide = across::spans(&homes) && homes.len() > 1;
        // The page worked in stays when it has part in it.
        let here = Found { item: self.session.doc.place, page: self.viewport.page };
        let has_part = homes.iter().any(|(_, h)| matches!(h, Home::On(f) if *f == here) || *h == Home::Canvas(here.item));
        let at = if wide && has_part { here } else { at };
        if !self.enter_item(at.item) {
            return;
        }
        self.viewport.set_page(&self.session.doc, at.page);
        self.viewport.user_view = view;
        self.canvas.tool.clear();
        self.canvas.nothing = false;
        if let ([(_, Home::Canvas(_))], false) = (&homes[..], wide) {
            self.canvas.item_selected = true;
            return;
        }
        self.canvas.tool.selection.ids = homes.iter().map(|(id, _)| *id).collect();
        self.canvas.wide.on = wide;
    }

    /// A press with the Select tool: Shift adds or takes away anything on
    /// any page; a selection across pages is moved, turned or resized as
    /// one. False: an ordinary press. `item`: the canvas itself was selected.
    pub fn wide_press(&mut self, wx: f64, wy: f64, count: u32, item: bool) -> bool {
        let usable = self.canvas.draw.is_none() && self.canvas.adjust.is_none() && self.typing.edit.is_none() && self.session.doc.editing.is_none();
        if !usable || self.canvas.tool.selection.scope.is_some() {
            return false;
        }
        let (Some(at), Some(view)) = (self.page_point(wx, wy), self.viewport.canvas_view(&self.session.doc)) else { return false };
        let (x, y) = view.to_page(wx, wy);
        let tol = self.tolerance();
        let hit = across::object_at(&self.session.doc, x, y, tol);
        let wide = self.wide_now();
        if self.canvas.shift && !self.canvas.ctrl {
            let mut ids = if item { vec![self.session.doc.item.id] } else { self.canvas.tool.selection.ids.clone() };
            if ids.is_empty() {
                return false;
            }
            let Some((found, id)) = hit else {
                // Empty space: a box that adds.
                self.canvas.tool.press_empty(at);
                self.canvas.held = Some(Held::Select);
                self.canvas.wide.before = ids;
                return true;
            };
            let here = Found { item: self.session.doc.place, page: self.viewport.page };
            if !wide && !item && found == here {
                return false;
            }
            self.toggle_anywhere(&mut ids, id);
            self.select_anywhere(ids.clone(), None);
            if ids.contains(&id) && self.wide_now() {
                if let Some(at) = self.page_point(wx, wy) {
                    self.wide_drag_from(at);
                }
            }
            self.update_overlay();
            return true;
        }
        if !wide {
            self.canvas.wide.on = false;
            return false;
        }
        let px = self.px_to_pt(1.0);
        let on_page = items::page_at(&self.session.doc, x, y).and_then(|f| self.session.doc.items().nth(f.item).map(|(i, ..)| i.id));
        let chosen = |id: Id| self.canvas.tool.selection.ids.contains(&id);
        let canvas = |f: Found| self.session.doc.items().nth(f.item).is_some_and(|(i, ..)| !i.loose && chosen(i.id));
        let (mine, other) = match hit {
            Some((found, id)) => (chosen(id) || canvas(found), !chosen(id) && !canvas(found)),
            None => (on_page.is_some_and(chosen), false),
        };
        if count == 1 {
            let (handle, turn, inside) = self.across(|app| {
                let (doc, tool) = (&app.session.doc, &app.canvas.tool);
                let inside = tool.selection_bounds(doc).is_some_and(|(b, _)| at.0 >= b.left.to_pt() && at.0 <= b.right.to_pt() && at.1 >= b.top.to_pt() && at.1 <= b.bottom.to_pt());
                (tool.handle_at(doc, at, tol * 1.5).is_some(), tool.rotate_zone_at(doc, at, px).is_some(), inside)
            });
            if handle || (turn && !other) {
                self.line_up_with_all();
                self.canvas.held = Some(Held::Select);
                self.canvas.wide.dragging = true;
                self.across(|app| {
                    if !app.canvas.tool.press_rotate(&app.session.doc, 0, at, px) {
                        app.canvas.tool.press(&app.session.doc, 0, at, tol, false, false);
                    }
                });
                self.update_overlay();
                return true;
            }
            if !other && self.across(|app| app.gap_press(at)) {
                self.canvas.wide.dragging = true;
                return true;
            }
            if mine || (inside && !other) {
                self.wide_drag_from(at);
                self.update_overlay();
                return true;
            }
        }
        // Something else: only that.
        self.canvas.wide.on = false;
        self.canvas.tool.clear();
        false
    }

    /// Adds to, or takes out of, a selection: an object, or a canvas itself.
    fn toggle_anywhere(&self, ids: &mut Vec<Id>, id: Id) {
        match ids.iter().position(|i| *i == id) {
            Some(i) => {
                ids.remove(i);
            }
            None => ids.push(id),
        }
    }

    /// Shift+click on a canvas's name: the canvas joins what is selected.
    pub fn shift_canvas(&mut self, index: usize, item: bool) -> bool {
        let Some(id) = self.session.doc.items().nth(index).map(|(i, ..)| i.id) else { return false };
        let mut ids = if item { vec![self.session.doc.item.id] } else { self.canvas.tool.selection.ids.clone() };
        if !self.canvas.shift || ids.is_empty() || self.canvas.tool.selection.scope.is_some() {
            return false;
        }
        self.toggle_anywhere(&mut ids, id);
        self.select_anywhere(ids, None);
        self.update_overlay();
        true
    }

    /// A press on the name of a canvas that is one of several things
    /// selected: a drag moves them all.
    pub fn wide_name_press(&mut self, index: usize, wx: f64, wy: f64) -> bool {
        let Some(id) = self.session.doc.items().nth(index).map(|(i, ..)| i.id) else { return false };
        if !self.wide_now() || !self.canvas.tool.selection.ids.contains(&id) {
            return false;
        }
        let Some(at) = self.page_point(wx, wy) else { return false };
        self.wide_drag_from(at);
        true
    }

    fn wide_drag_from(&mut self, at: (f64, f64)) {
        self.line_up_with_all();
        self.canvas.tool.step = self.session.doc.unit().step();
        self.canvas.tool.press_selection(at);
        self.canvas.held = Some(Held::Select);
        self.canvas.wide.dragging = true;
    }

    /// What the drag lines up with: everything in view.
    fn line_up_with_all(&mut self) {
        let doc = &self.session.doc;
        let (Some(view), Some(&origin)) = (self.viewport.canvas_view(doc), document::pages::canvas_positions(doc).get(self.viewport.page)) else { return };
        let seen = editor::hit::Bounds::from_corners(view.to_page(0.0, 0.0), view.to_page(self.viewport.width, self.viewport.height));
        self.canvas.tool.more = across::others(doc, &self.canvas.tool.selection.ids, &seen, origin);
    }

    /// Esc with a selection across pages: a drag is taken back, else
    /// nothing is selected any more. False: not such a selection.
    pub fn wide_escape(&mut self) -> bool {
        if let Some(mut kept) = self.canvas.wide.gathered.take() {
            // (Only the tool has to forget the drag; the real things go back.)
            self.canvas.tool.escape(&mut kept.gathered.doc);
            self.canvas.gap = None;
            self.canvas.held = None;
            self.canvas.wide.dragging = false;
            self.canvas.wide.dropped = false;
            self.canvas.tool.more.clear();
            if let Err(e) = kept.undone.take().apply(&mut self.session.doc) {
                eprintln!("Could not go back: {e}");
            }
            self.changed();
            return true;
        }
        if !self.wide_now() {
            return false;
        }
        self.canvas.held = None;
        self.canvas.wide.dragging = false;
        self.canvas.wide.on = false;
        self.canvas.tool.clear();
        self.canvas.nothing = true;
        self.update_overlay();
        true
    }

    /// While a selection box is dragged: what it selects, on every page.
    pub fn box_on_canvas(&mut self) {
        if self.canvas.wide.inside {
            return;
        }
        self.canvas.boxed = None;
        let doc = &self.session.doc;
        let tool = &self.canvas.tool;
        let Some((from, to)) = tool.selection_box().filter(|_| tool.selection.scope.is_none() && doc.editing.is_none()) else { return };
        let Some(&(x, y)) = document::pages::canvas_positions(doc).get(self.viewport.page) else { return };
        let on_canvas = |p: (f64, f64)| (Length::from_pt(p.0) + x, Length::from_pt(p.1) + y);
        let boxed = editor::area::in_box(doc, &editor::hit::Bounds::from_corners(on_canvas(from), on_canvas(to)));
        let here = Found { item: doc.place, page: self.viewport.page };
        let plain = self.canvas.wide.before.is_empty() && boxed.canvases.is_empty() && matches!(&boxed.objects[..], [(at, _)] if *at == here);
        // (Those on this page alone the tool has selected already.)
        if !plain {
            self.canvas.tool.selection.ids.clear();
        }
        self.canvas.boxed = Some(boxed);
    }

    /// The mouse over a selection across pages, nothing held: the pointer's
    /// shape, and a box round what a click would select.
    pub fn wide_hover(&mut self, wx: f64, wy: f64) -> bool {
        if !self.wide_now() || self.canvas.draw.is_some() || self.ruler_at(wx, wy).is_some() {
            return false;
        }
        let (Some(at), Some(view)) = (self.page_point(wx, wy), self.viewport.canvas_view(&self.session.doc)) else { return false };
        let (x, y) = view.to_page(wx, wy);
        let (tol, px) = (self.tolerance(), self.px_to_pt(1.0));
        let (handle, turn) = self.across(|app| {
            let (doc, tool) = (&app.session.doc, &app.canvas.tool);
            let handle = tool.handle_at(doc, at, tol * 1.5).map(|h| tool.handle_cursor(doc, h));
            let turn = if handle.is_none() { tool.rotate_zone_at(doc, at, px).and_then(|h| app.rotate_cursor(h)) } else { None };
            (handle, turn)
        });
        match (turn, self.window()) {
            (Some(c), Some(w)) => w.set_cursor(c.into()),
            _ => self.set_cursor(handle.and_then(|h| h.parse().ok()).unwrap_or_default()),
        }
        let doc = &self.session.doc;
        let under = across::object_at(doc, x, y, tol).filter(|(f, id)| {
            let ids = &self.canvas.tool.selection.ids;
            !ids.contains(id) && !doc.items().nth(f.item).is_some_and(|(i, ..)| ids.contains(&i.id))
        });
        let what = under.map(|(at, id)| editor::area::Boxed { objects: vec![(at, vec![id])], ..Default::default() });
        self.canvas.hovered = None;
        self.canvas.hover_elsewhere = what.and_then(|w| editor::area::shown(doc, &w).first().copied());
        self.update_overlay();
        true
    }

    /// The selection box was let go.
    pub fn select_boxed(&mut self, boxed: editor::area::Boxed) {
        let mut ids = std::mem::take(&mut self.canvas.wide.before);
        for id in boxed.ids() {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if !ids.is_empty() || boxed.page.is_some() {
            self.select_anywhere(ids, boxed.page);
        }
    }

    /// A blue box round each thing of a selection across pages (points of
    /// the page worked in).
    pub fn wide_boxes(&self) -> Vec<editor::hit::Bounds> {
        let doc = &self.session.doc;
        let Some(&(x, y)) = document::pages::canvas_positions(doc).get(self.viewport.page) else { return Vec::new() };
        let all = editor::area::Boxed::default().with(doc, &self.canvas.tool.selection.ids);
        let here = |b: editor::hit::Bounds| editor::hit::Bounds { left: b.left - x, right: b.right - x, top: b.top - y, bottom: b.bottom - y };
        editor::area::shown(doc, &all).into_iter().map(here).collect()
    }

    /// For the next picture: the right panel shows the whole selection.
    pub fn prepare_wide_panel(&mut self) {
        self.canvas.wide.panel.take();
        self.canvas.wide.numbers = None;
        if !self.wide_now() {
            return;
        }
        let mut out = Widgets::default();
        let numbers = self.across(|app| {
            app.right_widgets(&mut out);
            app.font_list_widgets(&mut out);
            app.canvas.tool.selection_bounds(&app.session.doc)
        });
        self.canvas.wide.numbers = numbers;
        self.canvas.wide.panel.replace(Some(out));
    }

    /// Does this event belong to the right panel (and its lists)?
    pub fn is_for_right_panel(&self, event: &WindowEvent) -> bool {
        let p = self.mouse;
        let menu = self.menu_open() && self.canvas.wide.menu;
        let list = self.font_list_open() || menu;
        let free = self.canvas.held.is_none() && !self.message_open() && !self.main_menu_open();
        free && match event {
            WindowEvent::PointerMoved { .. } => list || self.right_holding() || self.on_right_panel(p),
            WindowEvent::PointerButton { .. } => list || self.right_holding() || self.picker_open() || (self.on_right_panel(p) && !self.menu_open()),
            WindowEvent::MouseWheel { .. } => self.on_font_list(p) || self.on_right_panel(p),
            WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed && (list || self.right_typing()),
            _ => false,
        }
    }

    /// After such an event: a menu that opened belongs to the panel.
    pub fn note_wide_menu(&mut self) {
        self.canvas.wide.menu = self.menu_open();
    }

    /// The canvases and the objects of the selection, apart.
    pub fn split_selection(&self) -> (Vec<Id>, Vec<Id>) {
        self.canvas.tool.selection.ids.iter().partition(|id| self.session.doc.items().any(|(i, ..)| !i.loose && i.id == **id))
    }
}
