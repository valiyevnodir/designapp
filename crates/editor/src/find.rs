//! Find and replace (Step 19b): every text frame of the document is
//! searched (also inside groups and frames; hidden objects are not), page by
//! page, frames from the top of the page down. Plain text, or patterns
//! (regular expressions, the `regex` crate's syntax) where `$1`, `$2` in the
//! replacement put back pieces of the match. Replaced text takes the style of
//! the first letter it replaces; Replace all is one undo step.

use document::edit::Command;
use document::history::History;
use document::model::{Document, Id, Object, ObjectKind};
use regex::{Regex, RegexBuilder};
use std::ops::Range;

/// What to look for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub match_case: bool,
    pub whole_words: bool,
    /// `text` is a pattern (regular expression).
    pub patterns: bool,
}

/// A prepared search.
pub struct Search {
    re: Regex,
    whole_words: bool,
    patterns: bool,
}

/// One match: the item and its page, the text frame and the bytes of its story.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The place of the item (`document::items`) it is in.
    pub item: usize,
    pub page: usize,
    pub id: Id,
    pub range: Range<usize>,
}

impl Search {
    /// None for an empty search; Err with the reason for a broken pattern.
    pub fn new(q: &Query) -> Result<Option<Search>, String> {
        if q.text.is_empty() {
            return Ok(None);
        }
        let pattern = if q.patterns { q.text.clone() } else { regex::escape(&q.text) };
        RegexBuilder::new(&pattern)
            .case_insensitive(!q.match_case)
            .multi_line(true)
            .size_limit(1 << 22)
            .build()
            .map(|re| Some(Search { re, whole_words: q.whole_words, patterns: q.patterns }))
            .map_err(|e| match e {
                regex::Error::Syntax(s) => s.lines().last().unwrap_or_default().trim().trim_start_matches("error: ").to_string(),
                other => other.to_string(),
            })
    }

    /// The matches in one text (never empty ones; with Whole words only
    /// those with no letter or digit right before or after them).
    pub fn matches(&self, text: &str) -> Vec<Range<usize>> {
        let wordy = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        self.re
            .find_iter(text)
            .map(|m| m.range())
            .filter(|r| !r.is_empty())
            .filter(|r| !self.whole_words || (!wordy(text[..r.start].chars().next_back()) && !wordy(text[r.end..].chars().next())))
            .collect()
    }

    /// The text a match is replaced with: `with` as it is, or with patterns
    /// its `$1`, `${name}` filled in from the match (`$$` = a dollar sign).
    pub fn replacement(&self, text: &str, range: &Range<usize>, with: &str) -> String {
        if !self.patterns {
            return with.to_string();
        }
        match self.re.captures_at(text, range.start) {
            Some(caps) if caps.get(0).is_some_and(|m| m.range() == *range) => {
                let mut out = String::new();
                caps.expand(with, &mut out);
                out
            }
            _ => with.to_string(),
        }
    }
}

/// The visible text frames in search order: page by page, the frames of a
/// page from the top down (left to right when level).
pub fn frames_in_order(doc: &Document) -> Vec<(usize, Id)> {
    frames_on(&doc.pages)
}

/// The same for every item, one after the other (while a master is edited:
/// only what is shown).
pub fn all_frames_in_order(doc: &Document) -> Vec<Id> {
    if doc.editing.is_some() {
        return frames_on(&doc.pages).into_iter().map(|(_, id)| id).collect();
    }
    doc.items().flat_map(|(_, pages, _)| frames_on(pages)).map(|(_, id)| id).collect()
}

fn frames_on(pages: &[document::model::Page]) -> Vec<(usize, Id)> {
    let mut out = Vec::new();
    for (page, p) in pages.iter().enumerate() {
        let mut frames: Vec<&Object> = Vec::new();
        text_frames(&p.objects, &mut frames);
        frames.sort_by_key(|o| match &o.kind {
            ObjectKind::Text(t) => (t.y.units(), t.x.units()),
            _ => (0, 0),
        });
        out.extend(frames.into_iter().map(|o| (page, o.id)));
    }
    out
}

