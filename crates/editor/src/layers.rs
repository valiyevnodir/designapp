//! The layers list under each page (like Figma's layers): one row per
//! object, the top-most first, groups and frames opening up to show their
//! contents. Only what to show and the rename command; no UI code.

use document::edit::{locate, Command, Parent};
use document::model::{Document, Id, Object, ObjectKind, Page, Segment};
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
    /// Its contents are shown below it.
    pub open: bool,
    pub selected: bool,
}

/// What an object is called when it has no name of its own.
pub fn type_name(kind: &ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Rect(_) => "Rectangle",
        ObjectKind::Ellipse(_) => "Ellipse",
        ObjectKind::Path(p) if p.segments.iter().any(|s| matches!(s, Segment::Close)) => "Shape",
        ObjectKind::Path(_) => "Line",
        ObjectKind::Group(_) => "Group",
        ObjectKind::Frame(f) if f.layout.is_some() => "Auto layout",
        ObjectKind::Frame(_) => "Frame",
    }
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
            name: object.name.clone().unwrap_or_else(|| type_name(&object.kind).to_string()),
            has_children: !children.is_empty(),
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
}
