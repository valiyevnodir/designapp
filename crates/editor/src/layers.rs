//! The layers list under each page (like Figma's layers): one row per
//! object, the top-most first, groups and frames opening up to show their
//! contents. Only what to show and the rename command; no UI code.

use document::edit::{locate, Command, Parent};
use document::model::{for_each_object, Document, Id, Object, ObjectKind, Page, Segment};
use std::collections::HashSet;

/// One row of the layers list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerRow {
    pub id: Id,
    /// 0 = directly on the page, 1 = inside a group or frame, ...
    pub depth: usize,
    pub icon: &'static str,
    /// The object's own name, or its type ("Rectangle").
    pub name: String,
    /// A group or frame with contents (it can open up).
    pub has_children: bool,
    /// A group or frame (things can be dropped into it, also when empty).
    pub holder: bool,
    /// Its contents are shown below it.
    pub open: bool,
    pub selected: bool,
}

/// What an object is called when it has no name of its own.
pub fn type_name(kind: &ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Rect(r) if r.style.image.is_some() => "Image",
        ObjectKind::Rect(_) => "Rectangle",
        ObjectKind::Ellipse(_) => "Ellipse",
        ObjectKind::Path(p) if p.segments.iter().any(|s| matches!(s, Segment::Close)) => "Shape",
        ObjectKind::Path(_) => "Line",
        ObjectKind::Group(_) => "Group",
        ObjectKind::Frame(f) if f.layout.is_some() => "Auto layout",
        ObjectKind::Frame(_) => "Frame",
        ObjectKind::Text(_) => "Text",
    }
}

/// The name shown for an object: its own name; for text without one, the
/// start of its text (like Figma); otherwise its type.
pub fn shown_name(object: &Object) -> String {
    if let Some(name) = &object.name {
        return name.clone();
    }
    if let ObjectKind::Text(t) = &object.kind {
        // The text of a frame before it goes on here (Step 22).
        if t.flow.placed().is_some_and(|p| p.linked && p.head != object.id) {
            return "Text (continued)".to_string();
        }
        // Page numbers and counts read as "#" (the same text shows other
        // numbers on other pages).
        let line = t.story.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        if !line.is_empty() {
            let short: String = line.chars().take(40).collect();
            let mut short = short.replace([document::text::PAGE_NUMBER, document::text::PAGE_COUNT], "#");
            if line.chars().count() > 40 {
                short.push('\u{2026}');
            }
            return short;
        }
    }
    type_name(&object.kind).to_string()
}

/// A small sign for the object's type.
pub fn icon(kind: &ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Rect(_) => "\u{25A1}",                                                        // □
        ObjectKind::Ellipse(_) => "\u{25CB}",                                                     // ○
        ObjectKind::Path(p) if p.segments.iter().any(|s| matches!(s, Segment::Close)) => "\u{2B20}", // ⬠
        ObjectKind::Path(_) => "\u{2571}",                                                        // ╱
        ObjectKind::Group(_) => "\u{25A3}",                                                       // ▣
        ObjectKind::Frame(f) if f.layout.is_some() => "\u{25A5}",                                 // ▥
        ObjectKind::Frame(_) => "\u{25A4}",                                                       // ▤
        ObjectKind::Text(_) => "T",
    }
}

/// The rows for a page: the top-most object first (the one drawn in front),
/// the contents of open groups and frames right below them, indented.
pub fn rows(page: &Page, open: &HashSet<Id>, selected: &[Id]) -> Vec<LayerRow> {
    let mut out = Vec::new();
    add_rows(&page.objects, 0, open, selected, &mut out);
    out
}

fn add_rows(objects: &[Object], depth: usize, open: &HashSet<Id>, selected: &[Id], out: &mut Vec<LayerRow>) {
    for object in objects.iter().rev() {
        let children = object.children();
        let is_open = !children.is_empty() && open.contains(&object.id);
        out.push(LayerRow {
            id: object.id,
            depth,
            icon: icon(&object.kind),
            name: shown_name(object),
            has_children: !children.is_empty(),
            holder: matches!(object.kind, ObjectKind::Group(_) | ObjectKind::Frame(_)),
            open: is_open,
            selected: selected.contains(&object.id),
        });
        if is_open {
            add_rows(children, depth + 1, open, selected, out);
        }
    }
}

