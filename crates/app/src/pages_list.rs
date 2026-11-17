//! The page list in the left panel: a small picture of every page with its
//! number, one page per row (also with facing pages), and under each page a
//! drop-down with its objects (layers: the top-most first, groups and frames
//! opening up). Click a page to go there, right-click for the page actions,
//! drag a page up or down to move it; click a layer to select it,
//! double-click to rename it. It only shows and reports; the window makes
//! the changes.

use document::model::{Document, Id, Page};
use editor::layers::{self, Drop, LayerRow};
use std::collections::{HashMap, HashSet};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use render::{Overlay, Renderer, View};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The largest page picture, in window pixels.
const THUMB_MAX_W: f64 = 90.0;
const THUMB_MAX_H: f64 = 110.0;
/// The mouse must move this far (window pixels) before a press becomes a drag.
const DRAG_START_PX: f64 = 8.0;

/// Something the user did in the page list.
pub enum PageEvent {
    /// Make this page the current one (counting from 0), without moving the
    /// window's view if it already is (right-click).
    Select(usize),
    /// Go to this page and fit it in the window (like Ctrl+0), also when it
    /// is already the current one (a click).
    Show(usize),
    /// Move the page at `from` to the place `to`.
    Move { from: usize, to: usize },
    /// A layer was clicked: select that object (Shift: add or remove).
    SelectObject { page: usize, id: Id, shift: bool },
    /// Layers were dragged somewhere else in the list.
    MoveLayers { ids: Vec<Id>, drop: Drop },
    /// A layer was renamed (empty: back to its type name).
    Rename { id: Id, name: String },
    /// The mouse is over a layer (its object gets the blue hover box), or left it.
    HoverObject(Option<Id>),
    /// Something only the list shows changed (a drop-down opened or closed):
    /// show the list again.
    Refresh,
}

/// One page in the list.
struct Thumb {
    id: Id,
    /// The page as last drawn (drawn again only when it changed).
    drawn: Option<(Page, f64)>,
    button: gtk::Button,
    /// The whole row (picture and number), for finding the page under the mouse.
    row: gtk::Box,
    picture: gtk::Picture,
    menu: gtk::PopoverMenu,
    /// The ▸ / ▾ button that opens the page's layers.
    toggle: gtk::Button,
    /// The page's layers (empty and hidden while closed).
    layers: gtk::Box,
}

pub struct PageList {
    /// The scrolled list (what the left panel shows); `root` is inside it.
    pub scroller: gtk::ScrolledWindow,
    root: gtk::Box,
    thumbs: RefCell<Vec<Thumb>>,
    /// What the list was built for: page IDs and the picture scale.
    built_for: RefCell<Option<(Vec<Id>, u64)>>,
    renderer: RefCell<Renderer>,
    on_event: Rc<dyn Fn(PageEvent)>,
    /// A page being dragged: which page, and the gap it would land in
    /// (0 = before the first page, n = after the last).
    dragging: Cell<Option<(usize, usize)>>,
    /// The spaces between the pages (one more than pages), each with a line
    /// that turns blue where a dragged page would land.
    gaps: RefCell<Vec<gtk::Box>>,
    /// While dragging a page: the mouse's height in the visible part of the
    /// list (for scrolling the list when it is near the top or bottom).
    pointer_view_y: Cell<f64>,
    edge_scrolling: Cell<bool>,
    /// The page that was current last time (the list scrolls to a new one).
    shown_current: Cell<Option<usize>>,
    /// A page was just moved to this place: center it in the list (not just
    /// show it) once the list shows it there.
    center_target: Cell<Option<usize>>,
    /// Counts the glides: an older glide stops when a newer one starts.
    glide_number: Rc<Cell<u64>>,
    /// The page whose layers are open (only one at a time), and the groups
    /// and frames opened in it. Not saved in the document.
    open_pages: Rc<RefCell<HashSet<Id>>>,
    open_groups: Rc<RefCell<HashSet<Id>>>,
    /// The selection last time (a new selection opens its page and groups).
    last_selection: Rc<RefCell<Vec<Id>>>,
    /// Layers being dragged, and where they would land now.
    layer_drag: RefCell<Option<(Vec<Id>, Option<Drop>)>>,
    /// The page picture marked as the drop place (blue frame), if any.
    drop_marked: RefCell<Option<gtk::Widget>>,
    /// Drawn over the list while dragging layers: a straight blue line
    /// (between rows, indented to the level it drops to) or a blue box
    /// (into a group or frame). They sit on `overlay`, above the list.
    overlay: gtk::Overlay,
    drop_line: gtk::Box,
    drop_box: gtk::Box,
    /// Holding dragged layers over a closed page's picture opens its layers
    /// after a moment: which page, and the timer.
    spring: RefCell<Option<(Id, glib::SourceId)>>,
    /// This list itself (for timers).
    me: RefCell<std::rc::Weak<PageList>>,
    /// Per open page: the layer rows shown (without the selection marks) and
    /// their widgets. Rebuilt when the rows change; a new selection only
    /// recolors them (a rebuild between the two clicks of a double-click
    /// would lose the double-click).
    layers_shown: RefCell<HashMap<Id, ShownLayers>>,
    /// The current page last time (going to another page closes the others' layers).
    layers_current: Cell<Option<usize>>,
    /// A layer being renamed: its object and the text field. Applied before
    /// the rows are rebuilt (a click elsewhere must not lose the new name).
    renaming: Rc<RefCell<Option<(Id, gtk::Entry)>>>,
    /// Build the layer rows again even if they look the same (after renaming).
    force_layers: Rc<Cell<bool>>,
}

/// One open page's layers as shown: the rows (without selection marks) and
/// each row's widget.
type ShownLayers = (Vec<LayerRow>, Vec<(Id, gtk::Box)>);

