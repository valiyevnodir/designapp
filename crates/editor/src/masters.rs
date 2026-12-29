//! Master pages (Step 21): making one from a page, choosing a page's master,
//! detaching a page from its master and linking it again; new, duplicate,
//! rename and delete (Step 21b). Each action is one
//! command (one undo step).
//!
//! Owner's answers (20 Dec): a page shows its master's side for where it sits
//! (left/right); master objects lie behind the page's own and cannot be
//! clicked on pages; "Detach from master" gives the page copies of its
//! master's objects (each remembering the master object it came from) and no
//! master; linking it to a master again takes those copies away (changed or
//! not) and shows the master again; the page's other objects stay.

use document::edit::{Command, Parent};
use document::model::{Document, Id, Master, Object, Page};
use document::pages::{self, Side};

/// A master side page: the document page size, these objects, and the
/// margins, columns and guide grid of the page it was made from.
fn side_from(doc: &mut Document, objects: Vec<Object>, like: Option<usize>) -> Page {
    let mut page = Page::blank(doc.new_id(), doc.page_size, objects);
    if let Some(i) = like {
        let master = doc.master_page(i).cloned();
        let p = &doc.pages[i];
        page.margins = p.margins.or(master.as_ref().and_then(|m| m.margins));
        page.grid = p.grid.or(master.as_ref().and_then(|m| m.grid));
        page.guide_grid = p.guide_grid.or(master.as_ref().and_then(|m| m.guide_grid));
        page.guides = master.map(|m| m.guides).unwrap_or_default();
    }
    page
}

/// A new master made from what the page at `index` shows (its master's
/// objects and its own), with the next free name ("A-Master" ...). In a
/// spread the left page fills the left side and the right page the right
/// side, and both pages use the new master; a page standing alone fills both
/// sides. The pages' own objects move into the master, so nothing looks
/// different. Also returns the new master's ID.
pub fn make_from_page(doc: &mut Document, index: usize, whole_spread: bool) -> Option<(Command, Id)> {
    doc.pages.get(index)?;
    let spread: Vec<usize> = pages::spreads(doc).into_iter().find(|s| s.contains(&index))?;
    // This page alone (Step 21b-3: a one-page master, shown on left and
    // right pages alike), or both pages of its spread.
    let two = whole_spread && spread.len() == 2;
    let linked: Vec<usize> = if two { spread.clone() } else { vec![index] };
    let shown = |doc: &Document, i: usize| -> Vec<Object> {
        doc.master_objects(i).iter().chain(&doc.pages[i].objects).cloned().collect()
    };
    let fresh = |doc: &mut Document, mut list: Vec<Object>| -> Vec<Object> {
        for o in &mut list {
            document::flow::separate(doc, o);
            doc.renumber(o);
            o.from_master = None;
        }
        list
    };
    let (left, right) = if two {
        let (l, r) = (shown(doc, spread[0]), shown(doc, spread[1]));
        let (l, r) = (fresh(doc, l), fresh(doc, r));
        (side_from(doc, l, Some(spread[0])), side_from(doc, r, Some(spread[1])))
    } else {
        let one = shown(doc, index);
        let one = fresh(doc, one);
        (side_from(doc, Vec::new(), Some(index)), side_from(doc, one, Some(index)))
    };
    let id = doc.new_id();
    let name = Master::next_name(&doc.masters);
    let mut commands = vec![Command::InsertMaster { index: doc.masters.len(), master: Master { id, name, left, right, one_page: !two, shows_left: false } }];
    for &i in &linked {
        let page = &doc.pages[i];
        // Front first, so each delete leaves the others where they are.
        for o in page.objects.iter().rev() {
            commands.push(Command::Delete { id: o.id });
        }
        commands.extend(clear_detached(page));
        commands.push(Command::SetPageMaster { page: page.id, master: Some(id) });
    }
    Some((Command::Batch(commands), id))
}

