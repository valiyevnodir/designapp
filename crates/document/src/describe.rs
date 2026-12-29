//! What a change did, in a word, for the history list ("Moved", "Added:
//! text"). Read from the command that reverses the change and the document
//! after it; the words themselves are the interface's.

use crate::edit::Command;
use crate::model::{style_of, Document, Id, Object, ObjectKind, Segment};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Did {
    /// The document as it was opened or made.
    Start,
    Added,
    Deleted,
    Moved,
    Resized,
    /// Turned or mirrored.
    Turned,
    /// Fill, outline, corners, opacity, a picture's place in its shape.
    Look,
    Typed,
    TextLook,
    Renamed,
    /// Hidden, shown, locked or unlocked.
    Switched,
    PageAdded,
    PageDeleted,
    PageMoved,
    PageSettings,
    TextStyles,
    Masters,
    Guides,
    CanvasAdded,
    CanvasDeleted,
    CanvasMoved,
    /// One canvas put back as it was.
    CanvasBack,
    /// (Also what a newer DesignApp knows and this one does not.)
    #[default]
    #[serde(other)]
    Changed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Group,
    Frame,
    Rect,
    Ellipse,
    Picture,
    Line,
    Shape,
    Text,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct What {
    pub did: Did,
    /// The objects it was about, when they are all of one kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    /// How many objects.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub count: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl From<Did> for What {
    fn from(did: Did) -> What {
        What { did, kind: None, count: 0 }
    }
}

fn kind_of(o: &Object) -> Kind {
    if style_of(&o.kind).is_some_and(|s| s.image.is_some()) {
        return Kind::Picture;
    }
    match &o.kind {
        ObjectKind::Group(_) => Kind::Group,
        ObjectKind::Frame(_) => Kind::Frame,
        ObjectKind::Rect(_) => Kind::Rect,
        ObjectKind::Ellipse(_) => Kind::Ellipse,
        ObjectKind::Path(p) if p.segments.iter().any(|s| matches!(s, Segment::Close)) => Kind::Shape,
        ObjectKind::Path(_) => Kind::Line,
        ObjectKind::Text(_) => Kind::Text,
    }
}

/// What the change did that `reverse` takes back (`doc`: after the change).
pub fn describe(reverse: &Command, doc: &Document) -> What {
    let mut all = Vec::new();
    flat(reverse, &mut all);
    // Objects put in or taken out: was each there before? (The last word in
    // the way back says so.)
    let mut there: Vec<(Id, Option<&Object>)> = Vec::new();
    let (mut moved, mut replaced) = (Vec::new(), Vec::new());
    let mut other = None;
    for c in all {
        let did = match c {
            Command::Delete { id } => {
                there.retain(|t| t.0 != *id);
                there.push((*id, None));
                continue;
            }
            Command::Insert { object, .. } => {
                there.retain(|t| t.0 != object.id);
                there.push((object.id, Some(object)));
                continue;
            }
            Command::Move { ids, .. } => {
                moved.extend(ids.iter().copied());
                continue;
            }
            Command::Replace { object } => {
                replaced.push(object);
                continue;
            }
            Command::DeletePage { .. } => Did::PageAdded,
            Command::InsertPage { .. } => Did::PageDeleted,
            Command::MovePage { .. } => Did::PageMoved,
            Command::SetTextStyles { .. } => Did::TextStyles,
            Command::InsertMaster { .. } | Command::DeleteMaster { .. } | Command::RenameMaster { .. } | Command::SetMasterSides { .. } | Command::SetMaster { .. } | Command::SetPageMaster { .. } | Command::SetDetached { .. } => Did::Masters,
            Command::SetGuides { .. } | Command::SetCanvasGuides { .. } | Command::SetGuideGrid { .. } => Did::Guides,
            // (The holder of loose objects comes with the first of them.)
            Command::DeleteItem { id } if doc.items().any(|(i, _, _)| i.id == *id && i.loose) => continue,
            Command::InsertItem { item, .. } if item.info.loose => continue,
            Command::DeleteItem { .. } => Did::CanvasAdded,
            Command::InsertItem { .. } => Did::CanvasDeleted,
            Command::SetItem { info } => {
                let same_name = doc.items().any(|(i, _, _)| i.id == info.id && i.name == info.name);
                if same_name { Did::CanvasMoved } else { Did::Renamed }
            }
            Command::SetPageSize { .. } | Command::SetDocumentPageSize { .. } | Command::SetFacingPages { .. } | Command::SetMargins { .. } | Command::SetGrid { .. } | Command::SetBleed { .. } | Command::SetSection { .. } => Did::PageSettings,
            _ => Did::Changed,
        };
        // The first of them says it, a page before its settings.
        if other.is_none() || matches!(did, Did::PageAdded | Did::PageDeleted | Did::CanvasAdded | Did::CanvasDeleted) {
            other = Some(did);
        }
    }
    let (mut added, mut deleted) = (Vec::new(), Vec::new());
    for (id, before) in there {
        match (before, find(doc, id).is_some()) {
            (Some(_), true) => moved.push(id),
            (None, true) => added.push(id),
            (Some(o), false) => deleted.push(o),
            (None, false) => {}
        }
    }
    if matches!(other, Some(Did::PageAdded | Did::PageDeleted | Did::CanvasAdded | Did::CanvasDeleted)) {
        return other.unwrap_or_default().into();
    }
    let about = |did, objects: Vec<&Object>| {
        let mut kinds = objects.iter().map(|o| kind_of(o));
        let first = kinds.next();
        What { did, kind: first.filter(|k| kinds.all(|other| other == *k)), count: objects.len() as u32 }
    };
    let found = |ids: &[Id]| ids.iter().filter_map(|id| find(doc, *id)).collect::<Vec<_>>();
    if !added.is_empty() {
        return about(Did::Added, found(&added));
    }
    if !deleted.is_empty() {
        return about(Did::Deleted, deleted);
    }
    if let Some((old, did)) = replaced.iter().find_map(|old| Some((old, difference(old, doc.find_object(old.id)?)?))) {
        // (A group or frame that only follows what is in it is not counted.)
        let same: Vec<&Object> = replaced.iter().copied().filter(|o| o.id == old.id || doc.find_object(o.id).and_then(|new| difference(o, new)) == Some(did)).collect();
        return about(did, same);
    }
    if !moved.is_empty() {
        return about(Did::Moved, found(&moved));
    }
    other.unwrap_or_default().into()
}

/// An object on any canvas.
fn find(doc: &Document, id: Id) -> Option<&Object> {
    fn look(list: &[Object], id: Id) -> Option<&Object> {
        list.iter().find_map(|o| if o.id == id { Some(o) } else { look(o.children(), id) })
    }
    doc.find_object(id).or_else(|| doc.every_list().find_map(|l| look(l, id)))
}

fn flat<'a>(c: &'a Command, out: &mut Vec<&'a Command>) {
    match c {
        Command::Batch(all) => all.iter().for_each(|c| flat(c, out)),
        Command::InItem { command, .. } => flat(command, out),
        c => out.push(c),
    }
}