/// The groups and frames an object is inside, innermost first.
pub fn ancestors(doc: &Document, id: Id) -> Vec<Id> {
    let mut out = Vec::new();
    let mut at = id;
    while let Some((Parent::Group(parent), _)) = locate(doc, at) {
        out.push(parent);
        at = parent;
    }
    out
}

/// Locked, or inside a locked group or frame (Step 17a): it cannot be
/// clicked, box-selected, moved, resized or turned on the page.
pub fn is_locked(doc: &Document, id: Id) -> bool {
    std::iter::once(id).chain(ancestors(doc, id)).any(|i| doc.find_object(i).is_some_and(|o| o.locked))
}

/// Hidden, or inside a hidden group or frame.
pub fn is_hidden(doc: &Document, id: Id) -> bool {
    std::iter::once(id).chain(ancestors(doc, id)).any(|i| doc.find_object(i).is_some_and(|o| o.hidden))
}

/// Which switch of a layer row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Hidden,
    Locked,
}

fn switch_of(o: &Object, switch: Switch) -> bool {
    match switch {
        Switch::Hidden => o.hidden,
        Switch::Locked => o.locked,
    }
}

/// Hide or show / lock or unlock the objects (Figma's Ctrl+Shift+H / L):
/// when every one of them is already on, all are switched off; otherwise
/// all are switched on. One undo step; None when nothing changes.
pub fn toggle(doc: &Document, ids: &[Id], switch: Switch) -> Option<Command> {
    let objects: Vec<&Object> = ids.iter().filter_map(|id| doc.find_object(*id)).collect();
    if objects.is_empty() {
        return None;
    }
    let on = !objects.iter().all(|o| switch_of(o, switch));
    set(doc, ids, switch, on)
}

/// Set the switch on the objects. One undo step; None when nothing changes.
pub fn set(doc: &Document, ids: &[Id], switch: Switch, on: bool) -> Option<Command> {
    let commands: Vec<Command> = ids
        .iter()
        .filter_map(|id| doc.find_object(*id))
        .filter(|o| switch_of(o, switch) != on)
        .map(|o| {
            let mut changed = o.clone();
            match switch {
                Switch::Hidden => changed.hidden = on,
                Switch::Locked => changed.locked = on,
            }
            Command::Replace { object: changed }
        })
        .collect();
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

/// Give an object a name (one undo step). An empty name (or the type name)
/// goes back to no name of its own. None if nothing changes.
pub fn rename(doc: &Document, id: Id, name: &str) -> Option<Command> {
    let object = doc.find_object(id)?;
    let name = name.trim();
    let new = if name.is_empty() || name == type_name(&object.kind) {
        None
    } else {
        Some(name.to_string())
    };
    if new == object.name {
        return None;
    }
    let mut changed = object.clone();
    changed.name = new;
    Some(Command::Replace { object: changed })
}

/// Where dragged layers are dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    /// Right in front of this object (above its row), at its level.
    InFront(Id),
    /// Right behind this object (below its row), at its level.
    Behind(Id),
    /// Into this group or frame, in front of its contents.
    Into(Id),
    /// Onto this page, in front of everything on it.
    OntoPage(Id),
}