/// Whether the page lies in a spread of two pages (then a master can be
/// made from the whole spread).
pub fn in_two_page_spread(doc: &Document, index: usize) -> bool {
    pages::spreads(doc).into_iter().any(|s| s.len() == 2 && s.contains(&index))
}

/// A new empty master ("+" in the Masters list) with the next free name.
pub fn new_master(doc: &mut Document, one_page: bool) -> (Command, Id) {
    let (left, right) = (side_from(doc, Vec::new(), None), side_from(doc, Vec::new(), None));
    let id = doc.new_id();
    let name = Master::next_name(&doc.masters);
    (Command::InsertMaster { index: doc.masters.len(), master: Master { id, name, left, right, one_page, shows_left: false } }, id)
}

/// A copy of a master (everything with new IDs), right after it.
pub fn duplicate(doc: &mut Document, id: Id) -> Option<(Command, Id)> {
    let saved = doc.saved_form().into_owned();
    let index = saved.masters.iter().position(|m| m.id == id)?;
    let mut copy = saved.masters[index].clone();
    copy.id = doc.new_id();
    for side in [&mut copy.left, &mut copy.right] {
        side.id = doc.new_id();
        for o in &mut side.objects {
            doc.renumber(o);
        }
    }
    copy.name = Master::next_name(&saved.masters);
    let new = copy.id;
    Some((Command::InsertMaster { index: index + 1, master: copy }, new))
}

/// What a master's sides become (Step 21b-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sides {
    /// Two pages: the missing side added (the one kept from before, or,
    /// when it has nothing, a copy of the shown side, so nothing changes
    /// until it is edited).
    Two,
    /// One page showing the left side; the right side stays, unused.
    KeepLeft,
    /// One page showing the right side; the left side stays, unused.
    KeepRight,
}

/// Turn a master into two pages or one (keeping either side). Nothing is
/// ever lost: the unused side stays in the master (and in the file).
pub fn set_sides(doc: &mut Document, id: Id, sides: Sides) -> Option<Command> {
    let saved = doc.saved_form().into_owned();
    let m = saved.master(id)?;
    let (mut left, mut right) = (m.left.clone(), m.right.clone());
    let (one_page, shows_left) = match sides {
        Sides::Two if m.one_page => {
            let (shown, hidden) = if m.shows_left { (&m.left, &mut right) } else { (&m.right, &mut left) };
            if hidden.objects.is_empty() {
                hidden.objects = shown.objects.clone();
                for o in &mut hidden.objects {
                    doc.renumber(o);
                }
                hidden.margins = hidden.margins.or(shown.margins);
                hidden.grid = hidden.grid.or(shown.grid);
                if hidden.guides.is_empty() {
                    hidden.guides = shown.guides.clone();
                }
                hidden.guide_grid = hidden.guide_grid.or(shown.guide_grid);
            } else {
                // Automatic page numbers belong to the whole master.
                hidden.objects.retain(|o| o.auto_number.is_none());
                for o in shown.objects.iter().filter(|o| o.auto_number.is_some()) {
                    let mut o = o.clone();
                    doc.renumber(&mut o);
                    hidden.objects.push(o);
                }
            }
            (false, false)
        }
        Sides::KeepLeft if !m.one_page => (true, true),
        Sides::KeepRight if !m.one_page => (true, false),
        _ => return None,
    };
    Some(Command::SetMasterSides { id, one_page, shows_left, left: Box::new(left), right: Box::new(right) })
}

/// Rename a master; None when the name is empty or another master has it.
pub fn rename(doc: &Document, id: Id, name: &str) -> Option<Command> {
    let name = name.trim();
    let current = doc.master(id)?;
    if name.is_empty() || name == current.name || doc.masters.iter().any(|m| m.id != id && m.name == name) {
        return None;
    }
    Some(Command::RenameMaster { id, name: name.to_string() })
}

/// The pages (indices) that use a master.
pub fn users(doc: &Document, id: Id) -> Vec<usize> {
    let pages = doc.editing.as_ref().map_or(&doc.pages, |e| &e.pages);
    pages.iter().enumerate().filter(|(_, p)| p.master == Some(id)).map(|(i, _)| i).collect()
}

