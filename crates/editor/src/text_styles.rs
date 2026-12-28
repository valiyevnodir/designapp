//! Named paragraph styles in use (Step 19c-1): what the selection has, and
//! the changes, each one undo step: give paragraphs a style, update a style
//! from the text, clear the text's own changes, create, rename, base on
//! another, delete. What a change applies to is the same as for the other
//! paragraph settings (`text_style`): typing = the paragraphs the selection
//! or cursor touches, else every paragraph of the selected text frames.

use crate::text_edit::TextEdit;
use crate::text_style::{text_frames, Value};
use document::edit::Command;
use document::history::History;
use document::model::{for_each_object, Document, Id, Object, ObjectKind};
use document::styles::{self, Look, TextStyle, NORMAL};

/// The paragraph style of the selection.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleState {
    /// The style's id, or Mixed.
    pub style: Value<String>,
    /// A paragraph's own changes differ from its style ("+").
    pub changed: bool,
    /// Anything differs, also single words ("Clear my changes" can act).
    pub any: bool,
}

/// The paragraphs a change applies to: frame and paragraph numbers.
fn targets(doc: &Document, ids: &[Id], edit: Option<&TextEdit>) -> Vec<(Id, std::ops::RangeInclusive<usize>)> {
    let frame = |id: Id| match doc.find_object(id).map(|o| &o.kind) {
        Some(ObjectKind::Text(t)) => Some(t),
        _ => None,
    };
    match edit {
        Some(e) => frame(e.id).map(|t| vec![(e.id, t.story.paragraphs_in(e.selection()))]).unwrap_or_default(),
        None => text_frames(doc, ids).into_iter().filter_map(|id| Some((id, 0..=frame(id)?.story.paragraphs.len().saturating_sub(1)))).collect(),
    }
}

pub fn read(doc: &Document, ids: &[Id], edit: Option<&TextEdit>) -> Option<StyleState> {
    // Only a cursor: the style of what is typed next.
    if let Some((c, p)) = cursor_in_text(doc, edit) {
        let changed = styles::letters_changed(&doc.text_styles, &c, &p);
        return Some(StyleState { style: Value::Same(styles::effective(&c, &p).to_string()), changed, any: changed });
    }
    // Some words selected: their styles, and whether they differ.
    if let Some(e) = edit {
        let t = e.frame(doc)?;
        let range = e.selection();
        if !styles::covers_paragraphs(&t.story, &range) {
            let names = styles::selection_styles(&t.story, &range);
            let first = names.first()?.clone();
            let style = if names.iter().all(|n| *n == first) { Value::Same(first) } else { Value::Mixed };
            let changed = styles::selection_changed(&doc.text_styles, &t.story, &range);
            return Some(StyleState { style, changed, any: changed });
        }
    }
    let mut names = Vec::new();
    let (mut changed, mut any) = (false, false);
    for (id, which) in targets(doc, ids, edit) {
        let Some(ObjectKind::Text(t)) = doc.find_object(id).map(|o| &o.kind) else { continue };
        let (ids, c) = styles::paragraphs_state(&doc.text_styles, &t.story, which);
        names.extend(ids);
        changed |= c.whole;
        any |= c.whole || c.words;
    }
    let first = names.first()?.clone();
    let style = if names.iter().all(|n| *n == first) { Value::Same(first) } else { Value::Mixed };
    Some(StyleState { style, changed, any })
}

/// Typing with only a cursor in a paragraph that has text (owner, 13 Dec:
/// a style chosen then is for the text typed next, like the other letter
/// settings): the typing style and the paragraph. An empty paragraph gets
/// the style itself.
fn cursor_in_text(doc: &Document, edit: Option<&TextEdit>) -> Option<(document::text::CharStyle, document::text::ParagraphStyle)> {
    let e = edit?;
    if e.has_selection() {
        return None;
    }
    let t = e.frame(doc)?;
    let i = t.story.paragraph_index(e.caret.index);
    if styles::paragraph_bytes(&t.story, i).is_empty() {
        return None;
    }
    Some((e.typing_style(doc), t.story.paragraphs.get(i)?.clone()))
}

