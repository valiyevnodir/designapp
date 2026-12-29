//! Changes to a document that can be undone. Applying a command returns the
//! command that reverses it exactly, so undo and redo are the same operation.
//! A command that cannot be applied returns an error and leaves the document untouched.

use crate::model::{for_each_object, Document, Guide, GuideGrid, Id, LayoutGrid, Margins, Object, ObjectKind, Page, Point, Segment, Size};
use crate::units::Length;
use std::collections::HashSet;
use std::fmt;

/// Where an object lives: directly on a page, or inside a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parent {
    Page(Id),
    Group(Id),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Move objects, with everything inside them, by a distance. An object whose
    /// group is also listed moves only once, together with its group.
    Move { ids: Vec<Id>, dx: Length, dy: Length },
    /// Put an object (with its contents) into a page or group, at a place in the
    /// stacking order (0 = at the back). Its IDs must come from `Document::new_id`.
    Insert {
        parent: Parent,
        index: usize,
        object: Object,
    },
    /// Remove an object with everything inside it.
    Delete { id: Id },
    /// Several commands applied in order, as one step (one undo).
    Batch(Vec<Command>),
    /// Put a changed version of an object in its place (same ID, same place in
    /// the tree, and the same IDs inside it). The reverse holds the old version.
    Replace { object: Object },
    /// Show and type lengths in another unit (display only).
    /// In a document holding objects whose density is not decided yet, the
    /// OLD unit's density is kept (so px numbers never jump).
    SetUnit { unit: crate::units::Unit },
    /// Set the document's pixel density (None = not decided).
    SetPpi { ppi: Option<crate::units::Density> },
    /// The whole document scaled (Step 20b, `scale::scale_document`): the
    /// state is swapped in, the reverse holds the exact old one.
    SetScaled { state: Box<crate::scale::Scaled> },
    /// Put a page (with its objects) at a place in the page list (0 = first).
    /// Its IDs must come from `Document::new_id`; a page without its own size
    /// must have the document page size.
    InsertPage { index: usize, page: Page },
    /// Remove a page with all its objects (never the last page).
    DeletePage { id: Id },
    /// Move a page to another place in the page list.
    MovePage { id: Id, index: usize },
    /// Give a page its own size (Some), or let it follow the document page size (None).
    SetPageSize { id: Id, size: Option<Size> },
    /// Change the document page size: every page without its own size follows.
    SetDocumentPageSize { size: Size },
    /// Show and print pages as spreads, or each on its own.
    SetFacingPages { on: bool },
    /// Margins: the document's (`page` None; `margins` must be Some), or a
    /// page's own (Some) / back to the document's (None).
    SetMargins { page: Option<Id>, margins: Option<Margins> },
    /// Columns and rows, the same way as the margins.
    SetGrid { page: Option<Id>, grid: Option<LayoutGrid> },
    /// The document's bleed.
    SetBleed { bleed: Margins },
    /// All guides of a page (adding, moving and deleting guides).
    SetGuides { page: Id, guides: Vec<Guide> },
    /// The guides across the whole canvas.
    SetCanvasGuides { guides: Vec<Guide> },
    /// A page's guide grid (None: no grid).
    SetGuideGrid { page: Id, grid: Option<GuideGrid> },
    /// A page's export settings (Step 18b).
    SetPageExport { page: Id, export: Option<crate::model::ExportSettings> },
    /// All named text styles at once (Step 19c).
    SetTextStyles { styles: Vec<crate::styles::TextStyle> },
    /// Put a master page into the list (Step 21). Its IDs (also its sides'
    /// and their objects') must come from `Document::new_id`.
    InsertMaster { index: usize, master: crate::model::Master },
    /// Remove a master page (no page may use it).
    DeleteMaster { id: Id },
    /// Give a master page another name.
    RenameMaster { id: Id, name: String },
    /// The master page a page uses (None: none). The master must exist.
    SetPageMaster { page: Id, master: Option<Id> },
    /// The master objects a page no longer shows (it has its own copies).
    SetDetached { page: Id, ids: Vec<Id> },
    /// The frames a text runs on into (Step 22), on its first frame.
    SetLinks { id: Id, links: Option<crate::flow::Links> },
    /// Page numbering starts again at this page (Step 21c-2), or (None) goes
    /// on from the page before.
    SetSection { page: Id, section: Option<crate::model::Section> },
    /// A master becomes one page (showing its left or right side) or two
    /// (Step 21b-3), with these sides; a side made unused stays in it.
    SetMasterSides { id: Id, one_page: bool, shows_left: bool, left: Box<crate::model::Page>, right: Box<crate::model::Page> },
    /// Another version of a master in its place (the same ID).
    SetMaster { master: Box<crate::model::Master> },
    /// A command for another item than the active one (see `crate::items`).
    InItem { item: Id, command: Box<Command> },
    /// Put an item among the items (0 = first).
    InsertItem { index: usize, item: Box<crate::items::Item> },
    /// Remove an item (never the active one).
    DeleteItem { id: Id },
    /// An item's name and place on the canvas (found by the ID in it).
    SetItem { info: crate::items::ItemInfo },
    /// The settings an item does not share.
    SetOwn { item: Id, own: Box<crate::items::Own> },
    /// The whole document as it was at another time (version history). The
    /// bytes of pictures and fonts stay with the document; no ID is ever
    /// handed out again.
    SetWhole { doc: Box<Document> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    NoSuchObject(Id),
    NoSuchParent(Parent),
    IndexOutOfRange { index: usize, len: usize },
    IdInUse(Id),
    IdNotAllocated(Id),
    /// A replacement must hold the same objects (by ID) as the original.
    ContentsDiffer(Id),
    NoSuchPage(Id),
    NoSuchMaster(Id),
    NoSuchItem(Id),
    /// A master still used by pages cannot be removed.
    MasterInUse(Id),
    /// A document always keeps at least one page.
    LastPage,
    /// A page that follows the document size must have exactly that size.
    PageSizeDiffers(Id),
    /// Pages must be at least 1 length unit wide and high.
    BadPageSize,
    /// Negative margins or bleed, or columns/rows outside 1 to 1000.
    BadSetting,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::NoSuchObject(id) => write!(f, "there is no object with ID {}", id.get()),
            EditError::NoSuchParent(Parent::Page(id)) => {
                write!(f, "there is no page with ID {}", id.get())
            }
            EditError::NoSuchParent(Parent::Group(id)) => {
                write!(f, "there is no group with ID {}", id.get())
            }
            EditError::IndexOutOfRange { index, len } => {
                write!(f, "position {index} is outside a list of {len} objects")
            }
            EditError::IdInUse(id) => write!(f, "ID {} is already in use", id.get()),
            EditError::ContentsDiffer(id) => write!(
                f,
                "the new version of object {} does not hold the same objects",
                id.get()
            ),
            EditError::IdNotAllocated(id) => {
                write!(f, "ID {} was not handed out by the document", id.get())
            }
            EditError::NoSuchPage(id) => write!(f, "there is no page with ID {}", id.get()),
            EditError::MasterInUse(id) => write!(f, "the master page with ID {} is still used by pages", id.get()),
            EditError::NoSuchMaster(id) => write!(f, "there is no master page with ID {}", id.get()),
            EditError::NoSuchItem(id) => write!(f, "there is no item with ID {} to change", id.get()),
            EditError::LastPage => write!(f, "the last page cannot be deleted"),
            EditError::PageSizeDiffers(id) => write!(
                f,
                "page {} follows the document size but has another size",
                id.get()
            ),
            EditError::BadPageSize => write!(f, "a page must be wider and higher than zero"),
            EditError::BadSetting => write!(f, "margins and bleed cannot be negative; columns and rows go from 1 to 1000"),
        }
    }
}