/// How many pages of the whole file (every item) use a master.
pub fn users_everywhere(doc: &Document, id: Id) -> usize {
    doc.items().flat_map(|(_, pages, _)| pages).filter(|p| p.master == Some(id)).count()
}

/// Delete a master. `keep` = the pages using it detach first (they keep its
/// objects as their own); otherwise they simply lose its objects (Ctrl+Z
/// brings everything back). One undo step.
pub fn delete(doc: &mut Document, id: Id, keep: bool) -> Option<Command> {
    // Only with the pages shown (leave the master's editing first).
    if doc.editing.is_some() {
        return None;
    }
    doc.master(id)?;
    let mut commands = Vec::new();
    for i in users(doc, id) {
        if keep {
            commands.push(detach(doc, i)?);
        } else {
            commands.extend(clear_detached(&doc.pages[i]));
            commands.push(Command::SetPageMaster { page: doc.pages[i].id, master: None });
        }
    }
    // The pages of the other items using it, the same way.
    let home = doc.place;
    for item in (0..doc.item_count()).filter(|&i| i != home) {
        doc.activate(item);
        let mut there = Vec::new();
        for i in users(doc, id) {
            if keep {
                there.extend(detach(doc, i));
            } else {
                there.extend(clear_detached(&doc.pages[i]));
                there.push(Command::SetPageMaster { page: doc.pages[i].id, master: None });
            }
        }
        if !there.is_empty() {
            commands.push(Command::InItem { item: doc.item.id, command: Box::new(Command::Batch(there)) });
        }
    }
    doc.activate(home);
    commands.push(Command::DeleteMaster { id });
    Some(Command::Batch(commands))
}