/// How far each level of the layers list is indented, in window pixels.
const LAYER_INDENT_PX: i32 = 12;
/// How far each level of the blue drop line is indented (more than the rows,
/// so a line inside a group or frame is clearly shorter).
const DROP_INDENT_PX: f64 = 18.0;
/// Below the last row of a page's layers, this strip (window pixels) still
/// counts as the place right below it (to drop out of a group at the end).
const BELOW_LAST_PX: f64 = 20.0;
/// Holding dragged layers over a closed page this long opens its layers (ms).
const SPRING_MS: u64 = 500;

/// Where to draw the drop mark, in the list's own positions.
enum Mark {
    /// A line from (x, y) to the right edge.
    Line { x: f64, y: f64 },
    /// A box around a group or frame row.
    Box { x: f64, y: f64, h: f64 },
    /// A page picture (dropping onto the page).
    Page(gtk::Widget),
}

/// Holding a page this close to the top or bottom of the list (window
/// pixels) scrolls the list: slowly at the start of the zone, faster deeper
/// in it (on a curve), fastest at the edge and beyond (pixels per second).
const EDGE_ZONE_PX: f64 = 56.0;
const EDGE_SPEED_MIN: f64 = 60.0;
const EDGE_SPEED_MAX: f64 = 1400.0;

/// The space between two pages in the list, in window pixels.
const GAP_PX: i32 = 10;
/// How long the list takes to glide to a page (microseconds).
const GLIDE_MICROS: f64 = 300_000.0;

/// The right-click menu (the same actions as the Page menu).
fn page_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(Some("Add page after"), Some("app.page-add"));
    menu.append(Some("Duplicate page"), Some("app.page-duplicate"));
    menu.append(Some("Delete page"), Some("app.page-delete"));
    menu
}

