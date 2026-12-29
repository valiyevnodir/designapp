//! Master pages in the left panel and editing them (Step 21b).
//!
//! Owner's answers (20-21 Dec): the left panel's list starts with a "Masters"
//! title (fold arrow, "+"), each master's name as a line with its side
//! pictures under it like pages, then the "Pages" title and the pages; a
//! click on a master opens it on the canvas in place of the pages (its left and right side as one spread
//! with facing pages) with a bar "Editing A-Master" and Done (Esc does the
//! same, and so does a click on a page); right-click: Edit, Rename…, Duplicate, Detach all pages, Delete…;
//! dragging a master onto a page picture gives that page the master;
//! deleting a master that pages use asks: keep its objects on the pages
//! (they detach) or delete them with it (Ctrl+Z brings everything back).

use crate::App;
use document::model::Id;
use ui::{tr, Menu, MenuItem, TextField, Widgets};

/// A drag of a master starts after this many pixels.
const DRAG_START_PX: f64 = 8.0;

/// Right-click menu entries of a master.
pub const MASTER_EDIT: u32 = 20;
pub const MASTER_RENAME: u32 = 21;
pub const MASTER_DUPLICATE: u32 = 22;
pub const MASTER_DETACH_ALL: u32 = 23;
pub const MASTER_DELETE: u32 = 24;
/// Add a left side / one page only (Step 21b-3).
pub const MASTER_SIDES: u32 = 25;
pub const MASTER_KEEP_LEFT: u32 = 26;
pub const MASTER_KEEP_RIGHT: u32 = 27;
pub const MASTER_APPLY_ALL: u32 = 28;

/// The "+" of the Masters title.
pub const MASTER_ADD_BUTTON: u32 = 4201;

/// A press on a master's name or side picture: a click (edit it, at that
/// side) or the start of a drag onto a page.
pub struct MasterPress {
    pub id: Id,
    pub side: Option<usize>,
    pub start: (f64, f64),
    pub dragging: bool,
}

impl App {
    /// A press on a master's name or one of its side pictures.
    pub fn masters_press(&mut self, p: (f64, f64), id: Id, side: Option<usize>, right: bool) {
        if !right {
            // A double-click on the name renames it (like layers).
            if side.is_none() {
                let now = std::time::Instant::now();
                let double = self.pages.last_row_click.is_some_and(|(t, last)| last == id && now.duration_since(t) < crate::pages_panel::DOUBLE_CLICK);
                if double {
                    self.pages.last_row_click = None;
                    self.pages.menu_master = Some(id);
                    self.master_menu_choose(MASTER_RENAME);
                    return;
                }
                self.pages.last_row_click = Some((now, id));
            }
            self.pages.master_press = Some(MasterPress { id, side, start: p, dragging: false });
            return;
        }
        let users = !editor::masters::users(&self.session.doc, id).is_empty();
        let item = |id, label: String, enabled| MenuItem { id, label, shortcut: String::new(), enabled, picture: None };
        let mut items = vec![
            item(MASTER_EDIT, tr!("master-edit"), true),
            item(MASTER_RENAME, tr!("master-rename"), true),
            item(MASTER_DUPLICATE, tr!("master-duplicate"), true),
        ];
        // Sides only matter with facing pages.
        if self.session.doc.facing_pages {
            match self.session.doc.master(id) {
                Some(m) if m.one_page => items.push(item(MASTER_SIDES, if m.shows_left { tr!("master-add-right") } else { tr!("master-add-left") }, true)),
                Some(_) => {
                    items.push(item(MASTER_KEEP_LEFT, tr!("master-keep-left"), true));
                    items.push(item(MASTER_KEEP_RIGHT, tr!("master-keep-right"), true));
                }
                None => {}
            }
        }
        items.extend([
            item(MASTER_APPLY_ALL, tr!("master-apply-all"), editor::masters::apply_to_all(&self.session.doc, id).is_some()),
            item(MASTER_DETACH_ALL, tr!("master-detach-all"), users),
            item(MASTER_DELETE, tr!("master-delete"), true),
        ]);
        self.pages.menu_master = Some(id);
        self.pages.menu = Some(Menu::new(p, items, self.window_size()));
    }

    /// The mouse moved while a master is held.
    pub fn masters_moved(&mut self, p: (f64, f64)) {
        if let Some(press) = self.pages.master_press.as_mut() {
            if !press.dragging && (p.0 - press.start.0).hypot(p.1 - press.start.1) >= DRAG_START_PX {
                press.dragging = true;
            }
            self.redraw();
        }
    }