/// Every match in the file, item by item, in search order (each frame's
/// matches from its start).
pub fn find_all(doc: &Document, search: &Search) -> Vec<Found> {
    if doc.waiting.is_empty() || doc.editing.is_some() {
        return find_in_item(doc, search);
    }
    let mut all = doc.clone();
    let mut out = Vec::new();
    for item in 0..doc.item_count() {
        all.activate(item);
        out.extend(find_in_item(&all, search));
    }
    out
}

fn find_in_item(doc: &Document, search: &Search) -> Vec<Found> {
    let item = doc.place;
    let mut out = Vec::new();
    for (page, id) in frames_in_order(doc) {
        let Some(ObjectKind::Text(t)) = doc.find_object(id).map(|o| &o.kind) else { continue };
        let linked = document::flow::is_linked(doc, id);
        // A linked text: each match is on the page of the frame showing it.
        let places = if linked { pages_of(doc, id) } else { Vec::new() };
        out.extend(search.matches(&t.story.text).into_iter().map(|range| {
            let page = places.iter().rev().find(|p| p.0 <= range.start).map_or(page, |p| p.1);
            Found { item, page, id, range }
        }));
    }
    out
}

/// For a linked text: from which byte on it stands on which page.
fn pages_of(doc: &Document, head: Id) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (page, p) in doc.pages.iter().enumerate() {
        document::model::for_each_object(&p.objects, &mut |o| {
            if let ObjectKind::Text(t) = &o.kind {
                if let Some(piece) = t.flow.placed().filter(|p| p.head == head && !p.is_empty()) {
                    out.push((piece.shown.start, page));
                }
            }
        });
    }
    out.sort();
    out
}

/// The visible text frames among the objects (into groups and frames).
fn text_frames<'a>(objects: &'a [Object], out: &mut Vec<&'a Object>) {
    for o in objects.iter().filter(|o| !o.hidden) {
        if matches!(o.kind, ObjectKind::Text(_)) {
            out.push(o);
        }
        text_frames(o.children(), out);
    }
}

/// Replaces the given matches (one, or all) as ONE undo step. Each takes
/// the style of the first letter it replaces. Returns how many were
/// replaced (0: nothing changed).
pub fn replace(doc: &mut Document, history: &mut History, search: &Search, found: &[Found], with: &str) -> usize {
    let mut items: Vec<usize> = found.iter().map(|f| f.item).collect();
    items.sort();
    items.dedup();
    let (home, mut commands, mut count) = (doc.place, Vec::new(), 0);
    for item in items {
        if !doc.activate(item) {
            continue;
        }
        let here: Vec<Found> = found.iter().filter(|f| f.item == item).cloned().collect();
        let (list, n) = replacements(doc, search, &here, with);
        count += n;
        if item == home {
            commands.extend(list);
        } else if !list.is_empty() {
            commands.push(Command::InItem { item: doc.item.id, command: Box::new(Command::Batch(list)) });
        }
    }
    doc.activate(home);
    if commands.is_empty() || history.execute(doc, Command::Batch(commands)).is_err() {
        return 0;
    }
    count
}