/// Words (not whole paragraphs) are selected while typing.
fn words_selected(doc: &Document, edit: Option<&TextEdit>) -> Option<std::ops::Range<usize>> {
    let e = edit?;
    let t = e.frame(doc)?;
    let range = e.selection();
    (!styles::covers_paragraphs(&t.story, &range)).then_some(range)
}

/// Every text frame whose text follows the styles changing from `old` to
/// `new` (paragraphs keep their own changes), as Replace commands.
fn follow(doc: &Document, old: &[TextStyle], new: &[TextStyle]) -> Vec<Command> {
    follow_pages(doc.all_pages(), old, new)
}

fn follow_pages<'a>(pages: impl Iterator<Item = &'a document::model::Page>, old: &[TextStyle], new: &[TextStyle]) -> Vec<Command> {
    let mut out = Vec::new();
    for page in pages {
        for_each_object(&page.objects, &mut |o: &Object| {
            let ObjectKind::Text(t) = &o.kind else { return };
            let story = styles::follow_story(&t.story, old, new);
            if story != t.story {
                let mut o = o.clone();
                if let ObjectKind::Text(t) = &mut o.kind {
                    t.story = story;
                }
                out.push(Command::Replace { object: o });
            }
        });
    }
    out
}

/// New styles for the document, with the text following them; one step.
fn set_styles(doc: &mut Document, history: &mut History, new: Vec<TextStyle>, mut before: Vec<Command>) -> bool {
    if new == doc.text_styles && before.is_empty() {
        return false;
    }
    // The text that follows is worked out on the document as `before` leaves it.
    let mut copy = doc.clone();
    for c in before.iter().cloned() {
        if c.apply(&mut copy).is_err() {
            return false;
        }
    }
    let follows = follow(&copy, &copy.text_styles, &new);
    before.push(Command::SetTextStyles { styles: new });
    before.extend(follows);
    history.execute(doc, Command::Batch(before)).is_ok()
}

/// Give each targeted paragraph the style `style` says (one step).
fn change_paragraphs(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&mut TextEdit>, extra: Vec<Command>, style: &dyn Fn(&document::text::ParagraphStyle) -> String, clear: bool) -> bool {
    let mut commands = Vec::new();
    // Styles changing in the same step: the text uses the new ones.
    let mut styles_now = doc.text_styles.clone();
    for c in &extra {
        if let Command::SetTextStyles { styles } = c {
            styles_now = styles.clone();
        }
    }
    for (id, which) in targets(doc, ids, edit.as_deref()) {
        let Some(o) = doc.find_object(id) else { continue };
        let mut o = o.clone();
        let ObjectKind::Text(t) = &mut o.kind else { continue };
        let story = styles::apply_to_paragraphs(&styles_now, &t.story, which, style, clear);
        if story != t.story {
            t.story = story;
            commands.push(Command::Replace { object: o });
        }
    }
    if commands.is_empty() && extra.is_empty() {
        return false;
    }
    let mut all = extra;
    all.extend(commands);
    let keep = edit.as_ref().map(|e| (e.anchor, e.caret));
    let done = history.execute(doc, Command::Batch(all)).is_ok();
    if let (Some(e), Some((anchor, caret))) = (edit, keep) {
        e.anchor = anchor;
        e.caret = caret;
        e.pending = None;
        e.break_burst();
        // An empty paragraph: what is typed there gets the style's letters.
        if let Some(t) = e.frame(doc) {
            let i = t.story.paragraph_index(e.caret.index);
            if styles::paragraph_bytes(&t.story, i).is_empty() && !t.story.text.is_empty() {
                let p = &t.story.paragraphs[i];
                e.pending = Some(styles::look(doc, styles::style_id(p)).chars);
            }
        }
    }
    done
}

