//! The story editor's text (Step 22): a whole text in one readable size and
//! one column, however it is set on the pages, with its bold and italic
//! letters, its lists, and where it starts in a new column, frame or page.
//! Each paragraph is laid out on its own, and only when it is looked at, so
//! a whole book opens at once. Places here are byte places of the story, the
//! same as on the pages.

use document::flow::StartsIn;
use document::model::{Document, Id};
use document::text::{self, Caret, CaretMove, CharStyle, EditLayout, LineSpacing, ListStyle, ParagraphStyle, Run, Story, TextFrame, TextSizing};
use document::units::Length;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// Space under a paragraph, and the room for a "starts on" line above one.
const BELOW: f64 = 8.0;
const START_LINE: f64 = 22.0;

/// One paragraph.
struct Para {
    range: Range<usize>,
    /// What decides its look here: the same = the layout is still right.
    look: u64,
    /// Its letters start here (from the top of the text) and take this height
    /// (a guess until it is laid out).
    top: f64,
    height: f64,
    starts: Option<StartsIn>,
    style: Option<String>,
    laid: Option<Arc<EditLayout>>,
}

/// The text as the story editor shows it.
#[derive(Default)]
pub struct StoryView {
    width: f64,
    size: f64,
    paras: Vec<Para>,
    height: f64,
}

/// A paragraph to draw.
pub struct ShownPara {
    pub top: f64,
    pub layout: Arc<EditLayout>,
    /// Its named style (None: Normal).
    pub style: Option<String>,
    pub starts: Option<StartsIn>,
}

/// The letters' look here: the built-in font (the text's own font for
/// letters it lacks), only weight and slant kept.
fn letters(style: &CharStyle, size: f64) -> CharStyle {
    let standard = CharStyle::standard();
    let family = if style.family == standard.family { standard.family.clone() } else { format!("\"{}\", \"{}\"", standard.family, style.family) };
    CharStyle { family, weight: if style.weight >= 600 { 700 } else { 400 }, italic: style.italic, size: Length::from_pt(size), ..standard }
}

impl StoryView {
    /// The story as it is now, for this width and letter size; paragraphs
    /// that did not change keep their layout.
    pub fn update(&mut self, story: &Story, width: f64, size: f64) {
        let same = self.width == width && self.size == size;
        (self.width, self.size) = (width, size);
        let numbers = text::list_numbers(&story.paragraphs);
        let mut new = Vec::with_capacity(story.paragraphs.len());
        let mut runs = story.runs.iter();
        let mut run = runs.next();
        let mut run_left = run.map_or(0, |r| r.len);
        let mut start = 0;
        for (i, letters) in story.text.split('\n').enumerate() {
            let range = start..start + letters.len();
            start = range.end + 1;
            let p = story.paragraphs.get(i);
            let mut look = std::hash::DefaultHasher::new();
            letters.hash(&mut look);
            // The runs of this paragraph and the line feed after it.
            let mut left = letters.len() + 1;
            while left > 0 {
                let Some(r) = run else { break };
                let used = left.min(run_left);
                if used > 0 {
                    (used, r.style.weight >= 600, r.style.italic, &r.style.family).hash(&mut look);
                }
                left -= used;
                run_left -= used;
                if run_left == 0 {
                    run = runs.next();
                    run_left = run.map_or(0, |r| r.len);
                }
            }
            if let Some(p) = p.filter(|p| !p.list.is_none()) {
                format!("{:?} {}", p.list, numbers.get(i).copied().unwrap_or(1)).hash(&mut look);
            }
            let look = look.finish();
            let lines = (letters.chars().count() as f64 * size * 0.48 / width.max(1.0)).ceil().max(1.0);
            let height = lines * size * 1.4;
            new.push(Para { range, look, top: 0.0, height, starts: p.and_then(|p| p.starts), style: p.and_then(|p| p.style.clone()), laid: None });
        }
        // Layouts still right: from the front and from the back.
        if same {
            let old = &mut self.paras;
            let front = new.iter().zip(old.iter()).take_while(|(a, b)| a.look == b.look && a.range == b.range).count();
            let back = new[front..].iter().rev().zip(old[front.min(old.len())..].iter().rev()).take_while(|(a, b)| a.look == b.look).count();
            let (n, o) = (new.len(), old.len());
            for k in (0..front).map(|k| (k, k)).chain((1..=back).map(|k| (n - k, o - k))) {
                new[k.0].height = old[k.1].height;
                new[k.0].laid = old[k.1].laid.take();
            }
        }
        self.paras = new;
        self.place();
    }