/// Move objects to the drop place, as one undo step. They keep their order
/// (front to back) and their x/y on the page, also on another page; into an
/// auto layout frame, the frame places them. None if not possible: dropping
/// something into itself or its own contents, or onto itself.
pub fn move_layers(doc: &Document, ids: &[Id], drop: Drop) -> Option<Command> {
    // Only the outermost of the dragged objects move (contents go along).
    let mut moving: Vec<Id> = Vec::new();
    for page in &doc.pages {
        for_each_object(&page.objects, &mut |o| {
            if ids.contains(&o.id) && !ancestors(doc, o.id).iter().any(|a| ids.contains(a)) {
                moving.push(o.id); // back to front, as drawn
            }
        });
    }
    if moving.is_empty() {
        return None;
    }
    // The target must not be one of them or inside one of them.
    let target = match drop {
        Drop::InFront(t) | Drop::Behind(t) | Drop::Into(t) => Some(t),
        Drop::OntoPage(_) => None,
    };
    if let Some(t) = target {
        if moving.contains(&t) || ancestors(doc, t).iter().any(|a| moving.contains(a)) {
            return None;
        }
    }
    // Only groups and frames hold other objects.
    if let Drop::Into(t) = drop {
        if !matches!(doc.find_object(t)?.kind, ObjectKind::Group(_) | ObjectKind::Frame(_)) {
            return None;
        }
    }
    let objects: Vec<Object> = moving.iter().filter_map(|id| doc.find_object(*id).cloned()).collect();
    let mut commands: Vec<Command> = moving.iter().map(|id| Command::Delete { id: *id }).collect();
    // Where they go, measured after taking them out.
    let mut after = doc.clone();
    Command::Batch(commands.clone()).apply(&mut after).ok()?;
    let (parent, index) = match drop {
        Drop::InFront(t) => {
            let (parent, i) = locate(&after, t)?;
            (parent, i + 1)
        }
        Drop::Behind(t) => locate(&after, t)?,
        Drop::Into(t) => (Parent::Group(t), after.find_object(t)?.children().len()),
        Drop::OntoPage(page) => {
            let i = after.page_index(page)?;
            (Parent::Page(page), after.pages[i].objects.len())
        }
    };
    for (k, object) in objects.into_iter().enumerate() {
        commands.push(Command::Insert { parent, index: index + k, object });
    }
    let command = Command::Batch(commands);
    // Only offer what really applies.
    let mut test = doc.clone();
    command.clone().apply(&mut test).ok()?;
    (test != *doc).then_some(command)
}