/// Give the selected words the style `id` (with `extra` commands first),
/// one step; the selection stays.
fn change_words(doc: &mut Document, history: &mut History, edit: Option<&mut TextEdit>, extra: Vec<Command>, range: std::ops::Range<usize>, id: &str) -> bool {
    let Some(e) = edit else { return false };
    let mut styles_now = doc.text_styles.clone();
    for c in &extra {
        if let Command::SetTextStyles { styles } = c {
            styles_now = styles.clone();
        }
    }
    let Some(mut o) = doc.find_object(e.id).cloned() else { return false };
    let ObjectKind::Text(t) = &mut o.kind else { return false };
    let story = styles::apply_to_words(&styles_now, &t.story, range, id);
    if story == t.story && extra.is_empty() {
        return false;
    }
    t.story = story;
    let mut all = extra;
    all.push(Command::Replace { object: o });
    let (anchor, caret) = (e.anchor, e.caret);
    let done = history.execute(doc, Command::Batch(all)).is_ok();
    e.anchor = anchor;
    e.caret = caret;
    e.pending = None;
    e.break_burst();
    done
}

/// The text typed next gets the style `id` (nothing in the document changes).
fn type_next(doc: &Document, edit: Option<&mut TextEdit>, id: &str, p: &document::text::ParagraphStyle) -> bool {
    let Some(e) = edit else { return false };
    e.pending = Some(styles::typing_letters(&doc.text_styles, id, p));
    e.break_burst();
    true
}

/// Give the paragraphs the style `id` (`clear`: also take away the words
/// set on their own). Choosing the style they already have takes away their
/// own whole-paragraph changes.
pub fn apply(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&mut TextEdit>, id: &str, clear: bool) -> bool {
    if styles::find(&doc.text_styles, id).is_none() {
        return false;
    }
    if let Some((_, p)) = cursor_in_text(doc, edit.as_deref()) {
        return type_next(doc, edit, id, &p);
    }
    if let Some(range) = words_selected(doc, edit.as_deref()) {
        return change_words(doc, history, edit, Vec::new(), range, id);
    }
    change_paragraphs(doc, history, ids, edit, Vec::new(), &|_| id.to_string(), clear)
}

/// "Clear my changes": the paragraphs get exactly their style's look.
pub fn clear_changes(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&mut TextEdit>) -> bool {
    if let Some((c, p)) = cursor_in_text(doc, edit.as_deref()) {
        let id = styles::effective(&c, &p).to_string();
        return type_next(doc, edit, &id, &p);
    }
    if let Some(range) = words_selected(doc, edit.as_deref()) {
        // Each selected piece back to exactly its own style.
        let Some(e) = edit else { return false };
        let Some(mut o) = doc.find_object(e.id).cloned() else { return false };
        let ObjectKind::Text(t) = &mut o.kind else { return false };
        let story = styles::clear_words(&doc.text_styles, &t.story, range);
        if story == t.story {
            return false;
        }
        t.story = story;
        let (anchor, caret) = (e.anchor, e.caret);
        let done = history.execute(doc, Command::Replace { object: o }).is_ok();
        e.anchor = anchor;
        e.caret = caret;
        e.break_burst();
        return done;
    }
    change_paragraphs(doc, history, ids, edit, Vec::new(), &|p| styles::style_id(p).to_string(), true)
}

/// The look of the first targeted paragraph (its own whole-paragraph
/// changes included) and its style.
fn first_look(doc: &Document, ids: &[Id], edit: Option<&TextEdit>) -> Option<(String, Look)> {
    if let Some((c, p)) = cursor_in_text(doc, edit) {
        return Some(styles::letters_look(&doc.text_styles, &c, &p));
    }
    if let Some(range) = words_selected(doc, edit) {
        return styles::selection_look(&doc.text_styles, &edit?.frame(doc)?.story, &range);
    }
    let (id, which) = targets(doc, ids, edit).into_iter().next()?;
    let i = *which.start();
    let Some(ObjectKind::Text(t)) = doc.find_object(id).map(|o| &o.kind) else { return None };
    let style = styles::style_id(t.story.paragraphs.get(i)?).to_string();
    let (look, _) = styles::paragraph_look(&t.story, i, &styles::look(doc, &style), &doc.text_styles);
    Some((style, look))
}