impl std::error::Error for EditError {}

impl Command {
    /// Apply the command and return the command that undoes it. Afterwards
    /// every auto layout frame is laid out again (positions inside them follow
    /// from their settings, so undo gives back exactly the same document).
    pub fn apply(self, doc: &mut Document) -> Result<Command, EditError> {
        // Always on the saved form (a master being edited put back), so a
        // command means the same in both views (Step 21b).
        let editing = doc.leave_editing();
        let before = doc.before_change(&self);
        let result = self.apply_inner(doc);
        if let (Ok(_), Some(before)) = (&result, before) {
            doc.note_own_versions(before);
        }
        if result.is_ok() {
            crate::layout::relayout(doc);
        }
        if let Some(master) = editing {
            doc.start_editing(master);
        }
        result
    }

    fn apply_inner(self, doc: &mut Document) -> Result<Command, EditError> {
        match self {
            Command::Move { ids, dx, dy } => {
                if let Some(&missing) = ids.iter().find(|&&id| doc.find_object(id).is_none()) {
                    return Err(EditError::NoSuchObject(missing));
                }
                let set: HashSet<Id> = ids.iter().copied().collect();
                for list in doc.object_lists_mut() {
                    move_listed(list, &set, dx, dy);
                }
                Ok(Command::Move {
                    ids,
                    dx: -dx,
                    dy: -dy,
                })
            }
            Command::Insert {
                parent,
                index,
                object,
            } => {
                check_new_ids(doc, &object)?;
                let id = object.id;
                let list = children_mut(doc, parent).ok_or(EditError::NoSuchParent(parent))?;
                if index > list.len() {
                    return Err(EditError::IndexOutOfRange {
                        index,
                        len: list.len(),
                    });
                }
                list.insert(index, object);
                Ok(Command::Delete { id })
            }
            Command::Delete { id } => {
                let (parent, index) = locate(doc, id).ok_or(EditError::NoSuchObject(id))?;
                let list = children_mut(doc, parent).expect("the parent was just found");
                let object = list.remove(index);
                Ok(Command::Insert {
                    parent,
                    index,
                    object,
                })
            }
            Command::Replace { object } => {
                let id = object.id;
                let old = doc.find_object(id).ok_or(EditError::NoSuchObject(id))?;
                let ids_in = |o: &Object| {
                    let mut ids = Vec::new();
                    for_each_object(std::slice::from_ref(o), &mut |x| ids.push(x.id));
                    ids.sort();
                    ids
                };
                if ids_in(old) != ids_in(&object) {
                    return Err(EditError::ContentsDiffer(id));
                }
                let slot = doc.find_object_mut(id).expect("just found");
                let old = std::mem::replace(slot, object);
                Ok(Command::Replace { object: old })
            }
            Command::SetUnit { unit } => {
                let decide = doc.ppi.is_none() && doc.has_objects();
                if decide {
                    doc.ppi = Some(doc.density());
                }
                let old = std::mem::replace(&mut doc.display_unit, unit);
                let back = Command::SetUnit { unit: old };
                Ok(if decide { Command::Batch(vec![back, Command::SetPpi { ppi: None }]) } else { back })
            }
            Command::SetScaled { state } => {
                let old = state.swap_into(doc);
                Ok(Command::SetScaled { state: Box::new(old) })
            }
            Command::SetWhole { doc: mut new } => {
                new.next_id = new.next_id.max(doc.next_id);
                // (What the document holds now counts: a picture may have
                // been written to the file since.)
                fn hand_over<V>(from: &mut std::collections::BTreeMap<String, V>, to: &mut std::collections::BTreeMap<String, V>) {
                    to.append(from);
                }
                hand_over(&mut doc.image_data, &mut new.image_data);
                hand_over(&mut doc.font_data, &mut new.font_data);
                hand_over(&mut doc.originals, &mut new.originals);
                hand_over(&mut doc.picture_kinds, &mut new.picture_kinds);
                let old = std::mem::replace(doc, *new);
                Ok(Command::SetWhole { doc: Box::new(old) })
            }
            Command::SetPpi { ppi } => {
                let old = std::mem::replace(&mut doc.ppi, ppi);
                Ok(Command::SetPpi { ppi: old })
            }
            Command::InsertPage { index, page } => {
                check_new_page(doc, &page)?;
                if index > doc.pages.len() {
                    return Err(EditError::IndexOutOfRange {
                        index,
                        len: doc.pages.len(),
                    });
                }
                let id = page.id;
                doc.pages.insert(index, page);
                Ok(Command::DeletePage { id })
            }
            Command::DeletePage { id } => {
                let index = doc.page_index(id).ok_or(EditError::NoSuchPage(id))?;
                if doc.pages.len() == 1 {
                    return Err(EditError::LastPage);
                }
                let page = doc.pages.remove(index);
                Ok(Command::InsertPage { index, page })
            }
            Command::MovePage { id, index } => {
                let old = doc.page_index(id).ok_or(EditError::NoSuchPage(id))?;
                if index >= doc.pages.len() {
                    return Err(EditError::IndexOutOfRange {
                        index,
                        len: doc.pages.len(),
                    });
                }
                let page = doc.pages.remove(old);
                doc.pages.insert(index, page);
                Ok(Command::MovePage { id, index: old })
            }
            Command::SetPageSize { id, size } => {
                if size.is_some_and(|s| !valid_size(s)) {
                    return Err(EditError::BadPageSize);
                }
                let document_size = doc.page_size;
                let index = doc.page_index(id).ok_or(EditError::NoSuchPage(id))?;
                let page = &mut doc.pages[index];
                let old = page.own_size.then(|| page.size());
                let new = size.unwrap_or(document_size);
                page.own_size = size.is_some();
                page.width = new.width;
                page.height = new.height;
                Ok(Command::SetPageSize { id, size: old })
            }
            Command::SetDocumentPageSize { size } => {
                if !valid_size(size) {
                    return Err(EditError::BadPageSize);
                }
                let old = std::mem::replace(&mut doc.page_size, size);
                // Master sides always have the document page size.
                let sides = doc.masters.iter_mut().flat_map(|m| [&mut m.left, &mut m.right]);
                for page in doc.pages.iter_mut().filter(|p| !p.own_size).chain(sides) {
                    page.width = size.width;
                    page.height = size.height;
                }
                Ok(Command::SetDocumentPageSize { size: old })
            }
            Command::SetFacingPages { on } => {
                let old = std::mem::replace(&mut doc.facing_pages, on);
                Ok(Command::SetFacingPages { on: old })
            }
            Command::SetMargins { page, margins } => match page {
                None => {
                    let new = margins.filter(Margins::is_valid).ok_or(EditError::BadSetting)?;
                    let old = std::mem::replace(&mut doc.margins, new);
                    Ok(Command::SetMargins { page: None, margins: Some(old) })
                }
                Some(id) => {
                    if margins.is_some_and(|m| !m.is_valid()) {
                        return Err(EditError::BadSetting);
                    }
                    let target = doc.page_by_id_mut(id).ok_or(EditError::NoSuchPage(id))?;
                    let old = std::mem::replace(&mut target.margins, margins);
                    Ok(Command::SetMargins { page: Some(id), margins: old })
                }
            },
            Command::SetGrid { page, grid } => match page {
                None => {
                    let new = grid.filter(LayoutGrid::is_valid).ok_or(EditError::BadSetting)?;
                    let old = std::mem::replace(&mut doc.grid, new);
                    Ok(Command::SetGrid { page: None, grid: Some(old) })
                }
                Some(id) => {
                    if grid.is_some_and(|g| !g.is_valid()) {
                        return Err(EditError::BadSetting);
                    }
                    let target = doc.page_by_id_mut(id).ok_or(EditError::NoSuchPage(id))?;
                    let old = std::mem::replace(&mut target.grid, grid);
                    Ok(Command::SetGrid { page: Some(id), grid: old })
                }
            },
            Command::SetBleed { bleed } => {
                if !bleed.is_valid() {
                    return Err(EditError::BadSetting);
                }
                let old = std::mem::replace(&mut doc.bleed, bleed);
                Ok(Command::SetBleed { bleed: old })
            }
            Command::SetGuides { page, guides } => {
                let target = doc.page_by_id_mut(page).ok_or(EditError::NoSuchPage(page))?;
                let old = std::mem::replace(&mut target.guides, guides);
                Ok(Command::SetGuides { page, guides: old })
            }
            Command::SetCanvasGuides { guides } => {
                let old = std::mem::replace(&mut doc.canvas_guides, guides);
                Ok(Command::SetCanvasGuides { guides: old })
            }
            Command::SetGuideGrid { page, grid } => {
                if grid.is_some_and(|g| match g.pattern {
                    crate::model::GridPattern::Divide { columns, column_gap, rows, row_gap } => {
                        !(1..=1000).contains(&columns) || !(1..=1000).contains(&rows) || column_gap.units() < 0 || row_gap.units() < 0
                    }
                    _ => false,
                }) {
                    return Err(EditError::BadSetting);
                }
                let target = doc.page_by_id_mut(page).ok_or(EditError::NoSuchPage(page))?;
                let old = std::mem::replace(&mut target.guide_grid, grid);
                Ok(Command::SetGuideGrid { page, grid: old })
            }
            Command::SetPageExport { page, export } => {
                let target = doc.page_by_id_mut(page).ok_or(EditError::NoSuchPage(page))?;
                let old = std::mem::replace(&mut target.export, export);
                Ok(Command::SetPageExport { page, export: old })
            }
            Command::SetTextStyles { styles } => {
                let old = std::mem::replace(&mut doc.text_styles, styles);
                Ok(Command::SetTextStyles { styles: old })
            }
            Command::InsertMaster { index, master } => {
                if index > doc.masters.len() {
                    return Err(EditError::IndexOutOfRange { index, len: doc.masters.len() });
                }
                let mut problem = None;
                let mut check = |id: Id| {
                    if problem.is_none() {
                        if id.get() == 0 || id.get() >= doc.next_id {
                            problem = Some(EditError::IdNotAllocated(id));
                        } else if doc.find_object(id).is_some() || doc.all_pages().any(|p| p.id == id) || doc.master(id).is_some() {
                            problem = Some(EditError::IdInUse(id));
                        }
                    }
                };
                check(master.id);
                for side in [&master.left, &master.right] {
                    check(side.id);
                    for_each_object(&side.objects, &mut |o| check(o.id));
                }
                if let Some(p) = problem {
                    return Err(p);
                }
                let id = master.id;
                doc.masters.insert(index, master);
                Ok(Command::DeleteMaster { id })
            }
            Command::DeleteMaster { id } => {
                let index = doc.masters.iter().position(|m| m.id == id).ok_or(EditError::NoSuchMaster(id))?;
                if doc.pages.iter().chain(doc.waiting.iter().flat_map(|i| &i.pages)).any(|p| p.master == Some(id)) {
                    return Err(EditError::MasterInUse(id));
                }
                let master = doc.masters.remove(index);
                Ok(Command::InsertMaster { index, master })
            }
            Command::SetMasterSides { id, one_page, shows_left, left, right } => {
                let m = doc.masters.iter_mut().find(|m| m.id == id).ok_or(EditError::NoSuchMaster(id))?;
                let old_left = std::mem::replace(&mut m.left, *left);
                let old_right = std::mem::replace(&mut m.right, *right);
                let old = std::mem::replace(&mut m.one_page, one_page);
                let old_shows = std::mem::replace(&mut m.shows_left, shows_left);
                Ok(Command::SetMasterSides { id, one_page: old, shows_left: old_shows, left: Box::new(old_left), right: Box::new(old_right) })
            }
            Command::RenameMaster { id, name } => {
                let m = doc.masters.iter_mut().find(|m| m.id == id).ok_or(EditError::NoSuchMaster(id))?;
                let old = std::mem::replace(&mut m.name, name);
                Ok(Command::RenameMaster { id, name: old })
            }
            Command::SetPageMaster { page, master } => {
                let index = doc.page_index(page).ok_or(EditError::NoSuchPage(page))?;
                if let Some(m) = master {
                    if doc.master(m).is_none() {
                        return Err(EditError::NoSuchMaster(m));
                    }
                }
                let old = std::mem::replace(&mut doc.pages[index].master, master);
                Ok(Command::SetPageMaster { page, master: old })
            }
            Command::SetSection { page, section } => {
                let index = doc.page_index(page).ok_or(EditError::NoSuchPage(page))?;
                let section = section.map(|s| crate::model::Section { start: s.start.clamp(1, crate::model::Section::MAX_START), ..s });
                let old = std::mem::replace(&mut doc.pages[index].section, section);
                Ok(Command::SetSection { page, section: old })
            }
            Command::SetLinks { id, links } => {
                let Some(Object { kind: ObjectKind::Text(t), .. }) = doc.find_object_mut(id) else {
                    return Err(EditError::NoSuchObject(id));
                };
                let old = std::mem::replace(&mut t.flow.links, links);
                Ok(Command::SetLinks { id, links: old })
            }
            Command::SetDetached { page, ids } => {
                let index = doc.page_index(page).ok_or(EditError::NoSuchPage(page))?;
                let old = std::mem::replace(&mut doc.pages[index].detached, ids);
                Ok(Command::SetDetached { page, ids: old })
            }
            Command::SetMaster { master } => {
                let m = doc.masters.iter_mut().find(|m| m.id == master.id).ok_or(EditError::NoSuchMaster(master.id))?;
                let old = std::mem::replace(m, *master);
                Ok(Command::SetMaster { master: Box::new(old) })
            }
            Command::InItem { item, command } => {
                let here = doc.place;
                let there = doc.item_index(item).ok_or(EditError::NoSuchItem(item))?;
                let home = doc.item.id;
                if there == here {
                    return command.apply_inner(doc).map(|c| Command::InItem { item, command: Box::new(c) });
                }
                if !doc.activate(there) {
                    return Err(EditError::NoSuchItem(item));
                }
                let before = doc.before_change(&command);
                let result = command.apply_inner(doc);
                if let (Ok(_), Some(before)) = (&result, before) {
                    doc.note_own_versions(before);
                }
                if result.is_ok() {
                    crate::layout::relayout(doc);
                }
                // (Items may have come or gone meanwhile.)
                if let Some(back) = doc.item_index(home) {
                    doc.activate(back);
                }
                result.map(|c| Command::InItem { item, command: Box::new(c) })
            }
            Command::InsertItem { index, item } => {
                let len = doc.item_count();
                if index > len {
                    return Err(EditError::IndexOutOfRange { index, len });
                }
                let id = item.info.id;
                if item.pages.is_empty() || doc.item_index(id).is_some() {
                    return Err(EditError::IdInUse(id));
                }
                if index <= doc.place {
                    doc.waiting.insert(index, *item);
                    doc.place += 1;
                } else {
                    doc.waiting.insert(index - 1, *item);
                }
                crate::items::place_text_of(doc, index);
                Ok(Command::DeleteItem { id })
            }
            Command::DeleteItem { id } => {
                let index = doc.item_index(id).filter(|&i| i != doc.place).ok_or(EditError::NoSuchItem(id))?;
                let item = if index < doc.place {
                    doc.place -= 1;
                    doc.waiting.remove(index)
                } else {
                    doc.waiting.remove(index - 1)
                };
                Ok(Command::InsertItem { index, item: Box::new(item) })
            }
            Command::SetItem { info } => {
                let id = info.id;
                let slot = if doc.item.id == id { Some(&mut doc.item) } else { doc.waiting.iter_mut().map(|i| &mut i.info).find(|i| i.id == id) };
                let slot = slot.ok_or(EditError::NoSuchItem(id))?;
                Ok(Command::SetItem { info: std::mem::replace(slot, info) })
            }
            Command::SetOwn { item, own } => {
                let slot = if doc.item.id == item { Some(&mut doc.own) } else { doc.waiting.iter_mut().find(|i| i.info.id == item).map(|i| &mut i.own) };
                let slot = slot.ok_or(EditError::NoSuchItem(item))?;
                let old = std::mem::replace(slot, *own);
                if let Some(i) = doc.waiting.iter_mut().find(|i| i.info.id == item) {
                    i.text_use = Default::default();
                }
                Ok(Command::SetOwn { item, own: Box::new(old) })
            }
            Command::Batch(commands) => {
                // Apply in order; the reverse undoes them in the opposite order.
                // If one fails, the ones already applied are undone, so the
                // document is left as it was.
                let mut reverses = Vec::with_capacity(commands.len());
                for command in commands {
                    match command.apply_inner(doc) {
                        Ok(reverse) => reverses.push(reverse),
                        Err(e) => {
                            for reverse in reverses.into_iter().rev() {
                                reverse
                                    .apply_inner(doc)
                                    .expect("undoing a change that was just made");
                            }
                            return Err(e);
                        }
                    }
                }
                reverses.reverse();
                Ok(Command::Batch(reverses))
            }
        }
    }
}

