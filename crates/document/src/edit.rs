//! Changes to a document that can be undone. Applying a command returns the
//! command that reverses it exactly, so undo and redo are the same operation.
//! A command that cannot be applied returns an error and leaves the document untouched.

use crate::model::{for_each_object, Document, Id, Object, ObjectKind, Point, Segment};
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
    SetUnit { unit: crate::units::Unit },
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
        }
    }
}

impl std::error::Error for EditError {}

impl Command {
    /// Apply the command and return the command that undoes it. Afterwards
    /// every auto layout frame is laid out again (positions inside them follow
    /// from their settings, so undo gives back exactly the same document).
    pub fn apply(self, doc: &mut Document) -> Result<Command, EditError> {
        let reverse = self.apply_inner(doc)?;
        crate::layout::relayout(doc);
        Ok(reverse)
    }

    fn apply_inner(self, doc: &mut Document) -> Result<Command, EditError> {
        match self {
            Command::Move { ids, dx, dy } => {
                if let Some(&missing) = ids.iter().find(|&&id| doc.find_object(id).is_none()) {
                    return Err(EditError::NoSuchObject(missing));
                }
                let set: HashSet<Id> = ids.iter().copied().collect();
                for page in &mut doc.pages {
                    move_listed(&mut page.objects, &set, dx, dy);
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
                let old = std::mem::replace(&mut doc.display_unit, unit);
                Ok(Command::SetUnit { unit: old })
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
    doc.pages
        .iter()
        .find_map(|page| locate_in(&page.objects, Parent::Page(page.id), id))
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

/// The list of objects of a page or a group.
fn children_mut(doc: &mut Document, parent: Parent) -> Option<&mut Vec<Object>> {
    match parent {
        Parent::Page(id) => doc
            .pages
            .iter_mut()
            .find(|p| p.id == id)
            .map(|p| &mut p.objects),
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
            ObjectKind::Rect(BoxShape {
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
    }
}