/// The settings a style needs to have `look`, built on `parent`.
fn settings_for(styles_list: &[TextStyle], parent: Option<&str>, look: &Look) -> Vec<styles::Setting> {
    match parent {
        None => look.all(),
        Some(p) => look.differences(&styles::look_in(styles_list, p)),
    }
}

/// "Update the style from this text": the paragraph's style takes its look;
/// all text with that style (or one built on it) follows.
pub fn update_from_text(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&mut TextEdit>) -> bool {
    let Some((id, look)) = first_look(doc, ids, edit.as_deref()) else { return false };
    let mut new = doc.text_styles.clone();
    let Some(s) = new.iter_mut().find(|s| s.id == id) else { return false };
    let parent = s.based_on.clone();
    let settings = settings_for(&doc.text_styles, parent.as_deref(), &look);
    s.settings = settings;
    let keep = edit.as_ref().map(|e| (e.anchor, e.caret));
    let done = set_styles(doc, history, new, Vec::new());
    if let (Some(e), Some((anchor, caret))) = (edit, keep) {
        e.anchor = anchor;
        e.caret = caret;
        e.break_burst();
    }
    done
}

/// A name no style has yet: `base`, else "base 2", "base 3" ...
pub fn free_name(doc: &Document, base: &str) -> String {
    let taken = |n: &str| doc.text_styles.iter().any(|s| s.name.eq_ignore_ascii_case(n));
    if !taken(base) {
        return base.to_string();
    }
    (2..).map(|n| format!("{base} {n}")).find(|n| !taken(n)).unwrap_or_default()
}

/// "Create a style from this text": a new style (built on the paragraph's
/// style) with the paragraph's look; the paragraphs get it. Its id.
pub fn create_from_text(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&mut TextEdit>, name: &str) -> Option<String> {
    let (parent, look) = first_look(doc, ids, edit.as_deref())?;
    let id = styles::new_id(&doc.text_styles);
    let settings = settings_for(&doc.text_styles, Some(&parent), &look);
    let mut new = doc.text_styles.clone();
    new.push(TextStyle { id: id.clone(), name: free_name(doc, name), based_on: Some(parent), settings });
    let extra = vec![Command::SetTextStyles { styles: new }];
    let target = id.clone();
    if let Some((_, p)) = cursor_in_text(doc, edit.as_deref()) {
        let done = history.execute(doc, Command::Batch(extra)).is_ok();
        return (done && type_next(doc, edit, &target, &p)).then_some(id);
    }
    if let Some(range) = words_selected(doc, edit.as_deref()) {
        return change_words(doc, history, edit, extra, range, &target).then_some(id);
    }
    change_paragraphs(doc, history, ids, edit, extra, &|_| target.clone(), false).then_some(id)
}

/// Why a name was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    Taken,
}

pub fn rename(doc: &mut Document, history: &mut History, id: &str, name: &str) -> Result<bool, NameProblem> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameProblem::Empty);
    }
    if doc.text_styles.iter().any(|s| s.id != id && s.name.eq_ignore_ascii_case(name)) {
        return Err(NameProblem::Taken);
    }
    let mut new = doc.text_styles.clone();
    let Some(s) = new.iter_mut().find(|s| s.id == id) else { return Ok(false) };
    s.name = name.to_string();
    Ok(set_styles(doc, history, new, Vec::new()))
}

/// The styles `id` may be based on (not itself, nor one built on it).
pub fn possible_parents(doc: &Document, id: &str) -> Vec<String> {
    if id == NORMAL {
        return Vec::new();
    }
    doc.text_styles.iter().filter(|s| !styles::builds_on(&doc.text_styles, &s.id, id)).map(|s| s.id.clone()).collect()
}