/// Detach every page using a master (they keep its objects as their own).
pub fn detach_all(doc: &mut Document, id: Id) -> Option<Command> {
    if doc.editing.is_some() {
        return None;
    }
    let commands: Vec<Command> = users(doc, id).into_iter().filter_map(|i| detach(doc, i)).collect();
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

/// The page at `index` uses `master` (None: no master). Linking to a master
/// takes away the page's copies of master objects ("Detach from master").
pub fn set_master(doc: &Document, index: usize, master: Option<Id>) -> Option<Command> {
    let page = doc.pages.get(index)?;
    if master.is_some_and(|m| doc.master(m).is_none()) {
        return None;
    }
    let mut commands = Vec::new();
    if master.is_some() {
        for o in page.objects.iter().rev().filter(|o| o.from_master.is_some()) {
            commands.push(Command::Delete { id: o.id });
        }
    }
    commands.extend(clear_detached(page));
    if page.master != master {
        commands.push(Command::SetPageMaster { page: page.id, master });
    }
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

/// Every page uses `master` ("Apply to all pages"), also pages that used
/// another one. Pages already using it stay exactly as they are (with the
/// objects they detached). Works while a master is edited too.
pub fn apply_to_all(doc: &Document, master: Id) -> Option<Command> {
    let saved = doc.saved_form();
    let commands: Vec<Command> =
        (0..saved.pages.len()).filter(|&i| saved.pages[i].master != Some(master)).filter_map(|i| set_master(&saved, i, Some(master))).collect();
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

/// Shows every master object on the page again (its list of detached ones
/// emptied), when there is anything to empty.
fn clear_detached(page: &Page) -> Option<Command> {
    (!page.detached.is_empty()).then(|| Command::SetDetached { page: page.id, ids: Vec::new() })
}

/// The master object (top level of the master side) under a point of the
/// page at `index`, among those the page shows.
pub fn master_object_at(doc: &Document, index: usize, at: (f64, f64), tolerance: f64) -> Option<Id> {
    let shown = doc.master_objects(index);
    crate::hit::top_most(&shown, at.0, at.1, tolerance).map(|o| o.id)
}

/// "Detach from master" on ONE master object (Step 21b-2, owner: completely
/// separate, like Figma's detach): the page gets its own copy (behind its
/// other objects, after the copies of master objects below it), remembering
/// where it came from, and no longer shows the master's. Also returns the
/// copy's ID (to select it).
pub fn detach_object(doc: &mut Document, index: usize, id: Id) -> Option<(Command, Id)> {
    let page = doc.pages.get(index)?.clone();
    let side = doc.master_page(index)?.clone();
    let at = side.objects.iter().position(|o| o.id == id)?;
    if page.detached.contains(&id) {
        return None;
    }
    let below: Vec<Id> = side.objects[..at].iter().map(|o| o.id).collect();
    let place = page.objects.iter().rposition(|o| o.from_master.is_some_and(|m| below.contains(&m))).map_or(0, |i| i + 1);
    // As this page shows it (a page number may sit on the other edge).
    let mut copy = doc.master_objects(index).iter().find(|o| o.id == id)?.clone();
    doc.renumber(&mut copy);
    copy.from_master = Some(id);
    copy.auto_number = None;
    let new = copy.id;
    let mut ids = page.detached.clone();
    ids.push(id);
    let commands = vec![
        Command::Insert { parent: Parent::Page(page.id), index: place, object: copy },
        Command::SetDetached { page: page.id, ids },
    ];
    Some((Command::Batch(commands), new))
}

/// "Back to master" on a page's own copy of a master object it detached:
/// the copy goes (changed or not) and the master's object shows again.
pub fn back_to_master(doc: &Document, index: usize, copy: Id) -> Option<Command> {
    let page = doc.pages.get(index)?;
    let source = page.objects.iter().find(|o| o.id == copy)?.from_master?;
    if !page.detached.contains(&source) || !doc.master_page(index)?.objects.iter().any(|o| o.id == source) {
        return None;
    }
    let ids = page.detached.iter().copied().filter(|&d| d != source).collect();
    Some(Command::Batch(vec![Command::Delete { id: copy }, Command::SetDetached { page: page.id, ids }]))
}

/// "Detach from master": the page gets its own copies of the master objects
/// it shows (at the back, in the same order, each remembering the master
/// object it came from), the master's margins, columns and guide grid where
/// it has none of its own, and its guides; it no longer uses a master.
pub fn detach(doc: &mut Document, index: usize) -> Option<Command> {
    let page = doc.pages.get(index)?;
    page.master?;
    let page = page.clone();
    let side = doc.master_page(index)?.clone();
    let mut commands: Vec<Command> = clear_detached(&page).into_iter().collect();
    let shown: Vec<Object> = doc.master_objects(index).into_owned();
    for (at, original) in shown.iter().enumerate() {
        let mut copy = original.clone();
        doc.renumber(&mut copy);
        copy.from_master = Some(original.id);
        copy.auto_number = None;
        commands.push(Command::Insert { parent: Parent::Page(page.id), index: at, object: copy });
    }
    if page.margins.is_none() && side.margins.is_some() {
        commands.push(Command::SetMargins { page: Some(page.id), margins: side.margins });
    }
    if page.grid.is_none() && side.grid.is_some() {
        commands.push(Command::SetGrid { page: Some(page.id), grid: side.grid });
    }
    if page.guide_grid.is_none() && side.guide_grid.is_some() {
        commands.push(Command::SetGuideGrid { page: page.id, grid: side.guide_grid });
    }
    if !side.guides.is_empty() {
        let guides = page.guides.iter().chain(&side.guides).cloned().collect();
        commands.push(Command::SetGuides { page: page.id, guides });
    }
    commands.push(Command::SetPageMaster { page: page.id, master: None });
    Some(Command::Batch(commands))
}

/// Which side of its master the page at `index` shows.
pub fn side_of(doc: &Document, index: usize) -> Side {
    pages::side(doc, index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::history::History;
    use document::model::{BoxShape, ObjectKind, Style};
    use document::units::Length;

    fn square(doc: &mut Document, x: f64) -> Object {
        let id = doc.new_id();
        Object::new(id, ObjectKind::Rect(BoxShape {
            x: Length::from_mm(x),
            y: Length::from_mm(10.0),
            width: Length::from_mm(20.0),
            height: Length::from_mm(20.0),
            style: Style::fill(document::model::Color { r: 200, g: 200, b: 200 }),
            corner: Default::default(),
            turn: Default::default(),
        }))
    }

    fn three_pages() -> Document {
        let mut doc = Document::new();
        let size = doc.page_size;
        for _ in 0..3 {
            doc.add_page(size.width, size.height);
        }
        doc
    }

    #[test]
    fn a_master_made_from_a_page_looks_the_same_and_detach_and_link_go_back_and_forth() {
        let mut doc = three_pages();
        let s = square(&mut doc, 10.0);
        doc.pages[0].objects.push(s);
        let mut history = History::default();
        let (command, master) = make_from_page(&mut doc, 0, true).unwrap();
        history.execute(&mut doc, command).unwrap();
        // The object moved into the master, a one-page master (a page alone).
        assert!(doc.pages[0].objects.is_empty());
        assert_eq!(doc.pages[0].master, Some(master));
        assert_eq!(doc.master_objects(0).len(), 1);
        assert_eq!(doc.master(master).unwrap().name, "A-Master");
        assert!(doc.master(master).unwrap().one_page);
        assert_eq!(doc.master(master).unwrap().right.objects.len(), 1);
        // Another page takes it.
        let c = set_master(&doc, 2, Some(master)).unwrap();
        history.execute(&mut doc, c).unwrap();
        assert_eq!(doc.master_objects(2).len(), 1);
        // Detach: the page's own copy, remembering where it came from.
        let page_own = square(&mut doc, 50.0);
        doc.pages[2].objects.push(page_own);
        let c = detach(&mut doc, 2).unwrap();
        history.execute(&mut doc, c).unwrap();
        assert_eq!(doc.pages[2].master, None);
        assert_eq!(doc.pages[2].objects.len(), 2);
        let source = doc.master(master).unwrap().right.objects[0].id;
        assert_eq!(doc.pages[2].objects[0].from_master, Some(source));
        // Link again: the copy goes, the page's own object stays.
        let c = set_master(&doc, 2, Some(master)).unwrap();
        history.execute(&mut doc, c).unwrap();
        assert_eq!(doc.pages[2].objects.len(), 1);
        assert_eq!(doc.pages[2].objects[0].from_master, None);
        assert_eq!(doc.pages[2].master, Some(master));
        // Undo all the way back.
        while history.can_undo() {
            history.undo(&mut doc).unwrap();
        }
        assert!(doc.masters.is_empty());
        assert_eq!(doc.pages[0].objects.len(), 1);
        assert_eq!(doc.pages[2].objects.len(), 1);
    }

    #[test]
    fn a_master_is_applied_to_all_pages_in_one_step() {
        let mut doc = three_pages();
        let mut history = History::default();
        let (c, a) = new_master(&mut doc, true);
        history.execute(&mut doc, c).unwrap();
        let (c, b) = new_master(&mut doc, true);
        history.execute(&mut doc, c).unwrap();
        for (i, m) in [(0, a), (1, b)] {
            let c = set_master(&doc, i, Some(m)).unwrap();
            history.execute(&mut doc, c).unwrap();
        }
        // While the master is being edited (its page is shown).
        assert!(doc.start_editing(a));
        let c = apply_to_all(&doc, a).unwrap();
        history.execute(&mut doc, c).unwrap();
        assert!(doc.editing.is_some());
        assert_eq!(users(&doc, a), [0, 1, 2]);
        assert!(apply_to_all(&doc, a).is_none());
        // One undo step brings the other masters back.
        history.undo(&mut doc).unwrap();
        assert_eq!((users(&doc, a), users(&doc, b)), (vec![0], vec![1]));
    }

    #[test]
    fn a_one_page_master_shows_the_same_on_left_and_right_pages() {
        let mut doc = three_pages();
        doc.facing_pages = true;
        let a = square(&mut doc, 10.0);
        doc.pages[1].objects.push(a);
        // From page 2 (a left page) alone: only that page uses it.
        let (command, master) = make_from_page(&mut doc, 1, false).unwrap();
        command.apply(&mut doc).unwrap();
        let m = doc.master(master).unwrap().clone();
        assert!(m.one_page);
        assert_eq!((m.left.objects.len(), m.right.objects.len()), (0, 1));
        assert_eq!(doc.pages[1].master, Some(master));
        assert_eq!(doc.pages[2].master, None);
        assert_eq!(doc.master_objects(1)[0].id, m.right.objects[0].id);
        // On a right page it looks the same.
        set_master(&doc, 2, Some(master)).unwrap().apply(&mut doc).unwrap();
        assert_eq!(side_of(&doc, 2), Side::Right);
        assert_eq!(doc.master_objects(2)[0].id, m.right.objects[0].id);
        // Editing shows its one side only; it survives saving.
        assert!(doc.start_editing(master));
        assert_eq!(doc.pages.len(), 1);
        doc.leave_editing();
        let bytes = document::pdf::to_pdf_bytes(&doc).unwrap();
        let back = document::load::from_pdf_bytes(&bytes).unwrap();
        assert!(back.master(master).unwrap().one_page);
    }

    #[test]
    fn a_second_side_is_added_as_a_copy_and_either_side_can_be_kept_and_saved() {
        let mut doc = three_pages();
        doc.facing_pages = true;
        let (c, master) = new_master(&mut doc, true);
        c.apply(&mut doc).unwrap();
        let a = square(&mut doc, 10.0);
        doc.masters[0].right.objects.push(a);
        // Added: a copy of the right side (new IDs), so pages look the same.
        set_sides(&mut doc, master, Sides::Two).unwrap().apply(&mut doc).unwrap();
        let m = doc.master(master).unwrap().clone();
        assert!(!m.one_page);
        assert_eq!(m.left.objects.len(), 1);
        assert_ne!(m.left.objects[0].id, m.right.objects[0].id);
        doc.check_ids().unwrap();
        // The left side edited, then one page keeping the LEFT side: every
        // page (left or right) shows it; the right side stays unused.
        let b = square(&mut doc, 50.0);
        doc.masters[0].left.objects.push(b);
        set_sides(&mut doc, master, Sides::KeepLeft).unwrap().apply(&mut doc).unwrap();
        set_master(&doc, 2, Some(master)).unwrap().apply(&mut doc).unwrap();
        assert_eq!(side_of(&doc, 2), Side::Right);
        assert_eq!(doc.master_objects(2).len(), 2);
        assert!(doc.start_editing(master));
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.pages[0].objects.len(), 2);
        doc.leave_editing();
        // Saved and read back (another session, another computer): the
        // unused side is in the file and comes back when added again.
        let bytes = document::pdf::to_pdf_bytes(&doc).unwrap();
        let mut back = document::load::from_pdf_bytes(&bytes).unwrap();
        let m = back.master(master).unwrap();
        assert!(m.one_page && m.shows_left);
        assert_eq!((m.left.objects.len(), m.right.objects.len()), (2, 1));
        set_sides(&mut back, master, Sides::Two).unwrap().apply(&mut back).unwrap();
        let m = back.master(master).unwrap();
        assert_eq!((m.left.objects.len(), m.right.objects.len()), (2, 1));
        assert!(set_sides(&mut back, master, Sides::Two).is_none());
    }

    #[test]
    fn with_facing_pages_each_side_comes_from_its_page_and_a_moved_page_takes_the_other_side() {
        let mut doc = three_pages();
        doc.facing_pages = true;
        // Pages 2 and 3 (index 1, 2) are a spread: left, right.
        let (a, b) = (square(&mut doc, 10.0), square(&mut doc, 100.0));
        doc.pages[1].objects.push(a);
        doc.pages[2].objects.push(b);
        let (command, master) = make_from_page(&mut doc, 2, true).unwrap();
        command.apply(&mut doc).unwrap();
        let m = doc.master(master).unwrap().clone();
        assert_eq!((m.left.objects.len(), m.right.objects.len()), (1, 1));
        assert_eq!(m.name, "A-Master");
        assert_eq!(doc.pages[1].master, Some(master));
        assert_eq!(doc.pages[2].master, Some(master));
        assert_eq!(side_of(&doc, 1), Side::Left);
        assert_eq!(doc.master_objects(1)[0].id, m.left.objects[0].id);
        // Page 1 (right side alone) given the master shows the right side;
        // moved to be the third page it is a right page again, moved second
        // it is a left page and shows the left side.
        let c = set_master(&doc, 0, Some(master)).unwrap();
        c.apply(&mut doc).unwrap();
        assert_eq!(doc.master_objects(0)[0].id, m.right.objects[0].id);
        let id = doc.pages[0].id;
        Command::MovePage { id, index: 1 }.apply(&mut doc).unwrap();
        assert_eq!(side_of(&doc, 1), Side::Left);
        assert_eq!(doc.master_objects(1)[0].id, m.left.objects[0].id);
        // A second master gets the next letter.
        assert_eq!(Master::next_name(&doc.masters), "B-Master");
    }

    #[test]
    fn margins_typed_while_editing_a_master_are_the_masters_and_its_pages_show_them() {
        let mut doc = three_pages();
        let mut history = History::default();
        let (c, master) = new_master(&mut doc, false);
        history.execute(&mut doc, c).unwrap();
        let c = set_master(&doc, 0, Some(master)).unwrap();
        history.execute(&mut doc, c).unwrap();
        let document_margins = doc.margins;
        // Typed into the master's side (the panel targets it while editing).
        assert!(doc.start_editing(master));
        let c = crate::pagesize::margin_command(&doc, Some(0), 0, Length::from_mm(30.0), false).unwrap();
        history.execute(&mut doc, c).unwrap();
        doc.leave_editing();
        // The document's margins are untouched; page 1 follows the master,
        // page 2 (no master) the document.
        assert_eq!(doc.margins, document_margins);
        assert_eq!(crate::pagesize::info(&doc, 0).unwrap().margins.top, Length::from_mm(30.0));
        assert_eq!(document::aids::margins_of(&doc, 0).top, Length::from_mm(30.0));
        assert_eq!(document::aids::margins_of(&doc, 1), document_margins);
    }

    #[test]
    fn a_master_is_edited_as_pages_and_undo_and_saving_work_in_both_views() {
        let mut doc = three_pages();
        doc.facing_pages = true;
        let mut history = History::default();
        let (c, master) = new_master(&mut doc, false);
        history.execute(&mut doc, c).unwrap();
        let c = set_master(&doc, 1, Some(master)).unwrap();
        history.execute(&mut doc, c).unwrap();
        // Editing: the master's two sides are the pages, as one spread.
        assert!(doc.start_editing(master));
        assert_eq!(doc.pages.len(), 2);
        assert_eq!(pages::spreads(&doc), vec![vec![0, 1]]);
        assert_eq!(side_of(&doc, 0), Side::Left);
        let left = doc.pages[0].id;
        let s = square(&mut doc, 10.0);
        history.execute(&mut doc, Command::Insert { parent: Parent::Page(left), index: 0, object: s }).unwrap();
        let margins = document::model::Margins::all(Length::from_mm(20.0));
        history.execute(&mut doc, Command::SetMargins { page: Some(left), margins: Some(margins) }).unwrap();
        assert_eq!(doc.pages[0].objects.len(), 1);
        // Saved: the pages, with the master holding the square.
        let saved = doc.saved_form().into_owned();
        assert_eq!(saved.pages.len(), 3);
        assert!(saved.editing.is_none());
        assert_eq!(saved.master(master).unwrap().left.objects.len(), 1);
        // Page 2 (left side) shows it and takes the master's margins.
        assert_eq!(saved.master_objects(1).len(), 1);
        assert_eq!(document::aids::margins_of(&saved, 1), margins);
        // Back to the pages; undo still works on the master's side.
        doc.leave_editing();
        assert_eq!(doc, saved);
        history.undo(&mut doc).unwrap();
        history.undo(&mut doc).unwrap();
        assert!(doc.master_objects(1).is_empty());
        // Rename, duplicate, delete keeping the look.
        let c = rename(&doc, master, "Chapter").unwrap();
        history.execute(&mut doc, c).unwrap();
        assert!(rename(&doc, master, " ").is_none());
        let (c, copy) = duplicate(&mut doc, master).unwrap();
        history.execute(&mut doc, c).unwrap();
        assert_eq!(doc.masters.len(), 2);
        assert_ne!(doc.master(copy).unwrap().left.id, doc.master(master).unwrap().left.id);
        let s = square(&mut doc, 30.0);
        let right = doc.master(master).unwrap().left.id;
        history.execute(&mut doc, Command::Insert { parent: Parent::Page(right), index: 0, object: s }).unwrap();
        let c = delete(&mut doc, master, true).unwrap();
        history.execute(&mut doc, c).unwrap();
        assert!(doc.master(master).is_none());
        assert_eq!(doc.pages[1].master, None);
        assert_eq!(doc.pages[1].objects.len(), 1);
        history.undo(&mut doc).unwrap();
        assert_eq!(doc.pages[1].master, Some(master));
        assert!(doc.pages[1].objects.is_empty());
        let c = delete(&mut doc, master, false).unwrap();
        history.execute(&mut doc, c).unwrap();
        assert!(doc.pages[1].objects.is_empty());
    }

    #[test]
    fn one_master_object_detaches_on_one_page_and_comes_back() {
        let mut doc = three_pages();
        let (a, b) = (square(&mut doc, 10.0), square(&mut doc, 60.0));
        doc.pages[0].objects.extend([a, b]);
        let mut history = History::default();
        let (c, master) = make_from_page(&mut doc, 0, true).unwrap();
        history.execute(&mut doc, c).unwrap();
        let c = set_master(&doc, 1, Some(master)).unwrap();
        history.execute(&mut doc, c).unwrap();
        let first = doc.master_objects(1)[0].id;
        // A press on the first square finds the master object under it.
        assert_eq!(master_object_at(&doc, 1, (20.0 / 25.4 * 72.0, 20.0 / 25.4 * 72.0), 1.0), Some(first));
        let (c, copy) = detach_object(&mut doc, 1, first).unwrap();
        history.execute(&mut doc, c).unwrap();
        // Page 2 shows its own copy and only the other master object;
        // page 1 still shows both.
        assert_eq!(doc.pages[1].objects[0].id, copy);
        assert_eq!(doc.pages[1].objects[0].from_master, Some(first));
        assert_eq!(doc.master_objects(1).len(), 1);
        assert_eq!(doc.master_objects(0).len(), 2);
        assert!(detach_object(&mut doc, 1, first).is_none());
        // The PDF draws page 2's master part apart from page 1's.
        let saved = doc.saved_form().into_owned();
        let bytes = document::pdf::to_pdf_bytes(&saved).unwrap();
        let back = document::load::from_pdf_bytes(&bytes).unwrap();
        assert_eq!(back.pages[1].detached, vec![first]);
        // Back to master: the copy goes, the master's square shows again.
        let c = back_to_master(&doc, 1, copy).unwrap();
        history.execute(&mut doc, c).unwrap();
        assert!(doc.pages[1].objects.is_empty());
        assert_eq!(doc.master_objects(1).len(), 2);
        history.undo(&mut doc).unwrap();
        assert_eq!(doc.master_objects(1).len(), 1);
        // Linking the page again shows everything and drops the copy.
        let c = set_master(&doc, 1, Some(master)).unwrap();
        history.execute(&mut doc, c).unwrap();
        assert!(doc.pages[1].objects.is_empty());
        assert!(doc.pages[1].detached.is_empty());
        assert_eq!(doc.master_objects(1).len(), 2);
    }
}