/// Where an object is: its parent and its place in the parent's list.
pub fn locate(doc: &Document, id: Id) -> Option<(Parent, usize)> {
    doc.all_pages().find_map(|page| locate_in(&page.objects, Parent::Page(page.id), id))
}

fn locate_in(objects: &[Object], parent: Parent, id: Id) -> Option<(Parent, usize)> {
    for (index, object) in objects.iter().enumerate() {
        if object.id == id {
            return Some((parent, index));
        }
        if let Some(found) = locate_in(object.children(), Parent::Group(object.id), id) {
            return Some(found);
        }
    }
    None
}

/// Is this object among these (at any depth)?
pub fn locate_among(objects: &[Object], id: Id) -> bool {
    locate_in(objects, Parent::Page(id), id).is_some()
}

/// The list of objects of a page or a group.
fn children_mut(doc: &mut Document, parent: Parent) -> Option<&mut Vec<Object>> {
    match parent {
        Parent::Page(id) => doc.page_by_id_mut(id).map(|p| &mut p.objects),
        // A group or a frame.
        Parent::Group(id) => doc.find_object_mut(id)?.children_mut(),
    }
}

/// An inserted object and everything inside it must have IDs that the document
/// handed out and that are not on any page right now.
fn check_new_ids(doc: &Document, object: &Object) -> Result<(), EditError> {
    let mut seen = HashSet::new();
    let mut problem = None;
    for_each_object(std::slice::from_ref(object), &mut |o| {
        if problem.is_some() {
            return;
        }
        if o.id.get() == 0 || o.id.get() >= doc.next_id {
            problem = Some(EditError::IdNotAllocated(o.id));
        } else if !seen.insert(o.id)
            || doc.find_object(o.id).is_some()
            || doc.page_index(o.id).is_some()
        {
            problem = Some(EditError::IdInUse(o.id));
        }
    });
    problem.map_or(Ok(()), Err)
}