impl PageList {
    pub fn new(on_event: Rc<dyn Fn(PageEvent)>) -> Rc<PageList> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // Only as tall as the pages need, from the top: extra height in the
        // panel must not stretch the pages or the spaces between them.
        root.set_valign(gtk::Align::Start);
        root.set_vexpand(false);
        root.set_margin_top(6);
        root.set_margin_bottom(6);
        install_css();
        // The pages, then an empty filler that takes any extra height, so the
        // pages and the spaces between them never stretch.
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&root);
        let filler = gtk::Box::new(gtk::Orientation::Vertical, 0);
        filler.set_vexpand(true);
        column.append(&filler);
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&column));
        let drop_line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        drop_line.add_css_class("drop-line");
        let drop_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        drop_box.add_css_class("drop-box");
        for mark in [&drop_line, &drop_box] {
            mark.set_halign(gtk::Align::Start);
            mark.set_valign(gtk::Align::Start);
            mark.set_can_target(false); // never in the way of the mouse
            mark.set_visible(false);
            overlay.add_overlay(mark);
        }
        let scroller = gtk::ScrolledWindow::builder()
            .child(&overlay)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let list = Rc::new(PageList {
            scroller,
            root,
            thumbs: RefCell::new(Vec::new()),
            built_for: RefCell::new(None),
            renderer: RefCell::new(Renderer::new()),
            on_event,
            dragging: Cell::new(None),
            gaps: RefCell::new(Vec::new()),
            pointer_view_y: Cell::new(0.0),
            edge_scrolling: Cell::new(false),
            shown_current: Cell::new(None),
            center_target: Cell::new(None),
            glide_number: Rc::new(Cell::new(0)),
            open_pages: Rc::new(RefCell::new(HashSet::new())),
            open_groups: Rc::new(RefCell::new(HashSet::new())),
            last_selection: Rc::new(RefCell::new(Vec::new())),
            layer_drag: RefCell::new(None),
            drop_marked: RefCell::new(None),
            overlay,
            drop_line,
            drop_box,
            spring: RefCell::new(None),
            me: RefCell::new(std::rc::Weak::new()),
            layers_shown: RefCell::new(HashMap::new()),
            layers_current: Cell::new(None),
            renaming: Rc::new(RefCell::new(None)),
            force_layers: Rc::new(Cell::new(false)),
        });
        *list.me.borrow_mut() = Rc::downgrade(&list);
        list.watch_drags();
        list
    }

    /// A rename in progress is applied and its field closed (a click
    /// anywhere else). Returns true if one was in progress.
    pub fn finish_rename(&self) -> bool {
        let Some((id, entry)) = self.renaming.borrow_mut().take() else {
            return false;
        };
        self.force_layers.set(true);
        (self.on_event)(PageEvent::Rename { id, name: entry.text().to_string() });
        true
    }

    /// Does this widget belong to the list (for example a focused page)?
    pub fn contains(&self, widget: &gtk::Widget) -> bool {
        widget.is_ancestor(&self.scroller)
    }

    /// Dragging a page up or down the list moves it in between two pages.
    /// The drag belongs to the scrolled frame (which stays put), so its
    /// positions are in the visible part of the list and do not shift while
    /// the list scrolls.
    /// This is our own simple drag inside the list, not the desktop's
    /// drag-and-drop (which flooded the terminal with GTK warnings on KDE
    /// Wayland). A blue line in the space between two pages shows where it
    /// will land.
    fn watch_drags(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        drag.set_button(1);
        // Seen before the page buttons, so a drag can take over from a click.
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let start_y = Rc::new(Cell::new(0.0));
        {
            let (list, start_y) = (Rc::downgrade(self), start_y.clone());
            drag.connect_drag_begin(move |_, _, y| {
                start_y.set(y);
                if let Some(list) = list.upgrade() {
                    list.dragging.set(None);
                    list.layer_drag.replace(None);
                }
            });
        }
        {
            let (list, start_y) = (Rc::downgrade(self), start_y.clone());
            drag.connect_drag_update(move |gesture, dx, dy| {
                let Some(list) = list.upgrade() else { return };
                let y = start_y.get();
                let started = list.dragging.get().is_some() || list.layer_drag.borrow().is_some();
                if !started {
                    if dx.hypot(dy) < DRAG_START_PX {
                        return;
                    }
                    if let Some(from) = list.page_exactly_at(y) {
                        // A page's own row: move the page.
                        list.dragging.set(Some((from, from)));
                    } else if let Some((id, _, _)) = list.layer_at(y) {
                        // A layer: move it, or all selected layers if it is selected.
                        let selection = list.last_selection.borrow().clone();
                        let ids = if selection.contains(&id) { selection } else { vec![id] };
                        list.layer_drag.replace(Some((ids, None)));
                    } else {
                        return;
                    }
                    // From now on it is a drag, not a click.
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                }
                list.pointer_view_y.set(y + dy);
                list.update_drag(y + dy);
                list.edge_scroll(&list.scroller.clone());
            });
        }
        {
            let list = Rc::downgrade(self);
            drag.connect_drag_end(move |_, _, _| {
                let Some(list) = list.upgrade() else { return };
                list.mark_gap(None);
                list.mark_drop(None);
                list.cancel_spring();
                if let Some((ids, Some(drop))) = list.layer_drag.take() {
                    (list.on_event)(PageEvent::MoveLayers { ids, drop });
                }
                if let Some((from, gap)) = list.dragging.take() {
                    // Taking the page out first moves the later gaps up by one.
                    let to = if gap > from { gap - 1 } else { gap };
                    if to != from {
                        list.center_target.set(Some(to));
                        (list.on_event)(PageEvent::Move { from, to });
                    }
                }
            });
        }
        self.scroller.add_controller(drag);

        // A click in the list outside the rename field closes the field
        // (keeping the typed name), even where the click takes no focus.
        let outside = gtk::GestureClick::new();
        outside.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let list = Rc::downgrade(self);
            outside.connect_pressed(move |gesture, _, x, y| {
                let Some(list) = list.upgrade() else { return };
                let entry = list.renaming.borrow().as_ref().map(|(_, e)| e.clone());
                let Some(entry) = entry else { return };
                let on_entry = gesture
                    .widget()
                    .and_then(|w| w.pick(x, y, gtk::PickFlags::DEFAULT))
                    .is_some_and(|w| w == entry.clone().upcast::<gtk::Widget>() || w.is_ancestor(&entry));
                if !on_entry {
                    list.finish_rename();
                }
            });
        }
        self.scroller.add_controller(outside);

    }

    /// Bring page `index` into view, gliding there (no jumps): right after
    /// it was moved, center it (as far as the list allows: near the first
    /// or last page it goes as far as it can); otherwise scroll just enough
    /// to show it (not at all if it is in view). `kept`: the scroll place
    /// before the list was rebuilt, put back first. Waits until the rows
    /// have their places on screen.
    fn reveal(&self, index: usize, kept: Option<f64>) {
        let center = self.center_target.get() == Some(index);
        if center {
            self.center_target.set(None);
        }
        let Some(row) = self.thumbs.borrow().get(index).map(|t| t.row.clone()) else {
            return;
        };
        let root = self.root.clone();
        let number = self.glide_number.get() + 1;
        self.glide_number.set(number);
        let numbers = self.glide_number.clone();
        // (start value, target value, start time in microseconds) once known.
        let glide: Cell<Option<(f64, f64, i64)>> = Cell::new(None);
        self.scroller.add_tick_callback(move |scroller, clock| {
            if numbers.get() != number {
                return glib::ControlFlow::Break; // a newer glide took over
            }
            let adj = scroller.vadjustment();
            let now = clock.frame_time();
            if glide.get().is_none() {
                let Some(b) = row.compute_bounds(&root) else { return glib::ControlFlow::Break };
                if b.height() <= 0.0 {
                    return glib::ControlFlow::Continue; // not laid out yet
                }
                if let Some(value) = kept {
                    adj.set_value(value);
                }
                let (top, bottom) = (b.y() as f64 - 8.0, (b.y() + b.height()) as f64 + 8.0);
                let target = if center {
                    (top + bottom) / 2.0 - adj.page_size() / 2.0
                } else if top < adj.value() {
                    top
                } else if bottom > adj.value() + adj.page_size() {
                    bottom - adj.page_size()
                } else {
                    adj.value()
                };
                // Never past the ends: the list always starts at the top.
                let target = target.clamp(adj.lower(), (adj.upper() - adj.page_size()).max(adj.lower()));
                if (target - adj.value()).abs() < 0.5 {
                    return glib::ControlFlow::Break;
                }
                glide.set(Some((adj.value(), target, now)));
            }
            let Some((from, to, start)) = glide.get() else { return glib::ControlFlow::Break };
            let t = ((now - start) as f64 / GLIDE_MICROS).clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - t).powi(3); // fast at first, gentle at the end
            adj.set_value(from + (to - from) * eased);
            if t >= 1.0 {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    /// The scrolled area around the list.
    fn scroller(&self) -> Option<gtk::ScrolledWindow> {
        Some(self.scroller.clone())
    }

    /// How fast to scroll the list for the mouse at height `view_y` in its
    /// visible part (pixels per second; up is negative).
    fn edge_speed(&self, scroller: &gtk::ScrolledWindow, view_y: f64) -> f64 {
        let height = scroller.height() as f64;
        let depth = if view_y < EDGE_ZONE_PX {
            -(EDGE_ZONE_PX - view_y)
        } else if view_y > height - EDGE_ZONE_PX {
            view_y - (height - EDGE_ZONE_PX)
        } else {
            0.0
        };
        if depth == 0.0 {
            return 0.0;
        }
        let t = (depth.abs() / EDGE_ZONE_PX).min(1.0);
        depth.signum() * (EDGE_SPEED_MIN + (EDGE_SPEED_MAX - EDGE_SPEED_MIN) * t * t)
    }

    /// While a page is held near the top or bottom: scroll the list, and keep
    /// the blue line under the mouse.
    fn edge_scroll(self: &Rc<Self>, scroller: &gtk::ScrolledWindow) {
        if self.edge_speed(scroller, self.pointer_view_y.get()) == 0.0 || self.edge_scrolling.replace(true) {
            return;
        }
        let (list, scroller_ref) = (Rc::downgrade(self), scroller.clone());
        let last = Cell::new(None::<i64>);
        scroller.add_tick_callback(move |_, clock| {
            let now = clock.frame_time(); // microseconds
            let Some(list) = list.upgrade() else { return glib::ControlFlow::Break };
            if list.dragging.get().is_none() && list.layer_drag.borrow().is_none() {
                list.edge_scrolling.set(false);
                return glib::ControlFlow::Break;
            }
            let view_y = list.pointer_view_y.get();
            let speed = list.edge_speed(&scroller_ref, view_y);
            if speed == 0.0 {
                list.edge_scrolling.set(false);
                return glib::ControlFlow::Break;
            }
            let dt = last.replace(Some(now)).map_or(0.0, |t| ((now - t) as f64 / 1e6).min(0.05));
            let adj = scroller_ref.vadjustment();
            adj.set_value(adj.value() + speed * dt);
            list.update_drag(view_y);
            glib::ControlFlow::Continue
        });
    }

    /// While dragging, the mouse is at height `view_y`: show where the page
    /// or the layers would land.
    fn update_drag(&self, view_y: f64) {
        if let Some((from, _)) = self.dragging.get() {
            let gap = self.gap_at(view_y);
            self.dragging.set(Some((from, gap)));
            self.mark_gap(Some((from, gap)));
            return;
        }
        let ids = match self.layer_drag.borrow().as_ref() {
            Some((ids, _)) => ids.clone(),
            None => return,
        };
        let target = self.drop_at(view_y, &ids);
        // Held over a closed page's picture: open its layers in a moment.
        match &target {
            Some((Drop::OntoPage(page), _)) if !self.open_pages.borrow().contains(page) => self.spring_open(*page),
            _ => self.cancel_spring(),
        }
        let (drop, mark) = match target {
            Some((d, m)) => (Some(d), Some(m)),
            None => (None, None),
        };
        self.mark_drop(mark);
        self.layer_drag.replace(Some((ids, drop)));
    }

    /// Open a page's layers after the dragged layers were held over it for
    /// a moment (so they can be dropped at an exact place there).
    fn spring_open(&self, page: Id) {
        if self.spring.borrow().as_ref().is_some_and(|(p, _)| *p == page) {
            return;
        }
        self.cancel_spring();
        let me = self.me.borrow().clone();
        let timer = glib::timeout_add_local_once(std::time::Duration::from_millis(SPRING_MS), move || {
            let Some(list) = me.upgrade() else { return };
            list.spring.replace(None);
            if list.layer_drag.borrow().is_none() {
                return;
            }
            list.open_pages.borrow_mut().insert(page);
            (list.on_event)(PageEvent::Refresh);
            // Once the opened rows have their places, show the drop place again.
            let me = Rc::downgrade(&list);
            glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                if let Some(list) = me.upgrade() {
                    list.update_drag(list.pointer_view_y.get());
                }
            });
        });
        self.spring.replace(Some((page, timer)));
    }

    fn cancel_spring(&self) {
        if let Some((_, timer)) = self.spring.borrow_mut().take() {
            timer.remove();
        }
    }

    /// The layer row at height `view_y`: its object, the row as shown, and
    /// its widget.
    fn layer_at(&self, view_y: f64) -> Option<(Id, LayerRow, gtk::Box)> {
        let shown = self.layers_shown.borrow();
        for (rows, lines) in shown.values() {
            for (row, (id, line)) in rows.iter().zip(lines) {
                let Some(b) = line.compute_bounds(&self.scroller) else { continue };
                if view_y >= b.y() as f64 && view_y < (b.y() + b.height()) as f64 {
                    return Some((*id, row.clone(), line.clone()));
                }
            }
        }
        None
    }

    /// Where dragged layers would land with the mouse at height `view_y`,
    /// and the mark to show. Figma's rule: the middle half of a group or
    /// frame row = into it (a box); otherwise a line between two rows (above
    /// a row in its top part, below it in its bottom half). Below the last
    /// object in a group the line stays inside the group; dragging further
    /// down, into the top of the next row (or the strip below a page's last
    /// row), steps out one level at a time (the line gets longer). Right
    /// below an open group's row = into it, in front. A page picture = onto
    /// that page, in front. None over a dragged layer itself or empty space.
    fn drop_at(&self, view_y: f64, ids: &[Id]) -> Option<(Drop, Mark)> {
        let shown = self.layers_shown.borrow();
        for (rows, lines) in shown.values() {
            let n = rows.len();
            for (k, (row, (id, line))) in rows.iter().zip(lines).enumerate() {
                let Some(b) = line.compute_bounds(&self.scroller) else { continue };
                let (top, height) = (b.y() as f64, (b.height() as f64).max(1.0));
                // The strip below the last row counts as the top of a row below it.
                if k + 1 == n && view_y >= top + height && view_y < top + height + BELOW_LAST_PX {
                    let t = (view_y - top - height) / BELOW_LAST_PX;
                    return self.gap_drop(rows, lines, n, Some(t), ids);
                }
                if view_y < top || view_y >= top + height {
                    continue;
                }
                let f = (view_y - top) / height;
                if row.holder && (0.25..=0.75).contains(&f) {
                    if ids.contains(id) {
                        return None;
                    }
                    let o = line.compute_bounds(&self.overlay)?;
                    let mark = Mark::Box { x: o.x() as f64, y: o.y() as f64, h: o.height() as f64 };
                    return Some((Drop::Into(*id), mark));
                }
                if f >= 0.5 {
                    // The bottom half: right below this row, at its own level.
                    return self.gap_drop(rows, lines, k + 1, None, ids);
                }
                // The top part: right above this row; how far into it picks
                // how many levels out from the row above.
                let top_part = if row.holder { 0.25 } else { 0.5 };
                return self.gap_drop(rows, lines, k, Some(f / top_part), ids);
            }
        }
        let index = self.page_exactly_at(view_y)?;
        let thumbs = self.thumbs.borrow();
        let thumb = &thumbs[index];
        Some((Drop::OntoPage(thumb.id), Mark::Page(thumb.button.clone().upcast())))
    }

    /// The drop place for the line between row `gap - 1` and row `gap` of a
    /// page's layers (0 = above the first row, len = below the last).
    /// `out`: None = at the level of the row above (inside its group);
    /// Some(t), t from 0 to 1 = coming down into the row below: stepping out
    /// of the groups the row above is in, one level at a time as t grows, to
    /// the level of the row below (or the page) at the end.
    fn gap_drop(&self, rows: &[LayerRow], lines: &[(Id, gtk::Box)], gap: usize, out: Option<f64>, ids: &[Id]) -> Option<(Drop, Mark)> {
        let n = rows.len();
        if n == 0 {
            return None;
        }
        let above = gap.checked_sub(1).map(|i| &rows[i]);
        let below = rows.get(gap);
        let (drop, depth) = match (above, below) {
            (Some(a), _) if a.open => (Drop::Into(a.id), a.depth + 1),
            (Some(a), b) => {
                let deepest = a.depth;
                let shallowest = b.map_or(0, |b| b.depth).min(deepest);
                let d = match out {
                    None => deepest,
                    Some(t) => {
                        // Levels deepest-1 down to shallowest, in equal bands.
                        let steps = deepest - shallowest;
                        if steps == 0 {
                            deepest
                        } else {
                            let band = ((t.clamp(0.0, 0.999)) * steps as f64).floor() as usize;
                            deepest - 1 - band
                        }
                    }
                };
                // The object at that level just above the line.
                let anchor = rows[..gap].iter().rev().find(|r| r.depth == d)?;
                (Drop::Behind(anchor.id), d)
            }
            (None, Some(b)) => (Drop::InFront(b.id), b.depth),
            (None, None) => return None,
        };
        let target = match drop {
            Drop::InFront(t) | Drop::Behind(t) | Drop::Into(t) => t,
            Drop::OntoPage(_) => return None,
        };
        if ids.contains(&target) {
            return None;
        }
        // The line's height: the top of row `gap`, or the bottom of the last row.
        let y = if gap < n {
            lines[gap].1.compute_bounds(&self.overlay)?.y() as f64
        } else {
            let last = lines[n - 1].1.compute_bounds(&self.overlay)?;
            (last.y() + last.height()) as f64
        };
        // Where level 0 starts (rows are indented by their level).
        let first = lines[0].1.compute_bounds(&self.overlay)?;
        let base = first.x() as f64 - LAYER_INDENT_PX as f64 * rows[0].depth as f64;
        Some((drop, Mark::Line { x: base + DROP_INDENT_PX * depth as f64, y }))
    }

    /// Show (or clear) where dragged layers would land: a straight blue line
    /// with square ends, a blue box around a group or frame row, or a blue
    /// frame around a page picture.
    fn mark_drop(&self, mark: Option<Mark>) {
        if let Some(widget) = self.drop_marked.borrow_mut().take() {
            widget.remove_css_class("page-drop-into");
        }
        self.drop_line.set_visible(false);
        self.drop_box.set_visible(false);
        let right = self.overlay.width() as f64 - 4.0;
        match mark {
            None => {}
            Some(Mark::Line { x, y }) => {
                self.drop_line.set_margin_start(x.round() as i32);
                self.drop_line.set_margin_top((y - 1.0).round().max(0.0) as i32);
                self.drop_line.set_size_request((right - x).max(8.0) as i32, 2);
                self.drop_line.set_visible(true);
            }
            Some(Mark::Box { x, y, h }) => {
                self.drop_box.set_margin_start(x.round() as i32);
                self.drop_box.set_margin_top(y.round() as i32);
                self.drop_box.set_size_request((right - x).max(8.0) as i32, h.round() as i32);
                self.drop_box.set_visible(true);
            }
            Some(Mark::Page(widget)) => {
                widget.add_css_class("page-drop-into");
                self.drop_marked.replace(Some(widget));
            }
        }
    }

    /// The page whose own row (picture and number) holds height `y` exactly.
    fn page_exactly_at(&self, y: f64) -> Option<usize> {
        self.thumbs.borrow().iter().position(|t| {
            t.row
                .compute_bounds(&self.scroller)
                .is_some_and(|b| y >= b.y() as f64 && y < (b.y() + b.height()) as f64)
        })
    }

    /// The gap nearest to height `y` (in the visible part of the list): the
    /// number of pages whose middle is above it.
    fn gap_at(&self, y: f64) -> usize {
        self.thumbs
            .borrow()
            .iter()
            .filter_map(|t| t.row.compute_bounds(&self.scroller))
            .filter(|b| ((b.y() + b.height() / 2.0) as f64) < y)
            .count()
    }

    /// Show the blue line in the gap where the dragged page would land (none
    /// where it would stay: right above or below itself).
    fn mark_gap(&self, drag: Option<(usize, usize)>) {
        for (i, line) in self.gaps.borrow().iter().enumerate() {
            let target = drag.is_some_and(|(from, gap)| gap == i && gap != from && gap != from + 1);
            if target {
                line.add_css_class("page-gap-target");
            } else {
                line.remove_css_class("page-gap-target");
            }
        }
    }

    /// Show the document's pages; `current` is marked; `selected` are the
    /// selected objects (marked in the layers; a new selection opens its
    /// page's layers and the groups around it).
    pub fn sync(&self, doc: &Document, current: usize, selected: &[Id]) {
        // One picture scale for all pages, so sizes compare: the largest
        // page fits THUMB_MAX_W x THUMB_MAX_H.
        let (max_w, max_h) = doc.pages.iter().fold((1.0_f64, 1.0_f64), |(w, h), p| {
            (w.max(p.width.to_pt()), h.max(p.height.to_pt()))
        });
        let scale = (THUMB_MAX_W / max_w).min(THUMB_MAX_H / max_h);
        let key = (doc.pages.iter().map(|p| p.id).collect::<Vec<_>>(), scale.to_bits());
        let rebuilt = self.built_for.borrow().as_ref() != Some(&key);
        let mut kept = None;
        if rebuilt {
            // Keep the list where it was (rebuilding would lose the place).
            kept = self.scroller().map(|s| s.vadjustment().value());
            self.rebuild(doc, scale);
            *self.built_for.borrow_mut() = Some(key);
            self.layers_shown.borrow_mut().clear();
        }
        // Which pages' layers are open: going to another page closes the
        // others (except when the selection itself moved there: then both
        // stay open); a new selection opens its page and the groups around it.
        let selection_changed = *self.last_selection.borrow() != selected;
        if self.layers_current.replace(Some(current)) != Some(current) {
            let mut open = self.open_pages.borrow_mut();
            let current_id = doc.pages.get(current).map(|p| p.id);
            if selection_changed || selected.is_empty() {
                open.retain(|id| Some(*id) == current_id);
            } else {
                open.extend(current_id);
            }
        }
        if selection_changed {
            *self.last_selection.borrow_mut() = selected.to_vec();
            if let Some(page) = selected.first().and_then(|id| document::pages::page_of_object(doc, *id)) {
                self.open_pages.borrow_mut().insert(doc.pages[page].id);
                let mut open = self.open_groups.borrow_mut();
                for id in selected {
                    open.extend(layers::ancestors(doc, *id));
                }
            }
        }
        if rebuilt || self.shown_current.get() != Some(current) {
            self.shown_current.set(Some(current));
            self.reveal(current, kept);
        }
        // One texture pixel per window pixel: a picture shows its texture at
        // that size. (On a high-resolution screen the pictures are a little
        // soft; sharper ones need a small drawing widget of our own, later.)
        let factor = 1.0;
        let mut thumbs = self.thumbs.borrow_mut();
        for (i, thumb) in thumbs.iter_mut().enumerate() {
            let page = &doc.pages[i];
            debug_assert_eq!(page.id, thumb.id);
            let fresh = thumb.drawn.as_ref().is_none_or(|(p, f)| p != page || *f != factor);
            if fresh {
                self.draw(thumb, page, scale, factor);
                thumb.drawn = Some((page.clone(), factor));
            }
            if i == current {
                thumb.button.add_css_class("page-current");
            } else {
                thumb.button.remove_css_class("page-current");
            }
        }
        drop(thumbs);
        self.sync_layers(doc, selected);
    }

    /// Show the layers of the open pages (the others are closed).
    fn sync_layers(&self, doc: &Document, selected: &[Id]) {
        let open_pages = self.open_pages.borrow().clone();
        let thumbs = self.thumbs.borrow();
        let mut shown = self.layers_shown.borrow_mut();
        shown.retain(|id, _| open_pages.contains(id));
        for (index, thumb) in thumbs.iter().enumerate() {
            let open = open_pages.contains(&thumb.id);
            thumb.toggle.set_label(if open { "\u{25BE}" } else { "\u{25B8}" });
            thumb.layers.set_visible(open);
            if !open {
                continue;
            }
            let rows = layers::rows(&doc.pages[index], &self.open_groups.borrow(), selected);
            // Compared without the selection marks: those only recolor.
            let plain: Vec<LayerRow> = rows.iter().cloned().map(|r| LayerRow { selected: false, ..r }).collect();
            let same = shown.get(&thumb.id).is_some_and(|(old, _)| *old == plain);
            if same && !self.force_layers.get() {
                if let Some((_, lines)) = shown.get(&thumb.id) {
                    for (row, (_, line)) in rows.iter().zip(lines) {
                        if row.selected {
                            line.add_css_class("layer-selected");
                        } else {
                            line.remove_css_class("layer-selected");
                        }
                    }
                }
                continue;
            }
            // A rename in progress is applied before its field goes away.
            if let Some((id, entry)) = self.renaming.borrow_mut().take() {
                (self.on_event)(PageEvent::Rename { id, name: entry.text().to_string() });
            }
            while let Some(child) = thumb.layers.first_child() {
                thumb.layers.remove(&child);
            }
            if rows.is_empty() {
                let empty = gtk::Label::new(Some("No objects"));
                empty.add_css_class("dim-label");
                empty.set_xalign(0.0);
                empty.set_margin_start(8);
                thumb.layers.append(&empty);
            }
            let mut lines = Vec::with_capacity(rows.len());
            for row in &rows {
                let line = self.layer_row(index, row);
                thumb.layers.append(&line);
                lines.push((row.id, line));
            }
            shown.insert(thumb.id, (plain, lines));
        }
        self.force_layers.set(false);
    }

    /// One row of the layers list: indent, ▸/▾ for groups and frames, the
    /// type sign and the name. Click selects, Shift+click adds or removes,
    /// double-click renames; the mouse over it shows the object's blue box.
    fn layer_row(&self, page: usize, row: &LayerRow) -> gtk::Box {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        line.add_css_class("layer-row");
        if row.selected {
            line.add_css_class("layer-selected");
        }
        line.set_margin_start(4 + LAYER_INDENT_PX * row.depth as i32);
        let id = row.id;
        if row.has_children {
            let expander = gtk::Button::with_label(if row.open { "\u{25BE}" } else { "\u{25B8}" });
            expander.add_css_class("flat");
            expander.add_css_class("layer-expander");
            let (open, on_event) = (self.open_groups.clone(), self.on_event.clone());
            expander.connect_clicked(move |_| {
                {
                    let mut open = open.borrow_mut();
                    if !open.remove(&id) {
                        open.insert(id);
                    }
                }
                on_event(PageEvent::Refresh);
            });
            line.append(&expander);
        } else {
            let space = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            space.set_size_request(18, -1);
            line.append(&space);
        }
        line.append(&gtk::Label::new(Some(row.icon)));
        let name = gtk::Label::new(Some(&row.name));
        name.set_xalign(0.0);
        name.set_hexpand(true);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        line.append(&name);

        let clicks = gtk::GestureClick::new();
        clicks.set_button(1);
        {
            let (on_event, line_ref, name_ref, force, renaming) = (
                self.on_event.clone(),
                line.clone(),
                name.clone(),
                self.force_layers.clone(),
                self.renaming.clone(),
            );
            let current_name = row.name.clone();
            let selection = self.last_selection.clone();
            clicks.connect_pressed(move |gesture, n_press, _, _| {
                if n_press == 1 {
                    let shift = gesture.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
                    // An already selected row is selected alone on release
                    // instead, so several selected rows can be dragged together.
                    if shift || !selection.borrow().contains(&id) {
                        on_event(PageEvent::SelectObject { page, id, shift });
                    }
                } else if n_press == 2 {
                    start_rename(&line_ref, &name_ref, id, &current_name, on_event.clone(), force.clone(), renaming.clone());
                }
            });
        }
        {
            let (on_event, selection) = (self.on_event.clone(), self.last_selection.clone());
            clicks.connect_released(move |gesture, n_press, _, _| {
                let shift = gesture.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
                if n_press == 1 && !shift && selection.borrow().contains(&id) && selection.borrow().len() > 1 {
                    on_event(PageEvent::SelectObject { page, id, shift: false });
                }
            });
        }
        line.add_controller(clicks);
        let motion = gtk::EventControllerMotion::new();
        {
            let on_event = self.on_event.clone();
            motion.connect_enter(move |_, _, _| on_event(PageEvent::HoverObject(Some(id))));
        }
        {
            let on_event = self.on_event.clone();
            motion.connect_leave(move |_| on_event(PageEvent::HoverObject(None)));
        }
        line.add_controller(motion);
        line
    }

    /// Draw one page's picture (exactly the page, as it prints).
    fn draw(&self, thumb: &Thumb, page: &Page, scale: f64, factor: f64) {
        let (w, h) = (page.width.to_pt() * scale, page.height.to_pt() * scale);
        let real_w = (w * factor).round().max(1.0) as u16;
        let real_h = (h * factor).round().max(1.0) as u16;
        let view = View { scale, left: 0.0, top: 0.0 };
        let mut renderer = self.renderer.borrow_mut();
        let pixels = renderer.render(page, &Overlay::default(), view, factor, real_w, real_h);
        let texture = gdk::MemoryTexture::new(
            real_w as i32,
            real_h as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &glib::Bytes::from(pixels),
            real_w as usize * 4,
        );
        thumb.picture.set_paintable(Some(&texture));
        thumb.picture.set_size_request(w.round() as i32, h.round() as i32);
    }

    /// Make the rows again: one per page.
    fn rebuild(&self, doc: &Document, scale: f64) {
        for thumb in self.thumbs.borrow_mut().drain(..) {
            thumb.menu.unparent();
        }
        while let Some(child) = self.root.first_child() {
            self.root.remove(&child);
        }
        let slot_w = (THUMB_MAX_W + 8.0) as i32;
        let mut thumbs = Vec::with_capacity(doc.pages.len());
        let mut gaps = Vec::with_capacity(doc.pages.len() + 1);
        for i in 0..=doc.pages.len() {
            let (gap, line) = gap_box(slot_w);
            self.root.append(&gap);
            gaps.push(line);
            if i < doc.pages.len() {
                let thumb = self.make_thumb(doc, i, scale, slot_w);
                self.root.append(&thumb.row);
                self.root.append(&thumb.layers);
                thumbs.push(thumb);
            }
        }
        *self.thumbs.borrow_mut() = thumbs;
        *self.gaps.borrow_mut() = gaps;
    }

    fn make_thumb(&self, doc: &Document, index: usize, scale: f64, slot_w: i32) -> Thumb {
        let page = &doc.pages[index];
        let picture = gtk::Picture::new();
        picture.set_can_shrink(false);
        // Exactly its own size, never stretched.
        picture.set_content_fit(gtk::ContentFit::Fill);
        picture.set_halign(gtk::Align::Center);
        picture.set_valign(gtk::Align::Center);
        picture.set_vexpand(false);
        picture.set_size_request(
            (page.width.to_pt() * scale).round() as i32,
            (page.height.to_pt() * scale).round() as i32,
        );
        // A GTK picture measured for a width wider than itself asks for more
        // height (to keep its shape), so the spaces between pages changed
        // with the list's width (a scrollbar appears with more pages). In a
        // horizontal box it is measured at its own width only.
        let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        holder.set_halign(gtk::Align::Center);
        holder.append(&picture);
        let button = gtk::Button::builder().child(&holder).build();
        button.add_css_class("flat");
        button.add_css_class("page-thumb");
        button.set_size_request(slot_w, -1);
        button.set_tooltip_text(Some(&format!("Page {}", index + 1)));
        button.set_valign(gtk::Align::Start);
        {
            // A click on the page also opens its layers.
            let (on_event, open_pages, page_id) = (self.on_event.clone(), self.open_pages.clone(), page.id);
            button.connect_clicked(move |_| {
                open_pages.borrow_mut().insert(page_id);
                on_event(PageEvent::Show(index));
            });
        }
        // Right-click: go to the page, then the page actions.
        let menu = gtk::PopoverMenu::from_model(Some(&page_menu()));
        menu.set_parent(&button);
        menu.set_has_arrow(false);
        let right = gtk::GestureClick::new();
        right.set_button(3);
        {
            let (on_event, menu) = (self.on_event.clone(), menu.clone());
            right.connect_pressed(move |_, _, x, y| {
                on_event(PageEvent::Select(index));
                menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                menu.popup();
            });
        }
        button.add_controller(right);
        // ▸ / ▾ next to the number: open or close this page's layers.
        let toggle = gtk::Button::with_label("\u{25B8}");
        toggle.add_css_class("flat");
        toggle.add_css_class("layer-expander");
        toggle.set_tooltip_text(Some("Show the objects on this page"));
        {
            let (open_pages, on_event, page_id) = (self.open_pages.clone(), self.on_event.clone(), page.id);
            toggle.connect_clicked(move |_| {
                {
                    let mut open = open_pages.borrow_mut();
                    if !open.remove(&page_id) {
                        open.insert(page_id);
                    }
                }
                on_event(PageEvent::Refresh);
            });
        }
        let layers = gtk::Box::new(gtk::Orientation::Vertical, 0);
        layers.set_visible(false);
        layers.set_margin_bottom(4);
        let row = thumb_box(&button, &toggle, index);
        Thumb { id: page.id, drawn: None, button, row, picture, menu, toggle, layers }
    }
}

