//! Typing in a text frame (Step 12d): the cursor, the selected text, keys,
//! and the clipboard. No GTK: the window only passes keys, clicks and typed
//! text in, and draws what `view` returns.
//!
//! Every change is a `Command::Replace` of the frame (one undo step); a burst
//! of typing (or of deleting) is joined into one step, so one Ctrl+Z takes
//! back the word just typed, not one letter.

use document::edit::Command;
use document::history::History;
use document::model::{for_each_object, Document, Id, Object, ObjectKind};
use document::text::{self, Caret, CaretMove, CharStyle, ListStyle, Story, TextFrame};
use document::units::Length;
use std::ops::Range;

/// The clipboard type for text with its styles (our own JSON: a `Story`).
pub const TEXT_MIME: &str = "application/x-designapp-text+json";

/// A line break inside a paragraph (Shift+Enter).
pub const LINE_BREAK: char = '\u{2028}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Burst {
    Typing,
    Deleting,
}

/// Editing one text frame.
#[derive(Debug, Clone)]
pub struct TextEdit {
    /// The text frame being edited; of a linked text (Step 22) the first
    /// one, which holds the text.
    pub id: Id,
    /// The frame the cursor is in (one of the linked ones).
    pub shown: Id,
    /// Where the selection started (bytes); equal to the cursor = nothing selected.
    pub anchor: usize,
    pub caret: Caret,
    /// The column kept while moving up and down.
    goal_x: Option<f32>,
    /// A style chosen with nothing selected: the next typed text gets it
    /// (forgotten when the cursor moves).
    pub pending: Option<CharStyle>,
    /// The last change can be joined by the next one of the same kind...
    burst: Option<Burst>,
    /// ...if that change is still the latest undo step (nothing else, like a
    /// style change, was recorded since).
    last_step: Option<u64>,
}

/// What to draw in one frame while editing, in points on its page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextEditView {
    pub page: usize,
    /// A turned frame's matrix: the marks turn with the text.
    pub turn: Option<kurbo::Affine>,
    /// The cursor line: (x, top, bottom), when nothing is selected.
    pub caret: Option<(f64, f64, f64)>,
    /// Highlighted areas of the selected text: (left, top, right, bottom).
    pub selection: Vec<(f64, f64, f64, f64)>,
}

fn frame_of(doc: &Document, id: Id) -> Option<&TextFrame> {
    match &doc.find_object(id)?.kind {
        ObjectKind::Text(t) => Some(t),
        _ => None,
    }
}

/// The start of the character before byte `index`.
fn previous_char(text: &str, index: usize) -> usize {
    text[..index].char_indices().next_back().map_or(0, |(i, _)| i)
}

/// The end of the character after byte `index`.
fn next_char(text: &str, index: usize) -> usize {
    text[index..].chars().next().map_or(index, |c| index + c.len_utf8())
}

/// Ctrl+Backspace: back over spaces, then over one word (or one other sign).
fn previous_word(text: &str, index: usize) -> usize {
    let mut i = index;
    while i > 0 && text[..i].chars().next_back().is_some_and(|c| c.is_whitespace() && c != '\n') {
        i = previous_char(text, i);
    }
    let range = text::word_range(text, previous_char(text, i));
    if range.start < i { range.start } else { previous_char(text, i) }
}

/// Ctrl+Delete: over one word (or one other sign), then over spaces.
fn next_word(text: &str, index: usize) -> usize {
    let range = text::word_range(text, index);
    let mut i = if range.end > index { range.end } else { next_char(text, index) };
    while i < text.len() && text[i..].chars().next().is_some_and(|c| c.is_whitespace() && c != '\n') {
        i = next_char(text, i);
    }
    i
}

/// The text frame under a page point (points), if the object a click there
/// reaches is one: the top-most object hit, looking into groups and frames.
pub fn text_frame_at(doc: &Document, page: usize, at: (f64, f64), tolerance: f64) -> Option<Id> {
    fn find(objects: &[Object], at: (f64, f64), tolerance: f64) -> Option<Id> {
        let top = crate::hit::top_most(objects, at.0, at.1, tolerance)?;
        match &top.kind {
            ObjectKind::Text(_) => Some(top.id),
            _ => find(top.children(), at, tolerance),
        }
    }
    find(&doc.pages.get(page)?.objects, at, tolerance)
}