    /// All of it (as far as known).
    pub fn height(&self) -> f64 {
        self.height
    }

    fn place(&mut self) {
        let mut y = 0.0;
        for p in &mut self.paras {
            if p.starts.is_some() {
                y += START_LINE;
            }
            p.top = y;
            y += p.height + BELOW;
        }
        self.height = y;
    }

    /// Lays out one paragraph (false: it already is).
    fn lay(&mut self, doc: &Document, id: Id, story: &Story, i: usize) -> bool {
        let p = &mut self.paras[i];
        if p.laid.is_some() {
            return false;
        }
        let mut piece = story.slice(p.range.clone());
        for r in &mut piece.runs {
            r.style = letters(&r.style, self.size);
        }
        if piece.runs.is_empty() {
            let style = story.style_at(p.range.start).cloned().unwrap_or_else(CharStyle::standard);
            piece.runs = vec![Run { len: 0, style: letters(&style, self.size) }];
        }
        let own = story.paragraphs.get(i);
        let list = own.map_or(ListStyle::None, |p| p.list);
        let number = matches!(list, ListStyle::Number(_)).then(|| text::list_numbers(&story.paragraphs).get(i).copied()).flatten();
        piece.paragraphs = vec![ParagraphStyle { list, list_start: number, spacing: LineSpacing::Percent(1400), ..ParagraphStyle::standard() }];
        let frame = TextFrame {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_pt(self.width),
            height: Length::ZERO,
            sizing: TextSizing::AutoHeight,
            valign: Default::default(),
            trim: Default::default(),
            story: piece,
            flow: Default::default(),
            turn: Default::default(),
        };
        let laid = text::layout_for(doc, id, &frame);
        p.height = laid.height as f64;
        p.laid = Some(laid);
        true
    }

    fn para_at(&self, index: usize) -> usize {
        self.paras.partition_point(|p| p.range.start <= index).saturating_sub(1)
    }

    /// The paragraphs between two heights, laid out.
    pub fn shown(&mut self, doc: &Document, id: Id, story: &Story, from: f64, to: f64) -> Vec<ShownPara> {
        let first = self.paras.partition_point(|p| p.top + p.height < from);
        // Real heights differ from the guesses: on until the bottom is reached.
        let (mut i, mut y, mut changed) = (first, self.paras.get(first).map_or(0.0, |p| p.top), false);
        while i < self.paras.len() && y < to {
            changed |= self.lay(doc, id, story, i);
            y += self.paras[i].height + BELOW + if self.paras[i].starts.is_some() { START_LINE } else { 0.0 };
            i += 1;
        }
        if changed {
            self.place();
        }
        let shown = self.paras[first..i].iter();
        shown.filter_map(|p| Some(ShownPara { top: p.top, layout: p.laid.clone()?, style: p.style.clone(), starts: p.starts })).collect()
    }

    /// Paragraph `i` laid out, and its top.
    fn laid(&mut self, doc: &Document, id: Id, story: &Story, i: usize) -> Option<(Arc<EditLayout>, f64)> {
        if i >= self.paras.len() {
            return None;
        }
        if self.lay(doc, id, story, i) {
            self.place();
        }
        Some((self.paras[i].laid.clone()?, self.paras[i].top))
    }