/// What is different first in an object (None: nothing).
fn difference(old: &Object, new: &Object) -> Option<Did> {
    if old == new {
        return None;
    }
    if old.name != new.name {
        return Some(Did::Renamed);
    }
    if old.hidden != new.hidden || old.locked != new.locked {
        return Some(Did::Switched);
    }
    if let (ObjectKind::Text(a), ObjectKind::Text(b)) = (&old.kind, &new.kind) {
        if a.story.text != b.story.text {
            return Some(Did::Typed);
        }
        if a.story != b.story {
            return Some(Did::TextLook);
        }
    }
    if old.opacity != new.opacity || style_of(&old.kind) != style_of(&new.kind) {
        return Some(Did::Look);
    }
    let turn = |o: &Object| match &o.kind {
        ObjectKind::Rect(b) | ObjectKind::Ellipse(b) => b.turn,
        ObjectKind::Text(t) => t.turn,
        _ => Default::default(),
    };
    if turn(old) != turn(new) {
        return Some(Did::Turned);
    }
    if let Some(did) = old.children().iter().zip(new.children()).find_map(|(a, b)| difference(a, b)) {
        return Some(did);
    }
    if let (Some(a), Some(b)) = (crate::bounds::bounds(old), crate::bounds::bounds(new)) {
        if a.width() != b.width() || a.height() != b.height() {
            return Some(Did::Resized);
        }
        if a != b {
            return Some(Did::Moved);
        }
    }
    Some(Did::Changed)
}