/// The commands for the matches in the active item, and how many there are.
fn replacements(doc: &Document, search: &Search, found: &[Found], with: &str) -> (Vec<Command>, usize) {
    let mut ids: Vec<Id> = found.iter().map(|f| f.id).collect();
    ids.dedup();
    ids.sort();
    ids.dedup();
    let mut commands = Vec::new();
    let mut count = 0;
    for id in ids {
        let Some(object) = doc.find_object(id) else { continue };
        let ObjectKind::Text(t) = &object.kind else { continue };
        let mut ranges: Vec<&Range<usize>> = found.iter().filter(|f| f.id == id).map(|f| &f.range).collect();
        ranges.sort_by_key(|r| std::cmp::Reverse(r.start));
        let text = t.story.text.clone();
        let mut story = t.story.clone();
        let mut last_start = usize::MAX;
        for r in ranges {
            // Never two overlapping changes, never outside the text.
            if r.end > last_start || r.end > text.len() || !text.is_char_boundary(r.start) || !text.is_char_boundary(r.end) {
                continue;
            }
            last_start = r.start;
            let new = search.replacement(&text, r, with);
            let style = story.style_at(r.start).cloned().unwrap_or_else(document::text::CharStyle::standard);
            story = story.replace(r.clone(), &new, &style);
            count += 1;
        }
        let mut changed = object.clone();
        if let ObjectKind::Text(t) = &mut changed.kind {
            t.story = story;
        }
        if changed != *object {
            commands.push(Command::Replace { object: changed });
        }
    }
    (commands, count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::model::{Document, Object, ObjectKind};
    use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing, VerticalAlign};
    use document::units::Length;

    fn text_frame(doc: &mut Document, text: &str, y_mm: f64) -> Object {
        Object::new(doc.new_id(), ObjectKind::Text(TextFrame {
            flow: Default::default(), turn: Default::default(),
            x: Length::from_mm(10.0),
            y: Length::from_mm(y_mm),
            width: Length::from_mm(100.0),
            height: Length::from_mm(10.0),
            sizing: TextSizing::AutoHeight,
            valign: VerticalAlign::Top,
            trim: Default::default(),
            story: Story::plain(text, CharStyle::standard(), ParagraphStyle::standard()),
        }))
    }

    fn query(text: &str) -> Query {
        Query { text: text.into(), ..Query::default() }
    }

    fn texts(doc: &Document) -> Vec<String> {
        doc.pages[0]
            .objects
            .iter()
            .filter_map(|o| match &o.kind {
                ObjectKind::Text(t) => Some(t.story.text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn finds_in_reading_order_with_the_options() {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        // Added lower frame first: the upper one still comes first.
        let o = text_frame(&mut doc, "Cat and concat", 50.0);
        doc.pages[0].objects.push(o);
        let o = text_frame(&mut doc, "the cat", 20.0);
        doc.pages[0].objects.push(o);
        let lower = doc.pages[0].objects[0].id;
        let upper = doc.pages[0].objects[1].id;
        let s = Search::new(&query("cat")).unwrap().unwrap();
        let found = find_all(&doc, &s);
        assert_eq!(found.iter().map(|f| (f.id, f.range.start)).collect::<Vec<_>>(), vec![(upper, 4), (lower, 0), (lower, 11)]);
        let s = Search::new(&Query { match_case: true, ..query("cat") }).unwrap().unwrap();
        assert_eq!(find_all(&doc, &s).len(), 2);
        let s = Search::new(&Query { whole_words: true, ..query("cat") }).unwrap().unwrap();
        assert_eq!(find_all(&doc, &s).len(), 2);
        // Signs at the edges still work as whole words; special signs are plain text.
        let s = Search::new(&Query { whole_words: true, ..query("4.50") }).unwrap().unwrap();
        assert_eq!(s.matches("tea 4.50, 14.50 and 4x50").len(), 1);
        assert!(Search::new(&query("")).unwrap().is_none());
        assert!(Search::new(&Query { patterns: true, ..query("(") }).is_err());
    }

    #[test]
    fn replace_all_is_one_step_and_keeps_the_style() {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        let mut bold = CharStyle::standard();
        bold.weight = 700;
        let mut o = text_frame(&mut doc, "", 20.0);
        if let ObjectKind::Text(t) = &mut o.kind {
            t.story = Story::from_pieces(&[("price ", CharStyle::standard()), ("10 mm", bold.clone()), (" and 25 mm", CharStyle::standard())], ParagraphStyle::standard());
        }
        doc.pages[0].objects.push(o);
        let o = text_frame(&mut doc, "3 mm", 40.0);
        doc.pages[0].objects.push(o);
        let mut history = History::default();
        let s = Search::new(&Query { patterns: true, ..query(r"(\d+) mm") }).unwrap().unwrap();
        let found = find_all(&doc, &s);
        assert_eq!(found.len(), 3);
        assert_eq!(replace(&mut doc, &mut history, &s, &found, "$1 cm"), 3);
        assert_eq!(texts(&doc), vec!["price 10 cm and 25 cm", "3 cm"]);
        // "10 cm" took the bold of the "1" it replaced.
        let ObjectKind::Text(t) = &doc.pages[0].objects[0].kind else { panic!() };
        assert_eq!(t.story.style_at(6).map(|s| s.weight), Some(700));
        assert_eq!(t.story.style_at(16).map(|s| s.weight), Some(400));
        // One undo puts everything back.
        history.undo(&mut doc).unwrap();
        assert_eq!(texts(&doc), vec!["price 10 mm and 25 mm", "3 mm"]);
    }
}