    /// The cursor's line: x, top, bottom.
    pub fn caret_line(&mut self, doc: &Document, id: Id, story: &Story, caret: Caret) -> Option<(f64, f64, f64)> {
        let i = self.para_at(caret.index);
        let (layout, top) = self.laid(doc, id, story, i)?;
        let start = self.paras[i].range.start;
        let (x, a, b) = layout.caret_line(Caret { index: caret.index - start, ..caret })?;
        Some((x as f64, top + a as f64, top + b as f64))
    }

    /// The cursor place nearest to a point.
    pub fn caret_at(&mut self, doc: &Document, id: Id, story: &Story, x: f64, y: f64) -> Caret {
        let i = self.paras.partition_point(|p| p.top + p.height + BELOW / 2.0 <= y).min(self.paras.len().saturating_sub(1));
        let Some((layout, top)) = self.laid(doc, id, story, i) else { return Caret::default() };
        let c = layout.caret_at(x as f32, (y - top) as f32);
        Caret { index: self.paras[i].range.start + c.index, ..c }
    }

    /// The highlight of the selected letters between two heights.
    pub fn selection_rects(&mut self, doc: &Document, id: Id, story: &Story, range: Range<usize>, from: f64, to: f64) -> Vec<[f64; 4]> {
        let mut out = Vec::new();
        for i in self.para_at(range.start)..self.paras.len() {
            let p = &self.paras[i];
            if p.range.start >= range.end || p.top > to {
                break;
            }
            if p.top + p.height < from {
                continue;
            }
            let own = range.start.max(p.range.start) - p.range.start..range.end.min(p.range.end).max(p.range.start) - p.range.start;
            let Some((layout, top)) = self.laid(doc, id, story, i) else { continue };
            let rects = layout.selection_rects(own).into_iter();
            out.extend(rects.map(|(l, t, r, b)| [l as f64, top + t as f64, r as f64, top + b as f64]));
        }
        out
    }

