//! Grouping (Ctrl+G) and ungrouping (Ctrl+Shift+G). One undo step each.

use document::edit::{locate, Command, Parent};
use document::model::{Document, Group, Id, Object, ObjectKind};

/// Put the selected objects into a new group, where the top-most of them was.
/// They must all be in the same page or group. Returns the command and the
/// new group's ID.
pub fn group(doc: &mut Document, ids: &[Id]) -> Option<(Command, Id)> {
    let mut placed: Vec<(Parent, usize, Id)> = ids
        .iter()
        .filter_map(|id| locate(doc, *id).map(|(p, i)| (p, i, *id)))
        .collect();
    let parent = placed.first()?.0;
    if placed.len() < 2 || placed.iter().any(|(p, _, _)| *p != parent) {
        return None;
    }
    placed.sort_by_key(|(_, i, _)| *i);
    let children: Vec<Object> = placed
        .iter()
        .filter_map(|(_, _, id)| doc.find_object(*id).cloned())
        .collect();
    let top_index = placed.last()?.1;
    let count = placed.len();
    let group_id = doc.new_id();
    // Remove from the top down (so the other positions stay right), then put
    // the group where the top-most one was.
    let mut commands: Vec<Command> = placed
        .iter()
        .rev()
        .map(|(_, _, id)| Command::Delete { id: *id })
        .collect();
    commands.push(Command::Insert {
        parent,
        index: top_index + 1 - count,
        object: Object::new(group_id, ObjectKind::Group(Group { children, angle: 0, flip_x: false, flip_y: false })),
    });
    Some((Command::Batch(commands), group_id))
}

/// Replace each selected group with its contents, in the same place. Returns
/// the command and the IDs of everything that was inside (and of the selected
/// objects that were not groups).
pub fn ungroup(doc: &Document, ids: &[Id]) -> Option<(Command, Vec<Id>)> {
    let mut commands = Vec::new();
    let mut result = Vec::new();
    let mut scratch = doc.clone();
    for id in ids {
        let Some(object) = scratch.find_object(*id).cloned() else { continue };
        // Groups and frames are taken apart (a frame's box goes away).
        let children = match object.kind {
            ObjectKind::Group(g) => g.children,
            ObjectKind::Frame(f) => f.children,
            _ => {
                result.push(*id);
                continue;
            }
        };
        let Some((parent, index)) = locate(&scratch, *id) else { continue };
        let mut steps = vec![Command::Delete { id: *id }];
        for (k, child) in children.into_iter().enumerate() {
            result.push(child.id);
            steps.push(Command::Insert { parent, index: index + k, object: child });
        }
        let batch = Command::Batch(steps);
        batch.clone().apply(&mut scratch).ok()?;
        commands.push(batch);
    }
    (!commands.is_empty()).then_some((Command::Batch(commands), result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::history::History;

    /// Sample page: [rect, group(ellipse, triangle), curve].
    fn setup() -> (Document, Vec<Id>) {
        let doc = Document::sample();
        let o = &doc.pages[0].objects;
        let ids = vec![o[0].id, o[1].id, o[2].id];
        (doc, ids)
    }

    #[test]
    fn grouping_keeps_order_and_place_as_one_undo_step() {
        let (mut doc, ids) = setup();
        let start = doc.clone();
        let mut h = History::new();
        let (command, g) = group(&mut doc, &[ids[2], ids[0]]).unwrap();
        h.execute(&mut doc, command).unwrap();
        let page = &doc.pages[0].objects;
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].id, ids[1], "the old group stays at the back");
        assert_eq!(page[1].id, g, "the new group where the curve (top-most) was");
        let inside: Vec<Id> = page[1].children().iter().map(|o| o.id).collect();
        assert_eq!(inside, vec![ids[0], ids[2]], "stacking order kept");
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.pages, start.pages);
    }

    #[test]
    fn grouping_needs_two_objects_at_the_same_level() {
        let (mut doc, ids) = setup();
        assert!(group(&mut doc, &[ids[0]]).is_none());
        let ellipse = doc.pages[0].objects[1].children()[0].id;
        assert!(group(&mut doc, &[ids[0], ellipse]).is_none());
    }

    #[test]
    fn ungrouping_puts_the_contents_in_its_place() {
        let (mut doc, ids) = setup();
        let inner: Vec<Id> = doc.pages[0].objects[1].children().iter().map(|o| o.id).collect();
        let (command, result) = ungroup(&doc, &[ids[1]]).unwrap();
        command.apply(&mut doc).unwrap();
        let order: Vec<Id> = doc.pages[0].objects.iter().map(|o| o.id).collect();
        assert_eq!(order, vec![ids[0], inner[0], inner[1], ids[2]]);
        assert_eq!(result, inner);
        assert_eq!(doc.check_ids(), Ok(()));
    }
}