    /// Let go of a master: a click edits it (at the side clicked); dropped
    /// on a page picture, that page gets the master.
    pub fn masters_release(&mut self) {
        let Some(press) = self.pages.master_press.take() else { return };
        if self.session.doc.master(press.id).is_none() {
            return;
        }
        if !press.dragging {
            self.start_master_edit(press.id);
            if let Some(side) = press.side.filter(|&s| s < self.session.doc.pages.len()) {
                self.viewport.go_to_page(&self.session.doc, side);
            }
            self.update_overlay();
            return;
        }
        if let Some(page) = self.master_drop_page(self.mouse) {
            self.viewport.set_page(&self.session.doc, page);
            let session = &mut self.session;
            if editor::masters::set_master(&session.doc, page, Some(press.id)).is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok()) {
                self.changed();
            }
        }
        self.update_overlay();
    }

    /// The page whose picture a dragged master would land on (never while a
    /// master is edited).
    pub fn master_drop_page(&self, p: (f64, f64)) -> Option<usize> {
        if self.session.doc.editing.is_some() {
            return None;
        }
        self.page_picture_at(p)
    }

    /// A new empty master, opened for editing: one page (shown the same on
    /// left and right pages); a left side can be added from its menu.
    pub fn add_master(&mut self) {
        self.end_master_edit();
        self.add_master_with(true);
    }

    fn add_master_with(&mut self, one_page: bool) {
        let session = &mut self.session;
        let (command, id) = editor::masters::new_master(&mut session.doc, one_page);
        if session.history.execute(&mut session.doc, command).is_ok() {
            self.changed();
            self.start_master_edit(id);
        }
    }

    /// Show a master's sides on the canvas, to edit them.
    pub fn start_master_edit(&mut self, id: Id) {
        if self.session.doc.editing.as_ref().is_some_and(|e| e.master == id) {
            return;
        }
        self.end_master_edit();
        self.finish_text_edit();
        self.canvas.tool.clear();
        let before = (self.viewport.page, self.pages.scroll);
        if self.session.doc.start_editing(id) {
            // Esc comes back here (Step 21b, owner).
            if self.pages.before_master.is_none() {
                self.pages.before_master = Some(before);
            }
            self.clamp_page_scroll();
            self.viewport.go_to_page(&self.session.doc, 0);
            self.changed_view();
        }
    }

    /// Back to the pages (Esc, a click on a page): to the page that was
    /// current before the master was opened, the list where it was.
    pub fn end_master_edit(&mut self) {
        if self.session.doc.editing.is_none() {
            return;
        }
        self.finish_text_edit();
        self.canvas.tool.clear();
        self.session.doc.leave_editing();
        let (page, scroll) = self.pages.before_master.take().unwrap_or((0, 0.0));
        let page = page.min(self.session.doc.pages.len().saturating_sub(1));
        self.pages.scroll = scroll;
        self.clamp_page_scroll();
        self.pages.shown_current = Some(page);
        self.viewport.go_to_page(&self.session.doc, page);
        self.changed_view();
    }

    /// After switching between the pages and a master: the view only.
    fn changed_view(&mut self) {
        self.pages.open_pages.clear();
        self.update_overlay();
        self.update_title();
    }

    /// A master row's menu entry.
    pub fn master_menu_choose(&mut self, id: u32) {
        let Some(master) = self.pages.menu_master.take() else { return };
        match id {
            MASTER_EDIT => self.start_master_edit(master),
            MASTER_RENAME => {
                if let Some(m) = self.session.doc.master(master) {
                    let mut field = TextField::new(&m.name);
                    field.key(ui::FieldKey::SelectAll, false, false);
                    self.pages.rename = Some((master, field));
                }
            }
            MASTER_DUPLICATE => {
                let session = &mut self.session;
                if let Some((c, _)) = editor::masters::duplicate(&mut session.doc, master) {
                    if session.history.execute(&mut session.doc, c).is_ok() {
                        self.changed();
                    }
                }
            }
            MASTER_APPLY_ALL => {
                let session = &mut self.session;
                if let Some(c) = editor::masters::apply_to_all(&session.doc, master) {
                    if session.history.execute(&mut session.doc, c).is_ok() {
                        let doc = &self.session.doc;
                        let name = doc.master(master).map(|m| m.name.clone()).unwrap_or_default();
                        let count = editor::masters::users(doc, master).len();
                        self.changed();
                        self.toast(&tr!("master-applied", name = name.as_str(), count = count as f64));
                    }
                }
            }
            MASTER_DETACH_ALL => {
                self.end_master_edit();
                let session = &mut self.session;
                if let Some(c) = editor::masters::detach_all(&mut session.doc, master) {
                    if session.history.execute(&mut session.doc, c).is_ok() {
                        self.changed();
                    }
                }
            }
            MASTER_DELETE => self.ask_delete_master(master),
            MASTER_SIDES | MASTER_KEEP_LEFT | MASTER_KEEP_RIGHT => {
                use editor::masters::Sides;
                let sides = match id {
                    MASTER_KEEP_LEFT => Sides::KeepLeft,
                    MASTER_KEEP_RIGHT => Sides::KeepRight,
                    _ => Sides::Two,
                };
                let session = &mut self.session;
                if let Some(c) = editor::masters::set_sides(&mut session.doc, master, sides) {
                    if session.history.execute(&mut session.doc, c).is_ok() {
                        let page = self.viewport.page.min(self.session.doc.pages.len().saturating_sub(1));
                        self.viewport.set_page(&self.session.doc, page);
                        self.changed();
                    }
                }
            }
            _ => {}
        }
        self.update_overlay();
    }

    /// Delete a master; when pages use it, ask whether they keep its objects.
    fn ask_delete_master(&mut self, master: Id) {
        self.end_master_edit();
        let Some(name) = self.session.doc.master(master).map(|m| m.name.clone()) else { return };
        let count = editor::masters::users_everywhere(&self.session.doc, master);
        if count == 0 {
            self.delete_master(master, false);
            return;
        }
        let title = tr!("ask-delete-master", name = name.as_str());
        let text = tr!("ask-delete-master-text", count = count as f64);
        let buttons = [tr!("button-keep-on-pages"), tr!("button-delete-with-master"), tr!("button-cancel")];
        self.ask(&title, &text, &buttons, move |app, choice| match choice {
            Some(0) => app.delete_master(master, true),
            Some(1) => app.delete_master(master, false),
            _ => {}
        });
    }

    fn delete_master(&mut self, master: Id, keep: bool) {
        let session = &mut self.session;
        if let Some(c) = editor::masters::delete(&mut session.doc, master, keep) {
            if session.history.execute(&mut session.doc, c).is_ok() {
                self.changed();
            }
        }
        self.update_overlay();
    }

    /// A master being renamed: its new name (one undo step; an empty or
    /// taken name keeps the old one). True when `id` is a master.
    pub fn apply_master_rename(&mut self, id: Id, text: &str) -> bool {
        if self.session.doc.master(id).is_none() {
            return false;
        }
        let session = &mut self.session;
        if editor::masters::rename(&session.doc, id, text).is_some_and(|c| session.history.execute(&mut session.doc, c).is_ok()) {
            self.changed();
            self.update_title();
        }
        true
    }

    /// The rename field of a master's name line.
    pub fn master_rename_rect(&self, id: Id) -> Option<[f64; 4]> {
        self.list_layout().extras.iter().find_map(|e| match e {
            crate::pages_panel::Extra::MasterName { id: m, row } if *m == id => Some([12.0 - ui::FIELD_PAD, row[1] + 1.0, row[2] - 8.0, row[3] - 1.0]),
            _ => None,
        })
    }

    /// The master rename field and the frame round a page a master is dragged onto.
    pub fn masters_widgets(&self, out: &mut Widgets) {
        let theme = &self.theme;
        if self.left_width() > 0.0 {
            if let Some((id, field)) = self.pages.rename.as_ref() {
                if let Some(rect) = self.master_rename_rect(*id) {
                    out.fields.push((rect, field.clone(), true));
                }
            }
            // A master dragged onto a page picture: that picture framed.
            if let Some(page) = self.pages.master_press.as_ref().filter(|p| p.dragging).and_then(|_| self.master_drop_page(self.mouse)) {
                if let Some(pic) = self.page_picture_rect(page) {
                    let (top, bottom) = self.list_top_bottom();
                    let r = [pic[0] - 3.0, (pic[1] - 3.0).max(top), pic[2] + 3.0, (pic[3] + 3.0).min(bottom)];
                    if r[3] > r[1] {
                        out.rects.push(([r[0], r[1], r[2], r[1] + 2.0], theme.active));
                        out.rects.push(([r[0], r[3] - 2.0, r[2], r[3]], theme.active));
                        out.rects.push(([r[0], r[1], r[0] + 2.0, r[3]], theme.active));
                        out.rects.push(([r[2] - 2.0, r[1], r[2], r[3]], theme.active));
                    }
                }
            }
        }

    }
}