    /// Moves the cursor along the lines shown here. `goal_x` keeps the
    /// column while going up and down.
    pub fn move_caret(&mut self, doc: &Document, id: Id, story: &Story, caret: Caret, how: CaretMove, goal_x: Option<f32>) -> (Caret, Option<f32>) {
        let i = self.para_at(caret.index);
        let Some((layout, _)) = self.laid(doc, id, story, i) else { return (caret, None) };
        let Range { start, end } = self.paras[i].range;
        let local = Caret { index: caret.index - start, ..caret };
        let here = |c: Caret| Caret { index: start + c.index, ..c };
        let other = |view: &mut StoryView, k: usize, x: f32, bottom: bool| {
            let (l, _) = view.laid(doc, id, story, k)?;
            let c = l.caret_at(x, if bottom { l.height - 1.0 } else { 1.0 });
            Some(Caret { index: view.paras[k].range.start + c.index, ..c })
        };
        match how {
            CaretMove::TextStart => (Caret::at(0), None),
            CaretMove::TextEnd => (Caret::at(story.text.len()), None),
            CaretMove::Up | CaretMove::Down => {
                let Some((x, top, bottom)) = layout.caret_line(local) else { return (caret, goal_x) };
                let x = goal_x.unwrap_or(x);
                let up = how == CaretMove::Up;
                let last = i + 1 == self.paras.len();
                let moved = match up {
                    true if top > 0.5 => here(layout.move_caret(end - start, local, how, Some(x)).0),
                    false if bottom < layout.height - 0.5 => here(layout.move_caret(end - start, local, how, Some(x)).0),
                    true if i == 0 => Caret::at(0),
                    false if last => Caret::at(story.text.len()),
                    true => other(self, i - 1, x, true).unwrap_or(caret),
                    false => other(self, i + 1, x, false).unwrap_or(caret),
                };
                (moved, Some(x))
            }
            _ => {
                let (c, _) = layout.move_caret(end - start, local, how, None);
                let moved = match how {
                    CaretMove::Left | CaretMove::WordLeft if c.index == local.index && start > 0 => Caret::at(start - 1),
                    CaretMove::Right | CaretMove::WordRight if c.index == local.index && end < story.text.len() => Caret::at(end + 1),
                    _ => here(c),
                };
                (moved, None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> (Document, Id, Story) {
        let mut doc = Document::sample_pages(1);
        let id = doc.new_id();
        let big = CharStyle { size: Length::from_pt(60.0), ..CharStyle::standard() };
        let bold = CharStyle { weight: 700, ..CharStyle::standard() };
        let words = "several words to fill the lines of a paragraph ".repeat(6);
        let story = Story::from_pieces(&[("Heading\n", big), (&words, CharStyle::standard()), ("bold\n\nlast", bold)], ParagraphStyle::standard());
        (doc, id, story)
    }

    #[test]
    fn one_readable_size_whatever_the_pages_have() {
        let (doc, id, story) = book();
        let mut v = StoryView::default();
        v.update(&story, 200.0, 15.0);
        let shown = v.shown(&doc, id, &story, 0.0, 10_000.0);
        assert_eq!(shown.len(), 4);
        assert!(shown.iter().flat_map(|p| &p.layout.runs).all(|r| (r.size - 15.0).abs() < 0.01));
        let weights: std::collections::HashSet<String> = shown[1].layout.runs.iter().map(|r| format!("{:?}", r.variations)).collect();
        assert_eq!(weights.len(), 2, "the bold word stays bold");
        assert!(shown.windows(2).all(|w| w[1].top >= w[0].top + w[0].layout.height as f64));
    }

    #[test]
    fn the_cursor_walks_through_every_place_and_back() {
        let (doc, id, story) = book();
        let mut v = StoryView::default();
        v.update(&story, 200.0, 15.0);
        for (there, back) in [(CaretMove::Right, CaretMove::Left), (CaretMove::Down, CaretMove::Up), (CaretMove::WordRight, CaretMove::WordLeft)] {
            let (mut c, mut goal, mut n) = (Caret::at(0), None, 0);
            while c.index < story.text.len() {
                let next = v.move_caret(&doc, id, &story, c, there, goal);
                assert!(next.0.index > c.index || next.0 != c, "stuck at {c:?} going {there:?}");
                (c, goal) = next;
                n += 1;
                assert!(n < 2000);
            }
            (goal, n) = (None, 0);
            while c.index > 0 {
                (c, goal) = v.move_caret(&doc, id, &story, c, back, goal);
                n += 1;
                assert!(n < 2000, "stuck at {c:?} going {back:?}");
            }
        }
        // A click where the cursor is drawn finds the same place.
        for at in [0, 3, 7, 8, 100, 200, story.text.len()] {
            let (x, top, bottom) = v.caret_line(&doc, id, &story, Caret::at(at)).unwrap();
            assert_eq!(v.caret_at(&doc, id, &story, x, (top + bottom) / 2.0).index, at);
        }
    }

    #[test]
    fn typing_lays_out_only_its_paragraph() {
        let (doc, id, story) = book();
        let mut v = StoryView::default();
        v.update(&story, 200.0, 15.0);
        v.shown(&doc, id, &story, 0.0, 10_000.0);
        let style = CharStyle::standard();
        let typed = story.replace(20..20, "x", &style);
        v.update(&typed, 200.0, 15.0);
        assert_eq!(v.paras.iter().map(|p| p.laid.is_some()).collect::<Vec<_>>(), [true, false, true, true]);
        // The places after it moved on with the text.
        assert_eq!(v.paras[3].range.end, typed.text.len());
        let end = v.caret_line(&doc, id, &typed, Caret::at(typed.text.len())).unwrap();
        assert!(end.1 > 0.0);
        // A new paragraph in the middle.
        let split = typed.replace(30..30, "\n", &style);
        v.update(&split, 200.0, 15.0);
        assert_eq!(v.paras.len(), 5);
        assert!(v.paras[0].laid.is_some() && v.paras[1].laid.is_none() && v.paras[4].laid.is_some());
        let all = v.selection_rects(&doc, id, &split, 0..split.text.len(), 0.0, 10_000.0);
        assert!(all.len() > 4);
    }
}