/// A new page: its ID and all IDs on it were handed out and are not in use,
/// and its size is right.
fn check_new_page(doc: &Document, page: &Page) -> Result<(), EditError> {
    if page.id.get() == 0 || page.id.get() >= doc.next_id {
        return Err(EditError::IdNotAllocated(page.id));
    }
    if doc.page_index(page.id).is_some() || doc.find_object(page.id).is_some() {
        return Err(EditError::IdInUse(page.id));
    }
    let mut seen = HashSet::from([page.id]);
    let mut problem = None;
    for_each_object(&page.objects, &mut |o| {
        if problem.is_some() {
            return;
        }
        if o.id.get() == 0 || o.id.get() >= doc.next_id {
            problem = Some(EditError::IdNotAllocated(o.id));
        } else if !seen.insert(o.id)
            || doc.find_object(o.id).is_some()
            || doc.page_index(o.id).is_some()
        {
            problem = Some(EditError::IdInUse(o.id));
        }
    });
    if let Some(problem) = problem {
        return Err(problem);
    }
    if !valid_size(page.size()) {
        return Err(EditError::BadPageSize);
    }
    if !page.own_size && page.size() != doc.page_size {
        return Err(EditError::PageSizeDiffers(page.id));
    }
    Ok(())
}

fn valid_size(size: Size) -> bool {
    size.width.units() > 0 && size.height.units() > 0
}