/// Base a style on another: it keeps its look (its settings are worked out
/// again), from now on it follows the new one.
pub fn set_based_on(doc: &mut Document, history: &mut History, id: &str, parent: &str) -> bool {
    if !possible_parents(doc, id).iter().any(|p| p == parent) {
        return false;
    }
    let look = styles::look(doc, id);
    let mut new = doc.text_styles.clone();
    let Some(s) = new.iter_mut().find(|s| s.id == id) else { return false };
    s.based_on = Some(parent.to_string());
    s.settings = settings_for(&doc.text_styles, Some(parent), &look);
    set_styles(doc, history, new, Vec::new())
}

/// "Apply to all items" (`all`) or "Back to shared" for a style this item
/// has its own version of; the text that uses it follows, everywhere it
/// changes (also on masters). One step.
pub fn share(doc: &mut Document, history: &mut History, id: &str, all: bool) -> bool {
    use document::items::{self, Shared};
    let what = Shared::Style(id.to_string());
    if !all {
        let Some(command) = items::back_to_shared(doc, &what) else { return false };
        let mut copy = doc.clone();
        if command.clone().apply(&mut copy).is_err() {
            return false;
        }
        let follows = follow(doc, &doc.text_styles, &copy.text_styles);
        return history.execute(doc, Command::Batch(std::iter::once(command).chain(follows).collect())).is_ok();
    }
    let Some(command) = items::apply_to_all(doc, &what) else { return false };
    let home = doc.place;
    let mut after = doc.clone();
    if command.clone().apply(&mut after).is_err() {
        return false;
    }
    let mut before = doc.clone();
    let mut commands = vec![command];
    // The shared versions of masters this item has its own of.
    let mut shared_before = doc.text_styles.clone();
    for own in &doc.own.styles {
        if let Some(s) = shared_before.iter_mut().find(|s| s.id == own.id) {
            *s = own.clone();
        }
    }
    let mut own = after.own.clone();
    let shared_after: Vec<TextStyle> = shared_before.iter().map(|s| if s.id == id { styles::find(&doc.text_styles, id).cloned().unwrap_or_else(|| s.clone()) } else { s.clone() }).collect();
    if follow_masters(&mut own.masters, &shared_before, &shared_after) {
        commands.push(Command::SetOwn { item: doc.item.id, own: Box::new(own) });
    }
    for item in (0..doc.item_count()).filter(|&i| i != home) {
        before.activate(item);
        after.activate(item);
        let follows: Vec<Command> = follow_pages(before.pages.iter(), &before.text_styles, &after.text_styles);
        if !follows.is_empty() {
            commands.push(Command::InItem { item: before.item.id, command: Box::new(Command::Batch(follows)) });
        }
        // Its own versions of masters: they wait with it.
        let (old, new) = (before.text_styles.clone(), after.text_styles.clone());
        after.activate(home);
        if let Some(waiting) = after.waiting.iter().find(|i| i.info.id == before.item.id) {
            let mut own = waiting.own.clone();
            if follow_masters(&mut own.masters, &old, &new) {
                commands.push(Command::SetOwn { item: before.item.id, own: Box::new(own) });
            }
        }
    }
    history.execute(doc, Command::Batch(commands)).is_ok()
}

/// The text on masters follows changed styles; true when any did.
fn follow_masters(masters: &mut [document::model::Master], old: &[TextStyle], new: &[TextStyle]) -> bool {
    let mut any = false;
    for m in masters {
        for side in [&mut m.left, &mut m.right] {
            for command in follow_pages(std::iter::once(&side.clone()), old, new) {
                let Command::Replace { object } = command else { continue };
                any |= put_back(&mut side.objects, object);
            }
        }
    }
    any
}

/// Puts a changed object where the one with its ID is.
fn put_back(list: &mut [Object], object: Object) -> bool {
    for o in list {
        if o.id == object.id {
            *o = object;
            return true;
        }
        if let Some(children) = o.children_mut() {
            if document::edit::locate_among(children, object.id) {
                return put_back(children, object);
            }
        }
    }
    false
}