/// The object with this ID among these (at any depth).
pub fn object_in(objects: &[Object], id: Id) -> Option<&Object> {
    objects.iter().find_map(|o| if o.id == id { Some(o) } else { object_in(o.children(), id) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Document {
        // Page objects back to front: rectangle, group (ellipse, triangle), line.
        Document::sample()
    }

    #[test]
    fn the_top_most_object_comes_first() {
        let doc = sample();
        let rows = rows(&doc.pages[0], &HashSet::new(), &[]);
        let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Line", "Shapes", "Rectangle"]);
        assert!(rows[1].has_children && !rows[1].open);
    }

    #[test]
    fn open_groups_show_their_contents_indented() {
        let doc = sample();
        let group = doc.pages[0].objects[1].id;
        let triangle = doc.pages[0].objects[1].children()[1].id;
        let rows = rows(&doc.pages[0], &HashSet::from([group]), &[triangle]);
        let shown: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.depth, r.selected)).collect();
        assert_eq!(
            shown,
            [("Line", 0, false), ("Shapes", 0, false), ("Shape", 1, true), ("Ellipse", 1, false), ("Rectangle", 0, false)]
        );
        assert_eq!(rows[2].icon, "\u{2B20}");
        assert_eq!(ancestors(&doc, triangle), [group]);
        assert!(ancestors(&doc, group).is_empty());
    }

    #[test]
    fn renaming_is_one_undoable_step() {
        let mut doc = sample();
        let rect = doc.pages[0].objects[0].id;
        let command = rename(&doc, rect, "  Background ").unwrap();
        let undo = command.apply(&mut doc).unwrap();
        assert_eq!(doc.find_object(rect).unwrap().name.as_deref(), Some("Background"));
        assert!(rename(&doc, rect, "Background").is_none(), "unchanged");
        // Empty or the type name: back to no name of its own.
        let mut cleared = doc.clone();
        rename(&cleared, rect, "").unwrap().apply(&mut cleared).unwrap();
        assert_eq!(cleared.find_object(rect).unwrap().name, None);
        undo.apply(&mut doc).unwrap();
        assert_eq!(doc, sample());
        assert!(rename(&doc, rect, "Rectangle").is_none());
    }

    /// Page objects back to front: rectangle, group "Shapes" (ellipse,
    /// triangle), line. Names front to back as the list shows them.
    fn order(doc: &Document, page: usize) -> Vec<String> {
        rows(&doc.pages[page], &doc.pages[page].objects.iter().map(|o| o.id).collect(), &[])
            .into_iter()
            .map(|r| r.name)
            .collect()
    }

    fn ids(doc: &Document) -> (Id, Id, Id, Id, Id) {
        let o = &doc.pages[0].objects;
        (o[0].id, o[1].id, o[1].children()[0].id, o[1].children()[1].id, o[2].id)
    }

    #[test]
    fn dropping_in_front_and_behind_changes_the_stacking_order() {
        let doc = sample();
        let (rect, _, _, _, line) = ids(&doc);
        let mut d = doc.clone();
        move_layers(&d, &[rect], Drop::InFront(line)).unwrap().apply(&mut d).unwrap();
        assert_eq!(order(&d, 0), ["Rectangle", "Line", "Shapes", "Shape", "Ellipse"]);
        let mut d = doc.clone();
        move_layers(&d, &[line], Drop::Behind(rect)).unwrap().apply(&mut d).unwrap();
        assert_eq!(order(&d, 0), ["Shapes", "Shape", "Ellipse", "Rectangle", "Line"]);
        // Already there: nothing to do.
        assert!(move_layers(&doc, &[line], Drop::InFront(doc.pages[0].objects[1].id)).is_none());
    }

    #[test]
    fn objects_go_into_and_out_of_groups() {
        let doc = sample();
        let (rect, group, ellipse, _, _) = ids(&doc);
        let mut d = doc.clone();
        let undo = move_layers(&d, &[rect], Drop::Into(group)).unwrap().apply(&mut d).unwrap();
        assert_eq!(order(&d, 0), ["Line", "Shapes", "Rectangle", "Shape", "Ellipse"]);
        let r = d.find_object(rect).unwrap().clone();
        assert_eq!(r, doc.find_object(rect).unwrap().clone(), "same place on the page");
        undo.apply(&mut d).unwrap();
        assert_eq!(d, doc, "one undo step");
        // Out of the group: in front of the group itself.
        let mut d = doc.clone();
        move_layers(&d, &[ellipse], Drop::InFront(group)).unwrap().apply(&mut d).unwrap();
        assert_eq!(order(&d, 0), ["Line", "Ellipse", "Shapes", "Shape", "Rectangle"]);
    }

    #[test]
    fn a_group_cannot_go_into_itself_or_a_shape() {
        let doc = sample();
        let (rect, group, ellipse, _, _) = ids(&doc);
        assert!(move_layers(&doc, &[group], Drop::Into(group)).is_none());
        assert!(move_layers(&doc, &[group], Drop::InFront(ellipse)).is_none());
        assert!(move_layers(&doc, &[ellipse], Drop::Into(rect)).is_none(), "a rectangle holds nothing");
    }

    #[test]
    fn several_objects_keep_their_order() {
        let doc = sample();
        let (rect, _, _, _, line) = ids(&doc);
        let group = doc.pages[0].objects[1].id;
        let mut d = doc.clone();
        // The rectangle (at the back) and the line (in front) go into the
        // group together: the line stays in front of the rectangle.
        move_layers(&d, &[line, rect], Drop::Into(group)).unwrap().apply(&mut d).unwrap();
        assert_eq!(order(&d, 0), ["Shapes", "Line", "Rectangle", "Shape", "Ellipse"]);
    }

    #[test]
    fn dropping_on_another_page_keeps_the_place_on_the_page() {
        let mut doc = Document::sample_pages(2);
        let id = doc.pages[0].objects[0].id;
        let before = doc.find_object(id).unwrap().clone();
        let page2 = doc.pages[1].id;
        move_layers(&doc, &[id], Drop::OntoPage(page2)).unwrap().apply(&mut doc).unwrap();
        assert!(doc.pages[0].objects.is_empty());
        assert_eq!(doc.pages[1].objects.last().unwrap(), &before);
    }
}