/// Move the listed objects. A listed object is moved with its whole contents,
/// so listed objects inside it are not looked at again.
fn move_listed(objects: &mut [Object], set: &HashSet<Id>, dx: Length, dy: Length) {
    for object in objects {
        if set.contains(&object.id) {
            translate(object, dx, dy);
        } else if let Some(children) = object.children_mut() {
            move_listed(children, set, dx, dy);
        }
    }
}

/// Move an object (and everything inside it) by a distance (outside any command,
/// for example to draw it somewhere else for a moment).
pub fn translate_object(object: &mut Object, dx: Length, dy: Length) {
    translate(object, dx, dy);
}

/// Move an object (and everything inside it) by a distance.
pub(crate) fn translate(object: &mut Object, dx: Length, dy: Length) {
    let shift = |p: &mut Point| {
        p.x = p.x + dx;
        p.y = p.y + dy;
    };
    match &mut object.kind {
        ObjectKind::Group(g) => {
            for child in &mut g.children {
                translate(child, dx, dy);
            }
        }
        ObjectKind::Frame(f) => {
            f.x = f.x + dx;
            f.y = f.y + dy;
            for child in &mut f.children {
                translate(child, dx, dy);
            }
        }
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => {
            b.x = b.x + dx;
            b.y = b.y + dy;
        }
        ObjectKind::Text(t) => {
            t.x = t.x + dx;
            t.y = t.y + dy;
        }
        ObjectKind::Path(p) => {
            for segment in &mut p.segments {
                match segment {
                    Segment::Move { to } | Segment::Line { to } => shift(to),
                    Segment::Curve { c1, c2, to } => {
                        shift(c1);
                        shift(c2);
                        shift(to);
                    }
                    Segment::Close => {}
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::{BoxShape, Color, Style};

    /// The check every command must pass: applying it and then its reverse gives
    /// back exactly the starting document, and redoing gives exactly the changed one.
    pub(crate) fn assert_reversible(start: &Document, command: Command) {
        let mut doc = start.clone();
        let undo = command.apply(&mut doc).expect("command applies");
        let changed = doc.clone();
        assert_ne!(&changed, start, "the command changed nothing");
        let redo = undo.apply(&mut doc).expect("undo applies");
        assert_eq!(&doc, start, "undo did not restore the document");
        redo.apply(&mut doc).expect("redo applies");
        assert_eq!(doc, changed, "redo did not repeat the change");
    }

    fn ids(doc: &Document) -> (Id, Id, Id, Id, Id) {
        // Sample: rect, group(ellipse, triangle), line.
        let objects = &doc.pages[0].objects;
        let group = &objects[1];
        (
            objects[0].id,
            group.id,
            group.children()[0].id,
            group.children()[1].id,
            objects[2].id,
        )
    }

    fn new_rect(doc: &mut Document) -> Object {
        Object::new(
            doc.new_id(),
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: Length::from_mm(1.0),
                y: Length::from_mm(2.0),
                width: Length::from_mm(3.0),
                height: Length::from_mm(4.0),
                corner: crate::model::Corner::default(),
                style: Style::fill(Color { r: 1, g: 2, b: 3 }),
            }),
        )
    }

    fn rect_x(doc: &Document, id: Id) -> Length {
        match &doc.find_object(id).unwrap().kind {
            ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => b.x,
            other => panic!("not a box shape: {other:?}"),
        }
    }

    #[test]
    fn move_is_reversible() {
        let doc = Document::sample();
        let (rect, group, _, _, line) = ids(&doc);
        assert_reversible(
            &doc,
            Command::Move {
                ids: vec![rect, group, line],
                dx: Length::from_mm(1.0),
                dy: Length::from_mm(-0.5),
            },
        );
    }

    #[test]
    fn move_shifts_by_exactly_the_distance() {
        let mut doc = Document::sample();
        let (rect, _, _, _, _) = ids(&doc);
        let before = rect_x(&doc, rect);
        Command::Move {
            ids: vec![rect],
            dx: Length::from_mm(1.0),
            dy: Length::from_mm(0.0),
        }
        .apply(&mut doc)
        .unwrap();
        assert_eq!(rect_x(&doc, rect), before + Length::from_mm(1.0));
    }

    #[test]
    fn object_listed_with_its_group_moves_only_once() {
        let mut doc = Document::sample();
        let (_, group, ellipse, _, _) = ids(&doc);
        let before = rect_x(&doc, ellipse);
        let d = Length::from_mm(5.0);
        Command::Move {
            ids: vec![ellipse, group],
            dx: d,
            dy: d,
        }
        .apply(&mut doc)
        .unwrap();
        assert_eq!(rect_x(&doc, ellipse), before + d);
    }

    #[test]
    fn move_of_a_missing_object_changes_nothing() {
        let mut doc = Document::sample();
        let (rect, _, _, _, _) = ids(&doc);
        let missing = doc.new_id();
        let start = doc.clone();
        let err = Command::Move {
            ids: vec![rect, missing],
            dx: Length::from_mm(1.0),
            dy: Length::from_mm(1.0),
        }
        .apply(&mut doc)
        .unwrap_err();
        assert_eq!(err, EditError::NoSuchObject(missing));
        assert_eq!(doc, start);
    }

    #[test]
    fn insert_and_delete_are_reversible() {
        let mut doc = Document::sample();
        let (_, group, _, triangle, _) = ids(&doc);
        let page = doc.pages[0].id;
        let object = new_rect(&mut doc);
        assert_reversible(
            &doc,
            Command::Insert {
                parent: Parent::Group(group),
                index: 1,
                object: object.clone(),
            },
        );
        assert_reversible(
            &doc,
            Command::Insert {
                parent: Parent::Page(page),
                index: 0,
                object,
            },
        );
        assert_reversible(&doc, Command::Delete { id: triangle });
        assert_reversible(&doc, Command::Delete { id: group });
    }

    #[test]
    fn delete_then_undo_puts_the_object_back_in_its_place() {
        let mut doc = Document::sample();
        let (_, group, _, triangle, _) = ids(&doc);
        let undo = Command::Delete { id: triangle }.apply(&mut doc).unwrap();
        assert!(doc.find_object(triangle).is_none());
        assert!(matches!(
            undo,
            Command::Insert { parent: Parent::Group(g), index: 1, .. } if g == group
        ));
        undo.apply(&mut doc).unwrap();
        assert_eq!(locate(&doc, triangle), Some((Parent::Group(group), 1)));
    }

    #[test]
    fn insert_refuses_ids_in_use_or_not_handed_out() {
        let mut doc = Document::sample();
        let page = doc.pages[0].id;
        let existing = doc.pages[0].objects[0].clone();
        let start = doc.clone();
        let err = Command::Insert {
            parent: Parent::Page(page),
            index: 0,
            object: existing,
        }
        .apply(&mut doc)
        .unwrap_err();
        assert!(matches!(err, EditError::IdInUse(_)));

        let mut other = Document::sample();
        for _ in 0..10 {
            other.new_id();
        }
        let foreign = new_rect(&mut other);
        let err = Command::Insert {
            parent: Parent::Page(page),
            index: 0,
            object: foreign,
        }
        .apply(&mut doc)
        .unwrap_err();
        assert!(matches!(err, EditError::IdNotAllocated(_)));
        assert_eq!(doc, start);
    }

    #[test]
    fn insert_refuses_bad_places() {
        let mut doc = Document::sample();
        let (rect, _, _, _, _) = ids(&doc);
        let page = doc.pages[0].id;
        let object = new_rect(&mut doc);
        let start = doc.clone();
        let err = Command::Insert {
            parent: Parent::Page(page),
            index: 99,
            object: object.clone(),
        }
        .apply(&mut doc)
        .unwrap_err();
        assert_eq!(err, EditError::IndexOutOfRange { index: 99, len: 3 });
        // A rectangle is not a group, so nothing can go inside it.
        let err = Command::Insert {
            parent: Parent::Group(rect),
            index: 0,
            object,
        }
        .apply(&mut doc)
        .unwrap_err();
        assert_eq!(err, EditError::NoSuchParent(Parent::Group(rect)));
        assert_eq!(doc, start);
    }

    #[test]
    fn deleting_several_objects_is_one_reversible_step() {
        let doc = Document::sample();
        let (rect, _, ellipse, triangle, line) = ids(&doc);
        assert_reversible(
            &doc,
            Command::Batch(vec![
                Command::Delete { id: rect },
                Command::Delete { id: triangle },
                Command::Delete { id: ellipse },
                Command::Delete { id: line },
            ]),
        );
    }

    #[test]
    fn a_failing_batch_changes_nothing() {
        let mut doc = Document::sample();
        let (rect, _, _, _, _) = ids(&doc);
        let missing = doc.new_id();
        let start = doc.clone();
        let err = Command::Batch(vec![
            Command::Delete { id: rect },
            Command::Delete { id: missing },
        ])
        .apply(&mut doc)
        .unwrap_err();
        assert_eq!(err, EditError::NoSuchObject(missing));
        assert_eq!(doc, start);
    }

    #[test]
    fn replace_is_reversible_and_keeps_the_place() {
        let doc = Document::sample();
        let (_, group, _, triangle, _) = ids(&doc);
        let mut changed = doc.find_object(triangle).unwrap().clone();
        changed.name = Some("Roof".into());
        assert_reversible(&doc, Command::Replace { object: changed });
        let mut doc2 = doc.clone();
        let mut renamed = doc.find_object(triangle).unwrap().clone();
        renamed.name = Some("Roof".into());
        Command::Replace { object: renamed }.apply(&mut doc2).unwrap();
        assert_eq!(locate(&doc2, triangle), Some((Parent::Group(group), 1)));
    }

    #[test]
    fn replace_refuses_different_contents() {
        let mut doc = Document::sample();
        let (_, group, _, triangle, _) = ids(&doc);
        let mut g = doc.find_object(group).unwrap().clone();
        if let ObjectKind::Group(inner) = &mut g.kind {
            inner.children.retain(|c| c.id != triangle);
        }
        let start = doc.clone();
        let err = Command::Replace { object: g }.apply(&mut doc).unwrap_err();
        assert_eq!(err, EditError::ContentsDiffer(group));
        assert_eq!(doc, start);
    }

    #[test]
    fn changing_the_unit_is_reversible() {
        let doc = Document::sample();
        assert_reversible(&doc, Command::SetUnit { unit: crate::units::Unit::In });
        assert_reversible(&doc, Command::SetPpi { ppi: crate::units::Density::from_ppi(150.0) });
    }

    #[test]
    fn the_density_waits_until_the_document_holds_something() {
        use crate::units::{Density, Unit};
        let px = Unit::Px(Density::SCREEN);
        // Untouched: switching to px gives 72 per inch, nothing is decided.
        let mut empty = Document::new();
        empty.pages.push(Document::sample().pages[0].clone());
        empty.pages[0].objects.clear();
        Command::SetUnit { unit: px }.apply(&mut empty).unwrap();
        assert_eq!(empty.ppi, None);
        assert_eq!(empty.density(), Density::SCREEN);
        // With objects: switching keeps the old unit's density (300 from mm),
        // and undoing forgets it again.
        let mut doc = Document::sample();
        let before = doc.clone();
        let back = Command::SetUnit { unit: px }.apply(&mut doc).unwrap();
        assert_eq!(doc.ppi, Some(Density::PRINT));
        assert_eq!(doc.unit(), Unit::Px(Density::PRINT));
        back.apply(&mut doc).unwrap();
        assert_eq!(doc, before);
    }

    fn three_pages() -> Document {
        Document::sample_pages(3)
    }

    #[test]
    fn inserting_and_deleting_pages_is_reversible() {
        let mut doc = three_pages();
        let page = crate::pages::duplicate(&mut doc, 0);
        assert_reversible(&doc, Command::InsertPage { index: 1, page });
        let id = doc.pages[2].id;
        assert_reversible(&doc, Command::DeletePage { id });
    }

    #[test]
    fn a_duplicated_page_has_new_ids_and_the_same_objects() {
        let mut doc = three_pages();
        let page = crate::pages::duplicate(&mut doc, 0);
        assert_ne!(page.id, doc.pages[0].id);
        assert_ne!(page.objects[0].id, doc.pages[0].objects[0].id);
        assert_eq!(page.objects[0].kind, doc.pages[0].objects[0].kind);
        Command::InsertPage { index: 1, page }.apply(&mut doc).unwrap();
        doc.check_ids().unwrap();
    }

    #[test]
    fn a_page_cannot_be_inserted_twice() {
        let mut doc = three_pages();
        let page = doc.pages[0].clone();
        let err = Command::InsertPage { index: 0, page }.apply(&mut doc).unwrap_err();
        assert_eq!(err, EditError::IdInUse(doc.pages[0].id));
    }

    #[test]
    fn the_last_page_cannot_be_deleted() {
        let mut doc = Document::sample();
        let id = doc.pages[0].id;
        assert_eq!(Command::DeletePage { id }.apply(&mut doc), Err(EditError::LastPage));
    }

    #[test]
    fn moving_pages_is_reversible() {
        let doc = three_pages();
        let (first, last) = (doc.pages[0].id, doc.pages[2].id);
        assert_reversible(&doc, Command::MovePage { id: first, index: 2 });
        assert_reversible(&doc, Command::MovePage { id: last, index: 0 });
        let mut moved = doc.clone();
        Command::MovePage { id: first, index: 2 }.apply(&mut moved).unwrap();
        assert_eq!(moved.pages[2].id, first);
    }

    #[test]
    fn a_page_with_its_own_size_keeps_it_when_the_document_size_changes() {
        let mut doc = three_pages();
        let id = doc.pages[1].id;
        let a5 = Size::mm(148.0, 210.0);
        assert_reversible(&doc, Command::SetPageSize { id, size: Some(a5) });
        Command::SetPageSize { id, size: Some(a5) }.apply(&mut doc).unwrap();
        assert!(doc.pages[1].own_size);
        assert_eq!(doc.pages[1].size(), a5);

        let letter = Size {
            width: Length::from_inch(8.5),
            height: Length::from_inch(11.0),
        };
        assert_reversible(&doc, Command::SetDocumentPageSize { size: letter });
        Command::SetDocumentPageSize { size: letter }.apply(&mut doc).unwrap();
        assert_eq!(doc.pages[0].size(), letter);
        assert_eq!(doc.pages[1].size(), a5);
        assert_eq!(doc.pages[2].size(), letter);

        // Reset: the page follows the document size again.
        assert_reversible(&doc, Command::SetPageSize { id, size: None });
        Command::SetPageSize { id, size: None }.apply(&mut doc).unwrap();
        assert!(!doc.pages[1].own_size);
        assert_eq!(doc.pages[1].size(), letter);
    }

    #[test]
    fn page_sizes_must_be_above_zero() {
        let mut doc = three_pages();
        let zero = Size::mm(0.0, 10.0);
        let id = doc.pages[0].id;
        assert_eq!(
            Command::SetDocumentPageSize { size: zero }.apply(&mut doc),
            Err(EditError::BadPageSize)
        );
        assert_eq!(
            Command::SetPageSize { id, size: Some(zero) }.apply(&mut doc),
            Err(EditError::BadPageSize)
        );
    }

    #[test]
    fn a_new_page_following_the_document_must_have_its_size() {
        let mut doc = three_pages();
        let mut page = crate::pages::blank_like(&mut doc, 0);
        page.width = Length::from_mm(100.0);
        let id = page.id;
        assert_eq!(
            Command::InsertPage { index: 0, page }.apply(&mut doc),
            Err(EditError::PageSizeDiffers(id))
        );
    }

    #[test]
    fn switching_facing_pages_is_reversible() {
        assert_reversible(&three_pages(), Command::SetFacingPages { on: true });
    }

    #[test]
    fn margins_grid_bleed_and_guides_are_reversible() {
        let doc = three_pages();
        let id = doc.pages[1].id;
        let m = Margins::all(Length::from_mm(15.0));
        assert_reversible(&doc, Command::SetMargins { page: None, margins: Some(m) });
        assert_reversible(&doc, Command::SetMargins { page: Some(id), margins: Some(m) });
        let g = LayoutGrid { columns: 3, ..LayoutGrid::default() };
        assert_reversible(&doc, Command::SetGrid { page: None, grid: Some(g) });
        assert_reversible(&doc, Command::SetGrid { page: Some(id), grid: Some(g) });
        assert_reversible(&doc, Command::SetBleed { bleed: Margins::all(Length::from_mm(5.0)) });
        let guides = vec![Guide { vertical: true, at: Length::from_mm(50.0), spread: false, slant: None }];
        assert_reversible(&doc, Command::SetGuides { page: id, guides });
    }

    #[test]
    fn bad_settings_are_refused() {
        let mut doc = three_pages();
        let negative = Margins::all(Length::from_mm(-1.0));
        assert_eq!(Command::SetMargins { page: None, margins: Some(negative) }.apply(&mut doc), Err(EditError::BadSetting));
        assert_eq!(Command::SetMargins { page: None, margins: None }.apply(&mut doc), Err(EditError::BadSetting));
        assert_eq!(Command::SetBleed { bleed: negative }.apply(&mut doc), Err(EditError::BadSetting));
        let zero = LayoutGrid { columns: 0, ..LayoutGrid::default() };
        assert_eq!(Command::SetGrid { page: None, grid: Some(zero) }.apply(&mut doc), Err(EditError::BadSetting));
    }

    #[test]
    fn guide_grids_are_reversible() {
        use crate::model::{GridFit, GridPattern};
        let doc = three_pages();
        let grid = GuideGrid { pattern: GridPattern::Thirds, fit: GridFit::Page };
        assert_reversible(&doc, Command::SetGuideGrid { page: doc.pages[0].id, grid: Some(grid) });
    }
}