impl TextEdit {
    /// The edited text's frame at a point of page `page` (points): the one
    /// the cursor is in, or another linked one there or on a page beside.
    /// Its page, itself, and the point on its page.
    pub fn frame_at(&self, doc: &Document, page: usize, at: (f64, f64), tolerance: f64) -> Option<(usize, Id, (f64, f64))> {
        let on = |to: usize| {
            let (dx, dy) = document::pages::offset_between(doc, page, to);
            (at.0 + dx.to_pt(), at.1 + dy.to_pt())
        };
        if !document::flow::is_linked(doc, self.id) {
            let hit = doc.find_object(self.id).is_some_and(|o| crate::hit::hits(o, at.0, at.1, tolerance));
            return hit.then_some((page, self.id, at));
        }
        let (left, top) = *document::pages::canvas_positions(doc).get(page)?;
        let near = document::pages::nearest_page(doc, left + Length::from_pt(at.0), top + Length::from_pt(at.1))?;
        let beside = document::pages::partner(doc, near).map(|p| p.0);
        [Some(page), Some(near), beside].into_iter().flatten().find_map(|p| {
            let at = on(p);
            let mut found = None;
            for_each_object(&doc.pages[p].objects, &mut |o| {
                if self.shows(o) && !o.hidden && crate::hit::hits(o, at.0, at.1, tolerance) {
                    found = Some((p, o.id, at));
                }
            });
            found
        })
    }

    /// Does this object show the edited text?
    fn shows(&self, o: &Object) -> bool {
        matches!(&o.kind, ObjectKind::Text(t) if o.id == self.id || t.flow.placed().is_some_and(|p| p.head == self.id))
    }

    /// Finds the frame the cursor is in (after it moved or the text changed).
    pub fn find_shown(&mut self, doc: &Document) {
        let here = |id: Id| frame_of(doc, id).is_some_and(|f| text::layout_for(doc, id, f).caret_line(self.caret).is_some());
        if !document::flow::is_linked(doc, self.id) {
            self.shown = self.id;
        } else if document::flow::head_of(doc, self.shown) != self.id || !here(self.shown) {
            let all = document::flow::frames_showing(doc, self.id, self.caret.index);
            self.shown = all.iter().copied().find(|f| here(*f)).or(all.last().copied()).unwrap_or(self.id);
        }
    }

    /// Start editing a text frame with the cursor at `index` (or everything selected).
    pub fn new(doc: &Document, id: Id, index: usize, select_all: bool) -> Option<TextEdit> {
        let clicked = id;
        let id = document::flow::head_of(doc, id);
        let frame = frame_of(doc, id)?;
        let len = frame.story.text.len();
        let index = text::floor_boundary(&frame.story.text, index);
        let mut edit = TextEdit {
            id,
            shown: clicked,
            anchor: if select_all { 0 } else { index },
            caret: Caret::at(if select_all { len } else { index }),
            goal_x: None,
            burst: None,
            last_step: None,
            pending: None,
        };
        edit.find_shown(doc);
        Some(edit)
    }