/// Delete a style (never Normal): its text gets the style it was based on
/// and keeps its look (so it shows "+" where they differ); styles built on
/// it are built on that one instead, keeping their looks. One step.
pub fn delete(doc: &mut Document, history: &mut History, id: &str) -> bool {
    let Some(gone) = styles::find(&doc.text_styles, id).cloned() else { return false };
    if id == NORMAL {
        return false;
    }
    let parent = gone.based_on.clone().unwrap_or_else(|| NORMAL.to_string());
    let old = doc.text_styles.clone();
    let mut new: Vec<TextStyle> = old.iter().filter(|s| s.id != id).cloned().collect();
    for s in new.iter_mut() {
        if s.based_on.as_deref() == Some(id) {
            let look = styles::look_in(&old, &s.id);
            s.based_on = Some(parent.clone());
            s.settings = settings_for(&old, Some(&parent), &look);
        }
    }
    // Paragraphs naming it name the parent (their look stays as it is).
    let mut renames = Vec::new();
    for page in doc.all_pages() {
        for_each_object(&page.objects, &mut |o: &Object| {
            let ObjectKind::Text(t) = &o.kind else { return };
            let named = |c: &document::text::CharStyle| c.style.as_deref() == Some(id);
            if !t.story.paragraphs.iter().any(|p| p.style.as_deref() == Some(id)) && !t.story.runs.iter().any(|r| named(&r.style)) {
                return;
            }
            let mut o = o.clone();
            if let ObjectKind::Text(t) = &mut o.kind {
                for p in t.story.paragraphs.iter_mut().filter(|p| p.style.as_deref() == Some(id)) {
                    p.style = (parent != NORMAL).then(|| parent.clone());
                }
                // Words with it: the parent (or simply their paragraph's when that is it).
                let story = t.story.clone();
                let (mut at, mut i) = (0, 0);
                for r in t.story.runs.iter_mut() {
                    let p = story.paragraphs.get(i).map(styles::style_id).unwrap_or(NORMAL).to_string();
                    i += story.text.as_bytes()[at..at + r.len].iter().filter(|b| **b == b'\n').count();
                    at += r.len;
                    if named(&r.style) {
                        r.style.style = (p != parent).then(|| parent.clone());
                    }
                }
            }
            renames.push(Command::Replace { object: o });
        });
    }
    // Their text must not follow the parent's look: set the styles first,
    // without `follow` (looks of the other styles do not change).
    renames.insert(0, Command::SetTextStyles { styles: new });
    history.execute(doc, Command::Batch(renames)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
    use document::units::Length;

    fn doc_with(text: &str) -> (Document, Id) {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        let id = doc.new_id();
        let frame = TextFrame {
            flow: Default::default(), x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_mm(100.0),
            height: Length::from_mm(20.0),
            sizing: TextSizing::AutoHeight,
            valign: Default::default(),
            trim: Default::default(),
            turn: Default::default(),
            story: Story::plain(text, CharStyle::standard(), ParagraphStyle::standard()),
        };
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Text(frame)));
        (doc, id)
    }

    fn story(doc: &Document, id: Id) -> Story {
        match &doc.find_object(id).unwrap().kind {
            ObjectKind::Text(t) => t.story.clone(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn create_update_and_delete_a_style_each_one_step() {
        let (mut doc, id) = doc_with("Hello\nworld");
        let mut h = History::new();
        assert!(apply(&mut doc, &mut h, &[id], None, "heading-1", false));
        assert_eq!(read(&doc, &[id], None).unwrap().style, Value::Same("heading-1".into()));
        // A hand change: "+", then the style takes it and other text follows.
        let red = document::model::Color { r: 255, g: 0, b: 0 };
        crate::text_style::change_chars(&mut doc, &mut h, &[id], None, &crate::text_style::CharChange::Color(red));
        assert!(read(&doc, &[id], None).unwrap().changed);
        assert!(update_from_text(&mut doc, &mut h, &[id], None));
        assert!(!read(&doc, &[id], None).unwrap().changed);
        assert_eq!(styles::look(&doc, "heading-1").chars.color, red);
        // A new style from this text, renamed, then deleted: the text keeps its look.
        let new = create_from_text(&mut doc, &mut h, &[id], None, "Style").unwrap();
        assert_eq!(read(&doc, &[id], None).unwrap().style, Value::Same(new.clone()));
        assert_eq!(rename(&mut doc, &mut h, &new, "heading 1"), Err(NameProblem::Taken));
        assert_eq!(rename(&mut doc, &mut h, &new, "Quote"), Ok(true));
        let before = story(&doc, id);
        assert!(delete(&mut doc, &mut h, &new));
        let after = story(&doc, id);
        assert_eq!(after.runs, before.runs);
        assert_eq!(after.paragraphs[0].style.as_deref(), Some("heading-1"));
        assert!(!delete(&mut doc, &mut h, NORMAL));
        // Undo brings the style back with its text.
        h.undo(&mut doc).unwrap();
        assert_eq!(story(&doc, id).paragraphs[0].style.as_deref(), Some(new.as_str()));
        assert!(styles::find(&doc.text_styles, &new).is_some());
    }

    #[test]
    fn selected_words_get_the_style_and_their_own_plus() {
        let (mut doc, id) = doc_with("Hello big world");
        let mut h = History::new();
        let mut e = TextEdit::new(&doc, id, 6, false).unwrap();
        e.anchor = 6;
        e.caret = document::text::Caret::at(9);
        assert!(apply(&mut doc, &mut h, &[id], Some(&mut e), "heading-2", false));
        let s = story(&doc, id);
        assert_eq!(s.style_at(7).unwrap().style.as_deref(), Some("heading-2"));
        assert_eq!(s.paragraphs[0].style, None);
        assert_eq!(read(&doc, &[id], Some(&e)).unwrap().style, Value::Same("heading-2".into()));
        // The words made bigger: "+" for them, then the style takes it.
        crate::text_style::change_chars(&mut doc, &mut h, &[id], Some(&mut e), &crate::text_style::CharChange::Size(Length::from_pt(40.0)));
        assert!(read(&doc, &[id], Some(&e)).unwrap().changed);
        assert!(update_from_text(&mut doc, &mut h, &[id], Some(&mut e)));
        assert_eq!(styles::look(&doc, "heading-2").chars.size, Length::from_pt(40.0));
        assert!(!read(&doc, &[id], Some(&e)).unwrap().changed);
        // The paragraph's own settings did not go into Heading 2.
        assert_eq!(styles::look(&doc, "heading-2").para.space_before, Length::from_pt(10.0));
        // A new style from these words is built from their look.
        let new = create_from_text(&mut doc, &mut h, &[id], Some(&mut e), "Style").unwrap();
        assert_eq!(styles::look(&doc, &new).chars.size, Length::from_pt(40.0));
        assert_eq!(story(&doc, id).style_at(7).unwrap().style.as_deref(), Some(new.as_str()));
    }

    #[test]
    fn a_cursor_gives_the_style_to_what_is_typed_next() {
        let (mut doc, id) = doc_with("Hello\n");
        let mut h = History::new();
        let mut e = TextEdit::new(&doc, id, 5, false).unwrap();
        e.anchor = 5;
        e.caret = document::text::Caret::at(5);
        assert!(apply(&mut doc, &mut h, &[id], Some(&mut e), "caption", false));
        assert_eq!(story(&doc, id).paragraphs[0].style, None);
        assert_eq!(read(&doc, &[id], Some(&e)).unwrap().style, Value::Same("caption".into()));
        assert!(e.insert(&mut doc, &mut h, " you"));
        let s = story(&doc, id);
        assert_eq!(s.style_at(6).unwrap().style.as_deref(), Some("caption"));
        assert!(s.style_at(6).unwrap().italic);
        // In the empty second paragraph the paragraph itself gets the style.
        let end = s.text.len();
        e.anchor = end;
        e.caret = document::text::Caret::at(end);
        assert!(apply(&mut doc, &mut h, &[id], Some(&mut e), "heading-1", false));
        assert_eq!(story(&doc, id).paragraphs[1].style.as_deref(), Some("heading-1"));
    }

    #[test]
    fn based_on_keeps_the_look_and_never_loops() {
        let (mut doc, _) = doc_with("x");
        let mut h = History::new();
        let look = styles::look(&doc, "heading-2");
        assert!(set_based_on(&mut doc, &mut h, "heading-2", "heading-1"));
        assert_eq!(styles::look(&doc, "heading-2"), look);
        assert!(!possible_parents(&doc, "heading-1").contains(&"heading-2".to_string()));
        assert!(!set_based_on(&mut doc, &mut h, "heading-1", "heading-2"));
    }

    #[test]
    fn styles_reach_the_text_on_masters_too() {
        let (mut doc, id) = doc_with("x");
        let mut h = History::new();
        // The frame moves into a master (Step 21b-2).
        let (c, master) = crate::masters::make_from_page(&mut doc, 0, true).unwrap();
        h.execute(&mut doc, c).unwrap();
        let on_master = doc.master(master).unwrap().right.objects[0].id;
        assert!(doc.find_object(id).is_none());
        assert!(apply(&mut doc, &mut h, &[on_master], None, "heading-1", false));
        assert_eq!(story(&doc, on_master).paragraphs[0].style.as_deref(), Some("heading-1"));
        // Deleting the style: the master's paragraph names Normal again.
        assert!(delete(&mut doc, &mut h, "heading-1"));
        assert_eq!(story(&doc, on_master).paragraphs[0].style, None);
    }

    #[test]
    fn a_style_changed_in_one_item_can_go_to_all_or_back() {
        use document::text::{CharStyle, ParagraphStyle, TextFrame, TextSizing};
        let mm = Length::from_mm;
        let frame = |doc: &mut Document| {
            let id = doc.new_id();
            Object::new(id, ObjectKind::Text(TextFrame { flow: Default::default(), turn: Default::default(), x: mm(10.0), y: mm(10.0), width: mm(80.0), height: mm(20.0), sizing: TextSizing::Fixed, valign: Default::default(), trim: Default::default(), story: Story::plain("Hello", CharStyle::standard(), ParagraphStyle::standard()) }))
        };
        let mut doc = Document::sample_pages(1);
        let (a, b) = (frame(&mut doc), frame(&mut doc));
        let (ia, ib) = (a.id, b.id);
        doc.pages[0].objects = vec![a];
        let (c, _) = document::items::new_item(&mut doc);
        c.apply(&mut doc).unwrap();
        doc.waiting[0].pages[0].objects = vec![b];
        let size = |doc: &Document, id: Id| match &doc.find_object(id).unwrap().kind { ObjectKind::Text(t) => t.story.runs[0].style.size, _ => panic!() };
        let mut h = History::new();
        let mut new = doc.text_styles.clone();
        let look = Look { chars: CharStyle { size: Length::from_pt(30.0), ..styles::look(&doc, NORMAL).chars }, ..styles::look(&doc, NORMAL) };
        new[0].settings = settings_for(&doc.text_styles, None, &look);
        assert!(set_styles(&mut doc, &mut h, new, Vec::new()));
        assert_eq!(size(&doc, ia), Length::from_pt(30.0));
        doc.activate(1);
        assert_eq!(size(&doc, ib), Length::from_pt(12.0), "only the item it was changed in");
        doc.activate(0);
        assert!(share(&mut doc, &mut h, NORMAL, true));
        doc.activate(1);
        assert_eq!(size(&doc, ib), Length::from_pt(30.0));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.place, 0);
        assert!(share(&mut doc, &mut h, NORMAL, false));
        assert_eq!(size(&doc, ia), Length::from_pt(12.0));
        doc.activate(1);
        assert_eq!(size(&doc, ib), Length::from_pt(12.0));
    }
}
