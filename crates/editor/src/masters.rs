//! Master pages (Step 21): making one from a page, choosing a page's master,
//! detaching a page from its master and linking it again. Each action is one
//! command (one undo step).
//!
//! Owner's answers (20 Dec): a page shows its master's side for where it sits
//! (left/right); master objects lie behind the page's own and cannot be
//! clicked on pages; "Detach from master" gives the page copies of its
//! master's objects (each remembering the master object it came from) and no
//! master; linking it to a master again takes those copies away (changed or
//! not) and shows the master again; the page's other objects stay.

use document::edit::{Command, Parent};
use document::model::{Document, Id, Master, Object};
use document::pages::{self, Side};

/// A new master made from what the page at `index` shows (its master's
/// objects and its own), with the next free name ("A-Master" ...). In a
/// spread the left page fills the left side and the right page the right
/// side, and both pages use the new master; a page standing alone fills both
/// sides. The pages' own objects move into the master, so nothing looks
/// different. Also returns the new master's ID.
pub fn make_from_page(doc: &mut Document, index: usize) -> Option<(Command, Id)> {
    doc.pages.get(index)?;
    let spread: Vec<usize> = pages::spreads(doc).into_iter().find(|s| s.contains(&index))?;
    let shown = |doc: &Document, i: usize| -> Vec<Object> {
        doc.master_objects(i).iter().chain(&doc.pages[i].objects).cloned().collect()
    };
    let fresh = |doc: &mut Document, mut list: Vec<Object>| -> Vec<Object> {
        for o in &mut list {
            doc.renumber(o);
            o.from_master = None;
        }
        list
    };
    let (left, right) = if spread.len() == 2 {
        let (l, r) = (shown(doc, spread[0]), shown(doc, spread[1]));
        (fresh(doc, l), fresh(doc, r))
    } else {
        let one = shown(doc, index);
        (fresh(doc, one.clone()), fresh(doc, one))
    };
    let id = doc.new_id();
    let mut masters = doc.masters.clone();
    masters.push(Master { id, name: Master::next_name(&doc.masters), left, right });
    let mut commands = vec![Command::SetMasters { masters }];
    for &i in &spread {
        let page = &doc.pages[i];
        // Front first, so each delete leaves the others where they are.
        for o in page.objects.iter().rev() {
            commands.push(Command::Delete { id: o.id });
        }
        commands.push(Command::SetPageMaster { page: page.id, master: Some(id) });
    }
    Some((Command::Batch(commands), id))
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
    if page.master != master {
        commands.push(Command::SetPageMaster { page: page.id, master });
    }
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

/// "Detach from master": the page gets its own copies of the master objects
/// it shows (at the back, in the same order, each remembering the master
/// object it came from) and no longer uses a master.
pub fn detach(doc: &mut Document, index: usize) -> Option<Command> {
    let page = doc.pages.get(index)?;
    page.master?;
    let page_id = page.id;
    let originals = doc.master_objects(index).to_vec();
    let mut commands = Vec::new();
    for (at, original) in originals.iter().enumerate() {
        let mut copy = original.clone();
        doc.renumber(&mut copy);
        copy.from_master = Some(original.id);
        commands.push(Command::Insert { parent: Parent::Page(page_id), index: at, object: copy });
    }
    commands.push(Command::SetPageMaster { page: page_id, master: None });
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
        let (command, master) = make_from_page(&mut doc, 0).unwrap();
        history.execute(&mut doc, command).unwrap();
        // The object moved into the master, on both sides (no facing pages).
        assert!(doc.pages[0].objects.is_empty());
        assert_eq!(doc.pages[0].master, Some(master));
        assert_eq!(doc.master_objects(0).len(), 1);
        assert_eq!(doc.master(master).unwrap().name, "A-Master");
        assert_eq!(doc.master(master).unwrap().left.len(), 1);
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
        let source = doc.master(master).unwrap().right[0].id;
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
    fn with_facing_pages_each_side_comes_from_its_page_and_a_moved_page_takes_the_other_side() {
        let mut doc = three_pages();
        doc.facing_pages = true;
        // Pages 2 and 3 (index 1, 2) are a spread: left, right.
        let (a, b) = (square(&mut doc, 10.0), square(&mut doc, 100.0));
        doc.pages[1].objects.push(a);
        doc.pages[2].objects.push(b);
        let (command, master) = make_from_page(&mut doc, 2).unwrap();
        command.apply(&mut doc).unwrap();
        let m = doc.master(master).unwrap().clone();
        assert_eq!((m.left.len(), m.right.len()), (1, 1));
        assert_eq!(m.name, "A-Master");
        assert_eq!(doc.pages[1].master, Some(master));
        assert_eq!(doc.pages[2].master, Some(master));
        assert_eq!(side_of(&doc, 1), Side::Left);
        assert_eq!(doc.master_objects(1)[0].id, m.left[0].id);
        // Page 1 (right side alone) given the master shows the right side;
        // moved to be the third page it is a right page again, moved second
        // it is a left page and shows the left side.
        let c = set_master(&doc, 0, Some(master)).unwrap();
        c.apply(&mut doc).unwrap();
        assert_eq!(doc.master_objects(0)[0].id, m.right[0].id);
        let id = doc.pages[0].id;
        Command::MovePage { id, index: 1 }.apply(&mut doc).unwrap();
        assert_eq!(side_of(&doc, 1), Side::Left);
        assert_eq!(doc.master_objects(1)[0].id, m.left[0].id);
        // A second master gets the next letter.
        assert_eq!(Master::next_name(&doc.masters), "B-Master");
    }
}