    pub fn frame<'a>(&self, doc: &'a Document) -> Option<&'a TextFrame> {
        frame_of(doc, self.id)
    }

    /// The next typing starts a new undo step (after a style change).
    pub fn break_burst(&mut self) {
        self.burst = None;
    }

    /// The selected bytes (empty: just the cursor).
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret.index)..self.anchor.max(self.caret.index)
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.caret.index
    }

    /// The style new text gets: that of the first selected character, or of
    /// the character before the cursor (at the very start: the first one).
    pub fn typing_style(&self, doc: &Document) -> CharStyle {
        if let (Some(style), false) = (&self.pending, self.has_selection()) {
            return style.clone();
        }
        let Some(frame) = self.frame(doc) else { return CharStyle::standard() };
        let story = &frame.story;
        let range = self.selection();
        let at = if !range.is_empty() || range.start == 0 { range.start } else { previous_char(&story.text, range.start) };
        story.style_at(at).cloned().unwrap_or_else(CharStyle::standard)
    }

    /// After undo/redo or a change elsewhere: keep the cursor inside the text.
    /// False if the frame is gone. (A linked text goes on in its next frame.)
    pub fn refresh(&mut self, doc: &Document) -> bool {
        self.id = document::flow::head_of(doc, self.id);
        let Some(frame) = self.frame(doc) else { return false };
        let text = &frame.story.text;
        self.anchor = text::floor_boundary(text, self.anchor);
        self.caret.index = text::floor_boundary(text, self.caret.index);
        self.burst = None;
        self.pending = None;
        self.find_shown(doc);
        true
    }

    /// Replace the frame's story (one undo step, or joined to the last one
    /// in a burst of typing/deleting), then put the cursor at `caret`.
    fn change(&mut self, doc: &mut Document, history: &mut History, story: Story, caret: usize, burst: Option<Burst>) -> bool {
        let Some(object) = doc.find_object(self.id) else { return false };
        let mut object: Object = object.clone();
        let ObjectKind::Text(frame) = &mut object.kind else { return false };
        if frame.story == story {
            return false;
        }
        frame.story = story;
        let command = Command::Replace { object };
        let joined = burst.is_some() && burst == self.burst && history.latest_step() == self.last_step;
        let done = if joined { history.execute_joined(doc, command) } else { history.execute(doc, command) };
        if done.is_err() {
            return false;
        }
        self.last_step = history.latest_step();
        self.burst = burst;
        self.anchor = caret;
        self.caret = Caret::at(caret);
        self.goal_x = None;
        self.pending = None;
        self.find_shown(doc);
        true
    }

    /// The paragraph the cursor is in (no selection): its number and where it starts.
    fn caret_paragraph(&self, doc: &Document) -> Option<(usize, usize)> {
        if self.has_selection() {
            return None;
        }
        let story = &self.frame(doc)?.story;
        let i = story.paragraph_index(self.caret.index);
        let start = story.text[..self.caret.index].rfind('\n').map_or(0, |n| n + 1);
        Some((i, start))
    }

    /// Changes one paragraph's list as its own undo step; the cursor goes to `caret`.
    fn set_list(&mut self, doc: &mut Document, history: &mut History, story: Story, i: usize, list: ListStyle, caret: usize) -> bool {
        let mut story = story;
        if let Some(p) = story.paragraphs.get_mut(i) {
            p.list = list;
            p.list_start = None;
        }
        self.burst = None;
        self.change(doc, history, story, caret, None)
    }

    /// Typed text replaces the selection (or goes in at the cursor). A
    /// space after "-", "*", "1." or "1)" at the start of a paragraph makes
    /// it a list item (a second undo step: Ctrl+Z gives the typed text back).
    pub fn insert(&mut self, doc: &mut Document, history: &mut History, typed: &str) -> bool {
        let changed = self.insert_text(doc, history, typed);
        if changed && typed == " " {
            if let (Some((i, start)), Some(frame)) = (self.caret_paragraph(doc), self.frame(doc)) {
                let story = &frame.story;
                let list = match &story.text[start..self.caret.index] {
                    "- " | "* " => Some(ListStyle::Bullet(document::text::Bullet::Disc)),
                    "1. " => Some(ListStyle::Number(document::text::Numbering::Decimal)),
                    "1) " => Some(ListStyle::Number(document::text::Numbering::DecimalParen)),
                    _ => None,
                };
                if let Some(list) = list.filter(|_| story.paragraphs.get(i).is_some_and(|p| p.list.is_none())) {
                    let style = self.typing_style(doc);
                    let cut = story.replace(start..self.caret.index, "", &style);
                    return self.set_list(doc, history, cut, i, list, start);
                }
            }
        }
        changed
    }

    fn insert_text(&mut self, doc: &mut Document, history: &mut History, typed: &str) -> bool {
        let Some(frame) = self.frame(doc) else { return false };
        let range = self.selection();
        let style = self.typing_style(doc);
        let story = frame.story.replace(range.clone(), typed, &style);
        // Replacing a selection starts a new undo step.
        let burst = if range.is_empty() { Some(Burst::Typing) } else { None };
        if !range.is_empty() {
            self.burst = None;
        }
        let caret = range.start + typed.len();
        let changed = self.change(doc, history, story, caret, burst);
        if changed && !range.is_empty() {
            self.burst = Some(Burst::Typing);
        }
        changed
    }

    /// Enter: a new paragraph. In an empty list item it ends the list instead.
    pub fn new_paragraph(&mut self, doc: &mut Document, history: &mut History) -> bool {
        if let (Some((i, start)), Some(frame)) = (self.caret_paragraph(doc), self.frame(doc)) {
            let story = &frame.story;
            let empty = story.text[start..].split('\n').next().is_some_and(|t| t.is_empty());
            if empty && story.paragraphs.get(i).is_some_and(|p| !p.list.is_none()) {
                let story = story.clone();
                return self.set_list(doc, history, story, i, ListStyle::None, start);
            }
        }
        self.insert(doc, history, "\n")
    }

    /// "Continue on the next page" (frame, column): what follows the cursor
    /// starts there, as a paragraph of its own.
    pub fn start_next(&mut self, doc: &mut Document, history: &mut History, starts: document::flow::StartsIn) -> bool {
        let Some(frame) = self.frame(doc) else { return false };
        let range = self.selection();
        let style = self.typing_style(doc);
        let text = &frame.story.text;
        // At the start of a paragraph that one goes; elsewhere it is split.
        let at_start = range.is_empty() && (range.start == 0 || text[..range.start].ends_with('\n'));
        let (mut story, caret) = if at_start && range.start > 0 {
            (frame.story.clone(), range.start)
        } else {
            (frame.story.replace(range.clone(), "\n", &style), range.start + 1)
        };
        let i = story.paragraph_index(caret);
        if let Some(p) = story.paragraphs.get_mut(i) {
            p.starts = Some(starts);
        }
        self.burst = None;
        self.change(doc, history, story, caret, None)
    }

    /// Shift+Enter: a new line in the same paragraph.
    pub fn line_break(&mut self, doc: &mut Document, history: &mut History) -> bool {
        self.insert(doc, history, &LINE_BREAK.to_string())
    }

    /// Backspace (Ctrl: a whole word): the selection, or what is before the cursor.
    pub fn backspace(&mut self, doc: &mut Document, history: &mut History, word: bool) -> bool {
        // At the start of a paragraph that starts on a new page (or column):
        // it follows the one before again.
        if let (Some((i, start)), Some(frame)) = (self.caret_paragraph(doc), self.frame(doc)) {
            if start == self.caret.index && frame.story.paragraphs.get(i).is_some_and(|p| p.starts.is_some()) {
                let mut story = frame.story.clone();
                story.paragraphs[i].starts = None;
                self.burst = None;
                return self.change(doc, history, story, start, None);
            }
        }
        // At the start of a list item: its marker goes (Word's way), the text stays.
        if let (Some((i, start)), Some(frame)) = (self.caret_paragraph(doc), self.frame(doc)) {
            if start == self.caret.index && frame.story.paragraphs.get(i).is_some_and(|p| !p.list.is_none()) {
                let story = frame.story.clone();
                return self.set_list(doc, history, story, i, ListStyle::None, start);
            }
        }
        let Some(frame) = self.frame(doc) else { return false };
        let text = &frame.story.text;
        let mut range = self.selection();
        if range.is_empty() {
            if range.start == 0 {
                return false;
            }
            range.start = if word { previous_word(text, range.start) } else { previous_char(text, range.start) };
        }
        self.delete_range(doc, history, range)
    }

    /// Delete (Ctrl: a whole word): the selection, or what is after the cursor.
    pub fn delete(&mut self, doc: &mut Document, history: &mut History, word: bool) -> bool {
        let Some(frame) = self.frame(doc) else { return false };
        let text = &frame.story.text;
        let mut range = self.selection();
        if range.is_empty() {
            if range.end >= text.len() {
                return false;
            }
            range.end = if word { next_word(text, range.end) } else { next_char(text, range.end) };
        }
        self.delete_range(doc, history, range)
    }

    fn delete_range(&mut self, doc: &mut Document, history: &mut History, range: Range<usize>) -> bool {
        let Some(frame) = self.frame(doc) else { return false };
        let style = self.typing_style(doc);
        let story = frame.story.replace(range.clone(), "", &style);
        let burst = if self.has_selection() { None } else { Some(Burst::Deleting) };
        self.change(doc, history, story, range.start, burst)
    }

    /// Arrow keys, Home/End and their Ctrl forms; Shift extends the selection.
    pub fn move_caret(&mut self, doc: &Document, how: CaretMove, extend: bool) {
        let Some(frame) = self.frame(doc) else { return };
        self.burst = None;
        self.pending = None;
        // Left/Right with a selection (no Shift): to its start/end.
        if !extend && self.has_selection() && matches!(how, CaretMove::Left | CaretMove::Right) {
            let r = self.selection();
            let to = if how == CaretMove::Left { r.start } else { r.end };
            self.anchor = to;
            self.caret = Caret::at(to);
            self.goal_x = None;
            self.find_shown(doc);
            return;
        }
        let len = frame.story.text.len();
        let Some(here) = frame_of(doc, self.shown) else { return };
        let layout = text::layout_for(doc, self.shown, here);
        let (mut caret, goal) = layout.move_caret(len, self.caret, how, self.goal_x);
        // Up or down out of a linked frame: into the one before or after.
        if caret == self.caret && matches!(how, CaretMove::Up | CaretMove::Down) && document::flow::is_linked(doc, self.id) {
            let up = how == CaretMove::Up;
            let chain = document::flow::chain_of(doc, self.id);
            let k = chain.iter().position(|f| *f == self.shown).unwrap_or(0);
            let next = |id: Id| {
                let f = frame_of(doc, id)?;
                text::layout_for(doc, id, f).enter(up, goal.unwrap_or(0.0)).map(|c| (id, c))
            };
            let found = if up { chain[..k].iter().rev().find_map(|f| next(*f)) } else { chain[k + 1..].iter().find_map(|f| next(*f)) };
            if let Some((id, c)) = found {
                self.shown = id;
                caret = c;
            }
        }
        self.caret = caret;
        self.goal_x = goal;
        if !extend {
            self.anchor = caret.index;
        }
        self.find_shown(doc);
    }

    /// Ctrl+A: all the text of the frame.
    pub fn select_all(&mut self, doc: &Document) {
        if let Some(frame) = self.frame(doc) {
            self.anchor = 0;
            self.caret = Caret::at(frame.story.text.len());
            self.burst = None;
        }
    }

    /// The frame and cursor position under a point of page `page` (points);
    /// outside every frame of the text: the nearest in the cursor's frame.
    pub fn index_at(&self, doc: &Document, page: usize, at: (f64, f64)) -> Option<(Id, Caret)> {
        let (id, at) = match self.frame_at(doc, page, at, 0.0) {
            Some((_, id, at)) => (id, at),
            None => {
                let own = if document::flow::is_linked(doc, self.id) { document::pages::page_of_object(doc, self.shown)? } else { page };
                let (dx, dy) = document::pages::offset_between(doc, page, own);
                (self.shown, (at.0 + dx.to_pt(), at.1 + dy.to_pt()))
            }
        };
        let frame = frame_of(doc, id)?;
        let layout = text::layout_for(doc, id, frame);
        // A turned frame: the point taken into the frame's own upright space.
        let kind = ObjectKind::Text(frame.clone());
        let at = match document::turn::matrix_pt(&kind) {
            Some(m) => {
                let p = m.inverse() * kurbo::Point::new(at.0, at.1);
                (p.x, p.y)
            }
            None => at,
        };
        Some((id, layout.caret_at((at.0 - frame.x.to_pt()) as f32, (at.1 - frame.y.to_pt()) as f32)))
    }

    /// A click (Shift: extend the selection) or a drag with the button down
    /// (always extends from where it started).
    pub fn click(&mut self, doc: &Document, page: usize, at: (f64, f64), extend: bool) {
        if let Some((shown, caret)) = self.index_at(doc, page, at) {
            self.shown = shown;
            self.caret = caret;
            if !extend {
                self.anchor = caret.index;
            }
            self.goal_x = None;
            self.burst = None;
            self.pending = None;
        }
    }

    /// Double-click: the word; triple-click: the paragraph.
    pub fn select_around(&mut self, doc: &Document, page: usize, at: (f64, f64), paragraph: bool) {
        let Some((_, caret)) = self.index_at(doc, page, at) else { return };
        let Some(frame) = self.frame(doc) else { return };
        let text = &frame.story.text;
        let range = if paragraph { text::paragraph_range(text, caret.index) } else { text::word_range(text, caret.index) };
        self.anchor = range.start;
        self.caret = Caret::at(range.end);
        self.burst = None;
        self.find_shown(doc);
    }

    /// The selection for the clipboard: plain text (a line break inside a
    /// paragraph becomes a line feed) and our JSON with the styles.
    pub fn copy(&self, doc: &Document) -> Option<(String, String)> {
        let frame = self.frame(doc)?;
        let range = self.selection();
        if range.is_empty() {
            return None;
        }
        let piece = frame.story.slice(range);
        let plain = piece.text.replace(LINE_BREAK, "\n");
        let json = serde_json::to_string(&document::styles::StoryClip::of(doc, piece)).ok()?;
        Some((plain, json))
    }

    /// Paste text with its styles (from our own copy).
    pub fn paste_story(&mut self, doc: &mut Document, history: &mut History, json: &str) -> bool {
        let Ok(clip) = serde_json::from_str::<document::styles::StoryClip>(json) else { return false };
        if !clip.story.is_valid() {
            return false;
        }
        // Its styles come along (one step with the paste).
        let (mut piece, styles) = clip.into_doc(doc);
        let Some(frame) = self.frame(doc) else { return false };
        let range = self.selection();
        // The piece's first paragraph joins the one it lands in: its words
        // keep their style's name (owner's answer, 13 Dec).
        if let Some(into) = frame.story.paragraphs.get(frame.story.paragraph_index(range.start)) {
            document::styles::keep_names_when_joining(&mut piece, into);
        }
        let story = frame.story.replace_with(range.clone(), &piece);
        self.burst = None;
        let Some(styles) = styles else { return self.change(doc, history, story, range.start + piece.text.len(), None) };
        let Some(mut object) = doc.find_object(self.id).cloned() else { return false };
        let ObjectKind::Text(f) = &mut object.kind else { return false };
        f.story = story;
        if history.execute(doc, Command::Batch(vec![Command::SetTextStyles { styles }, Command::Replace { object }])).is_err() {
            return false;
        }
        self.last_step = history.latest_step();
        self.anchor = range.start + piece.text.len();
        self.caret = Caret::at(self.anchor);
        self.goal_x = None;
        self.pending = None;
        self.find_shown(doc);
        true
    }

    /// Paste plain text from another program, in the style at the cursor.
    pub fn paste_text(&mut self, doc: &mut Document, history: &mut History, pasted: &str) -> bool {
        let clean = pasted.replace("\r\n", "\n").replace('\r', "\n");
        let clean: String = clean.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        if clean.is_empty() {
            return false;
        }
        self.burst = None;
        let changed = self.insert(doc, history, &clean);
        self.burst = None;
        changed
    }

    /// Editing ends (Esc, a click elsewhere, another tool). A frame left
    /// without text is deleted (joined to the last step, so creating an
    /// empty frame and leaving it leaves nothing behind). True if deleted.
    pub fn finish(&self, doc: &mut Document, history: &mut History) -> bool {
        // (An empty text with several frames stays: they were made on purpose.)
        let empty = self.frame(doc).is_some_and(|f| f.story.text.is_empty()) && document::flow::chain_of(doc, self.id).len() == 1;
        empty && history.execute_joined(doc, Command::Delete { id: self.id }).is_ok()
    }

    /// What to draw on these pages: the cursor in its frame, or the selected
    /// text in each frame showing some of it.
    pub fn view(&self, doc: &Document, pages: &[usize]) -> Vec<TextEditView> {
        self.view_between(doc, pages, &|_| (f64::NEG_INFINITY, f64::INFINITY))
    }

    /// The same, the selection only between two heights of each page
    /// (points; what the window shows).
    pub fn view_between(&self, doc: &Document, pages: &[usize], seen: &dyn Fn(usize) -> (f64, f64)) -> Vec<TextEditView> {
        let range = self.selection();
        let mut out = Vec::new();
        for &page in pages {
            for_each_object(&doc.pages[page].objects, &mut |o| {
                let ObjectKind::Text(frame) = &o.kind else { return };
                let wanted = if range.is_empty() {
                    o.id == self.shown
                } else {
                    let reaches = |p: &document::flow::Piece| range.start <= p.shown.end && range.end >= p.shown.start;
                    self.shows(o) && frame.flow.placed().is_none_or(|p| reaches(p))
                };
                if !wanted || o.hidden {
                    return;
                }
                let layout = text::layout_for(doc, o.id, frame);
                let (fx, fy) = (frame.x.to_pt(), frame.y.to_pt());
                let mut view = TextEditView { page, turn: document::turn::matrix_pt(&o.kind), ..Default::default() };
                if range.is_empty() {
                    view.caret = layout.caret_line(self.caret).map(|(x, top, bottom)| (fx + x as f64, fy + top as f64, fy + bottom as f64));
                } else {
                    let (from, to) = if view.turn.is_none() { seen(page) } else { (f64::NEG_INFINITY, f64::INFINITY) };
                    let rects = layout.selection_rects_between(range.clone(), (from - fy) as f32, (to - fy) as f32).into_iter();
                    view.selection = rects.map(|(l, t, r, b)| (fx + l as f64, fy + t as f64, fx + r as f64, fy + b as f64)).collect();
                }
                out.push(view);
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::text::{ParagraphStyle, TextSizing};

    fn setup(text: &str) -> (Document, History, TextEdit) {
        let mut doc = Document::sample_pages(1);
        let id = doc.new_id();
        let frame = TextFrame { flow: Default::default(), turn: Default::default(),
            x: Length::from_mm(10.0),
            y: Length::from_mm(10.0),
            width: Length::from_mm(80.0),
            height: Length::from_mm(10.0),
            sizing: TextSizing::AutoHeight,
            valign: document::text::VerticalAlign::Top, trim: Default::default(),
            story: Story::plain(text, CharStyle::standard(), ParagraphStyle::standard()),
        };
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Text(frame)));
        let edit = TextEdit::new(&doc, id, text.len(), false).unwrap();
        (doc, History::new(), edit)
    }

    fn text_of(doc: &Document, e: &TextEdit) -> String {
        e.frame(doc).unwrap().story.text.clone()
    }

    #[test]
    fn lists_start_by_typing_and_end_with_enter_or_backspace() {
        use document::text::{Bullet, Numbering};
        let list_of = |doc: &Document, e: &TextEdit, i: usize| e.frame(doc).unwrap().story.paragraphs[i].list;
        let (mut doc, mut h, mut e) = setup("");
        // "- " starts a bulleted item; Ctrl+Z gives the typed "- " back.
        e.insert(&mut doc, &mut h, "-");
        e.insert(&mut doc, &mut h, " ");
        assert_eq!((text_of(&doc, &e), list_of(&doc, &e, 0)), (String::new(), ListStyle::Bullet(Bullet::Disc)));
        h.undo(&mut doc).unwrap();
        e.refresh(&doc);
        assert_eq!((text_of(&doc, &e), list_of(&doc, &e, 0)), ("- ".to_string(), ListStyle::None));
        h.redo(&mut doc).unwrap();
        e.refresh(&doc);
        e.caret = Caret::at(0);
        e.anchor = 0;
        // Typing, Enter: the next item; Enter on the empty item ends the list.
        e.insert(&mut doc, &mut h, "Milk");
        e.new_paragraph(&mut doc, &mut h);
        assert_eq!(list_of(&doc, &e, 1), ListStyle::Bullet(Bullet::Disc));
        e.new_paragraph(&mut doc, &mut h);
        assert_eq!((text_of(&doc, &e), list_of(&doc, &e, 1)), ("Milk\n".to_string(), ListStyle::None));
        // "1. " numbers; Backspace at an item's start takes only the marker away.
        e.insert(&mut doc, &mut h, "1.");
        e.insert(&mut doc, &mut h, " ");
        assert_eq!(list_of(&doc, &e, 1), ListStyle::Number(Numbering::Decimal));
        e.insert(&mut doc, &mut h, "Eggs");
        e.caret = Caret::at(5);
        e.anchor = 5;
        e.backspace(&mut doc, &mut h, false);
        assert_eq!((text_of(&doc, &e), list_of(&doc, &e, 1)), ("Milk\nEggs".to_string(), ListStyle::None));
    }

    #[test]
    fn typing_is_one_undo_step_per_burst() {
        let (mut doc, mut h, mut e) = setup("Hi");
        for c in [" ", "t", "h", "e", "r", "e"] {
            e.insert(&mut doc, &mut h, c);
        }
        assert_eq!(text_of(&doc, &e), "Hi there");
        e.backspace(&mut doc, &mut h, false);
        e.backspace(&mut doc, &mut h, false);
        assert_eq!(text_of(&doc, &e), "Hi the");
        // One undo brings the deleted letters back, the next the typing.
        h.undo(&mut doc).unwrap();
        assert_eq!(text_of(&doc, &e), "Hi there");
        h.undo(&mut doc).unwrap();
        assert_eq!(text_of(&doc, &e), "Hi");
    }

    #[test]
    fn other_actions_split_the_typing_into_steps() {
        let (mut doc, mut h, mut e) = setup("");
        e.insert(&mut doc, &mut h, "a");
        e.insert(&mut doc, &mut h, "b");
        // Something else is recorded in between (a style change).
        let other = Command::Replace { object: doc.find_object(e.id).unwrap().clone() };
        h.execute(&mut doc, other).unwrap();
        e.insert(&mut doc, &mut h, "c");
        e.insert(&mut doc, &mut h, "d");
        h.undo(&mut doc).unwrap();
        assert_eq!(text_of(&doc, &e), "ab", "only the last typing is undone");
    }

    #[test]
    fn enter_and_shift_enter() {
        let (mut doc, mut h, mut e) = setup("ab");
        e.caret = Caret::at(1);
        e.anchor = 1;
        e.new_paragraph(&mut doc, &mut h);
        e.line_break(&mut doc, &mut h);
        assert_eq!(text_of(&doc, &e), "a\n\u{2028}b");
        assert_eq!(e.frame(&doc).unwrap().story.paragraphs.len(), 2);
        assert_eq!(e.caret.index, 1 + 1 + LINE_BREAK.len_utf8());
    }

    #[test]
    fn selections_are_replaced_and_moved_over() {
        let (mut doc, mut h, mut e) = setup("one two three");
        e.select_around(&doc, 0, (Length::from_mm(10.0).to_pt() + 1.0, Length::from_mm(10.0).to_pt() + 5.0), false);
        assert_eq!(e.selection(), 0..3);
        e.insert(&mut doc, &mut h, "1");
        assert_eq!(text_of(&doc, &e), "1 two three");
        e.move_caret(&doc, CaretMove::TextEnd, false);
        e.move_caret(&doc, CaretMove::WordLeft, true);
        assert_eq!(e.selection(), 6..11);
        e.move_caret(&doc, CaretMove::Left, false);
        assert_eq!(e.caret.index, 6);
        e.backspace(&mut doc, &mut h, true);
        assert_eq!(text_of(&doc, &e), "1 three");
        e.select_all(&doc);
        assert_eq!(e.selection(), 0..7);
    }

    #[test]
    fn copy_and_paste_keep_styles_inside_the_app() {
        let (mut doc, mut h, mut e) = setup("Hello world");
        e.anchor = 0;
        e.caret = Caret::at(5);
        let (plain, json) = e.copy(&doc).unwrap();
        assert_eq!(plain, "Hello");
        e.move_caret(&doc, CaretMove::TextEnd, false);
        assert!(e.paste_story(&mut doc, &mut h, &json));
        assert_eq!(text_of(&doc, &e), "Hello worldHello");
        assert!(e.paste_text(&mut doc, &mut h, "\r\nX\u{7}"));
        assert_eq!(text_of(&doc, &e), "Hello worldHello\nX");
    }

    #[test]
    fn an_empty_frame_is_removed_when_editing_ends() {
        let (mut doc, mut h, mut e) = setup("x");
        e.backspace(&mut doc, &mut h, false);
        assert!(e.finish(&mut doc, &mut h));
        assert!(doc.find_object(e.id).is_none());
        // One undo: the letter and the frame are back.
        h.undo(&mut doc).unwrap();
        assert_eq!(text_of(&doc, &e), "x");
    }

    #[test]
    fn the_view_shows_a_cursor_or_a_selection() {
        let (doc, _, mut e) = setup("Hello");
        let v = e.view(&doc, &[0]).remove(0);
        let (x, top, bottom) = v.caret.unwrap();
        assert!(x > Length::from_mm(10.0).to_pt() && bottom > top);
        e.anchor = 0;
        let v = e.view(&doc, &[0]).remove(0);
        assert!(v.caret.is_none() && v.selection.len() == 1);
    }
}