/// A page picture with its number below, and the ▸ that opens its layers.
fn thumb_box(button: &gtk::Button, toggle: &gtk::Button, index: usize) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    column.set_halign(gtk::Align::Center);
    column.set_vexpand(false);
    column.append(button);
    let below = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    below.set_halign(gtk::Align::Center);
    below.append(toggle);
    let number = gtk::Label::new(Some(&(index + 1).to_string()));
    number.add_css_class("dim-label");
    below.append(&number);
    column.append(&below);
    column
}

/// Double-click on a layer: its name becomes a text field. Enter or leaving
/// the field renames (empty: back to the type name); Esc keeps the old name.
fn start_rename(
    line: &gtk::Box,
    name: &gtk::Label,
    id: Id,
    current: &str,
    on_event: Rc<dyn Fn(PageEvent)>,
    force: Rc<Cell<bool>>,
    renaming: Rc<RefCell<Option<(Id, gtk::Entry)>>>,
) {
    if !name.is_visible() {
        return; // already renaming
    }
    let entry = gtk::Entry::builder().text(current).hexpand(true).build();
    name.set_visible(false);
    line.insert_child_after(&entry, Some(name));
    entry.grab_focus();
    renaming.replace(Some((id, entry.clone())));
    let done = Rc::new(Cell::new(false));
    let finish = {
        let (entry, name, done) = (entry.clone(), name.clone(), done.clone());
        move |keep: bool| {
            // Already applied (by the list, before it rebuilt the rows)?
            let still_renaming = renaming.borrow().as_ref().is_some_and(|(_, e)| *e == entry);
            if done.replace(true) || !still_renaming {
                return;
            }
            renaming.replace(None);
            let text = entry.text().to_string();
            force.set(true);
            name.set_visible(true);
            if keep {
                on_event(PageEvent::Refresh);
            } else {
                on_event(PageEvent::Rename { id, name: text });
            }
        }
    };
    let finish = Rc::new(finish);
    {
        let finish = finish.clone();
        entry.connect_activate(move |_| finish(false));
    }
    let focus = gtk::EventControllerFocus::new();
    {
        let finish = finish.clone();
        focus.connect_leave(move |_| finish(false));
    }
    entry.add_controller(focus);
    let keys = gtk::EventControllerKey::new();
    {
        let finish = finish.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                finish(true);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    entry.add_controller(keys);
}

/// The space between two pages, and the thin line in its middle that turns
/// blue while a page is dragged there.
fn gap_box(width: i32) -> (gtk::Box, gtk::Box) {
    let gap = gtk::Box::new(gtk::Orientation::Vertical, 0);
    gap.set_size_request(-1, GAP_PX);
    gap.set_vexpand(false);
    let line = gtk::Box::new(gtk::Orientation::Vertical, 0);
    line.set_size_request(width, 3);
    line.set_halign(gtk::Align::Center);
    // Not stretching: the pages always start at the top of the list.
    line.set_valign(gtk::Align::Center);
    gap.append(&line);
    (gap, line)
}

/// The page pictures: no button padding, a thin frame, the current page
/// marked in the selection blue, and the blue line between two pages where
/// a dragged page will land.
fn install_css() {
    let css = gtk::CssProvider::new();
    css.load_from_string(
        ".page-thumb { padding: 2px; min-height: 0; min-width: 0; }\n\
         .page-thumb picture { outline: 1px solid rgba(0,0,0,0.35); }\n\
         .page-current picture { outline: 2px solid #0d99ff; }\n\
         .page-gap-target { background-color: #0d99ff; }\n\
         .layer-row { padding: 1px 4px; border-radius: 3px; }\n\
         .layer-row:hover { background-color: rgba(13,153,255,0.12); }\n\
         .layer-selected { background-color: rgba(13,153,255,0.30); }\n\
         .layer-expander { padding: 0 2px; min-height: 0; min-width: 14px; }\n\
         .drop-line { background-color: #0d99ff; min-height: 2px; }\n\
         .drop-box { border: 2px solid #0d99ff; border-radius: 0; }\n\
         .page-drop-into picture { outline: 3px solid #0d99ff; }\n",
    );
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}
