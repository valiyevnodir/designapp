//! Text styles for the panel and the keys (Step 12e): read the styles of
//! what is selected (equal values, or "mixed") and change them as one undo
//! step.
//!
//! What a change applies to:
//! - text frames selected (not typing): all their text;
//! - typing with text selected: the selected text (paragraph settings: the
//!   paragraphs it touches);
//! - typing with nothing selected: the text typed next (paragraph settings:
//!   the cursor's paragraph).

use crate::text_edit::TextEdit;
use document::edit::Command;
use document::history::History;
use document::model::{for_each_object, Color, Document, Id, Object, ObjectKind};
use document::text::{CharStyle, ListStyle, VerticalTrim, LineSpacing, ParagraphStyle, TabStop, TextAlign, TextCase, TextFrame, TextPosition, TextSizing, VerticalAlign};
use document::units::Length;

/// One value of the selection: the same everywhere, or different ("Mixed").
#[derive(Debug, Clone, PartialEq)]
pub enum Value<T> {
    Same(T),
    Mixed,
}

impl<T: PartialEq + Clone> Value<T> {
    fn of<'a>(mut values: impl Iterator<Item = T> + 'a) -> Option<Value<T>> {
        let first = values.next()?;
        Some(if values.all(|v| v == first) { Value::Same(first) } else { Value::Mixed })
    }

    pub fn same(&self) -> Option<&T> {
        match self {
            Value::Same(v) => Some(v),
            Value::Mixed => None,
        }
    }
}

/// The text settings of the selection.
#[derive(Debug, Clone, PartialEq)]
pub struct TextProps {
    pub family: Value<String>,
    pub weight: Value<u16>,
    pub italic: Value<bool>,
    pub size: Value<Length>,
    pub color: Value<Color>,
    /// Letter spacing in 1/1000 of the size (shown as %: 10 = 1%).
    pub tracking: Value<i32>,
    /// A variable font's other axis settings (tag, value).
    pub axes: Value<Vec<(String, f32)>>,
    pub case: Value<TextCase>,
    pub underline: Value<bool>,
    pub strike: Value<bool>,
    pub position: Value<TextPosition>,
    /// Own underline / strikethrough settings (None = the font's), 1/1000 of the size.
    pub lines: Value<[Option<i32>; 4]>,
    /// The first character's whole style (e.g. for the font's own values).
    pub first: CharStyle,
    /// Space before/after and indents (`PARA_*` order).
    pub para: Value<[Length; 5]>,
    pub list: Value<ListStyle>,
    pub list_start: Value<Option<u32>>,
    pub tabs: Value<Vec<TabStop>>,
    pub features: Value<Vec<(String, u16)>>,
    pub trim: Value<VerticalTrim>,
    pub align: Value<TextAlign>,
    pub spacing: Value<LineSpacing>,
    pub valign: Value<VerticalAlign>,
    pub sizing: Value<TextSizing>,
    pub columns: Value<u32>,
    pub gap: Value<Length>,
    pub ignore_wrap: Value<bool>,
    pub keep_next: Value<bool>,
}

/// A change to the characters.
#[derive(Debug, Clone, PartialEq)]
pub enum CharChange {
    Family(String),
    Weight(u16),
    Italic(bool),
    /// A style from the Style list: weight and slant together.
    Face { weight: u16, italic: bool },
    Size(Length),
    /// Bigger or smaller by this much (each size on its own), at least 1 pt.
    SizeBy(Length),
    Color(Color),
    Tracking(i32),
    /// One axis of a variable font (4-letter tag, value).
    Axis(String, f32),
    Case(TextCase),
    Underline(bool),
    Strike(bool),
    Position(TextPosition),
    /// One of the line settings (0 underline offset, 1 underline thickness,
    /// 2 strike height, 3 strike thickness); None = the font's own.
    Line(usize, Option<i32>),
    /// Font options: each tag set to a value, or None = the font's default.
    Features(Vec<(String, Option<u16>)>),
}

impl CharChange {
    fn apply(&self, s: &mut CharStyle) {
        match self {
            CharChange::Family(f) => {
                // Another font: its own axes start fresh.
                s.family = f.clone();
                s.axes.clear();
            }
            CharChange::Weight(w) => s.weight = *w,
            CharChange::Italic(i) => s.italic = *i,
            CharChange::Face { weight, italic } => {
                s.weight = *weight;
                s.italic = *italic;
            }
            CharChange::Size(l) => s.size = (*l).max(Length::from_pt(1.0)),
            CharChange::SizeBy(d) => s.size = (s.size + *d).max(Length::from_pt(1.0)),
            CharChange::Color(c) => s.color = *c,
            CharChange::Tracking(t) => s.tracking = *t,
            CharChange::Case(c) => s.case = *c,
            CharChange::Underline(on) => s.underline = *on,
            CharChange::Strike(on) => s.strike = *on,
            CharChange::Position(p) => s.position = *p,
            CharChange::Features(list) => {
                for (tag, value) in list {
                    s.features.retain(|(t, _)| t != tag);
                    if let Some(v) = value {
                        s.features.push((tag.clone(), *v));
                    }
                }
                s.features.sort();
            }
            CharChange::Line(i, v) => match i {
                0 => s.underline_offset = *v,
                1 => s.underline_thickness = *v,
                2 => s.strike_offset = *v,
                _ => s.strike_thickness = *v,
            },
            CharChange::Axis(tag, v) => match s.axes.iter_mut().find(|(t, _)| t == tag) {
                Some(a) => a.1 = *v,
                None => s.axes.push((tag.clone(), *v)),
            },
        }
    }
}

/// A change to paragraphs.
#[derive(Debug, Clone, PartialEq)]
pub enum ParagraphChange {
    Align(TextAlign),
    Spacing(LineSpacing),
    /// Space before, after; indent left, right, first line (`PARA_*`).
    Length(usize, Length),
    List(ListStyle),
    ListStart(Option<u32>),
    /// The paragraph's own tab stops (Step 19a).
    Tabs(Vec<TabStop>),
    /// Stays in one column with the start of the next paragraph.
    KeepNext(bool),
}

/// Which paragraph length `ParagraphChange::Length` sets.
pub const PARA_BEFORE: usize = 0;
pub const PARA_AFTER: usize = 1;
pub const PARA_LEFT: usize = 2;
pub const PARA_RIGHT: usize = 3;
pub const PARA_FIRST: usize = 4;

/// A paragraph's five lengths in `PARA_*` order.
pub fn paragraph_lengths(p: &ParagraphStyle) -> [Length; 5] {
    [p.space_before, p.space_after, p.indent_left, p.indent_right, p.indent_first]
}

impl ParagraphChange {
    fn apply(&self, p: &mut ParagraphStyle) {
        match self {
            ParagraphChange::Align(a) => p.align = *a,
            ParagraphChange::Spacing(s) => p.spacing = *s,
            ParagraphChange::List(l) => p.list = *l,
            ParagraphChange::ListStart(n) => p.list_start = *n,
            ParagraphChange::Tabs(t) => p.tabs = t.clone(),
            ParagraphChange::KeepNext(on) => p.keep_next = *on,
            ParagraphChange::Length(i, l) => match *i {
                PARA_BEFORE => p.space_before = *l,
                PARA_AFTER => p.space_after = *l,
                PARA_LEFT => p.indent_left = *l,
                PARA_RIGHT => p.indent_right = *l,
                _ => p.indent_first = *l,
            },
        }
    }
}

/// A change to the text frames themselves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FrameChange {
    VAlign(VerticalAlign),
    Sizing(TextSizing),
    Trim(VerticalTrim),
    /// Columns in the frame, the space between them, and whether objects
    /// with text wrap leave its text alone (Step 22).
    Columns(u32),
    Gap(Length),
    IgnoreWrap(bool),
}

/// The frames holding the text of the selected objects (also inside
/// selected groups and frames). Of a linked text: its first frame, which
/// has all of it.
pub fn text_frames(doc: &Document, ids: &[Id]) -> Vec<Id> {
    let mut out: Vec<Id> = Vec::new();
    for id in selected_frames(doc, ids) {
        let head = document::flow::head_of(doc, id);
        if !out.contains(&head) {
            out.push(head);
        }
    }
    out
}

/// The text frames among the selected objects themselves.
pub fn selected_frames(doc: &Document, ids: &[Id]) -> Vec<Id> {
    let mut out = Vec::new();
    for id in ids {
        if let Some(o) = doc.find_object(*id) {
            for_each_object(std::slice::from_ref(o), &mut |x| {
                if matches!(x.kind, ObjectKind::Text(_)) && !out.contains(&x.id) {
                    out.push(x.id);
                }
            });
        }
    }
    out
}

fn frame(doc: &Document, id: Id) -> Option<&TextFrame> {
    match &doc.find_object(id)?.kind {
        ObjectKind::Text(t) => Some(t),
        _ => None,
    }
}

/// The text settings of the selection (None without text).
pub fn read(doc: &Document, ids: &[Id], edit: Option<&TextEdit>) -> Option<TextProps> {
    let (chars, paragraphs, frames): (Vec<CharStyle>, Vec<ParagraphStyle>, Vec<&TextFrame>) = match edit {
        Some(e) => {
            let f = e.frame(doc)?;
            let range = e.selection();
            let chars = if range.is_empty() {
                vec![e.typing_style(doc)]
            } else {
                f.story.styles_in(range.clone()).into_iter().cloned().collect()
            };
            let which = f.story.paragraphs_in(range);
            let paragraphs = document::styles::each_once(f.story.paragraphs.iter().skip(*which.start()).take(which.end() + 1 - which.start()));
            (chars, paragraphs, vec![frame(doc, e.shown).unwrap_or(f)])
        }
        None => {
            let frames: Vec<&TextFrame> = text_frames(doc, ids).into_iter().filter_map(|id| frame(doc, id)).collect();
            let chars = document::styles::each_once(frames.iter().flat_map(|f| f.story.runs.iter().map(|r| &r.style)));
            let paragraphs = document::styles::each_once(frames.iter().flat_map(|f| f.story.paragraphs.iter()));
            let frames = selected_frames(doc, ids).into_iter().filter_map(|id| frame(doc, id)).collect();
            (chars, paragraphs, frames)
        }
    };
    Some(TextProps {
        family: Value::of(chars.iter().map(|c| c.family.clone()))?,
        weight: Value::of(chars.iter().map(|c| c.weight))?,
        italic: Value::of(chars.iter().map(|c| c.italic))?,
        size: Value::of(chars.iter().map(|c| c.size))?,
        color: Value::of(chars.iter().map(|c| c.color))?,
        tracking: Value::of(chars.iter().map(|c| c.tracking))?,
        axes: Value::of(chars.iter().map(|c| c.axes.clone()))?,
        case: Value::of(chars.iter().map(|c| c.case))?,
        underline: Value::of(chars.iter().map(|c| c.underline))?,
        strike: Value::of(chars.iter().map(|c| c.strike))?,
        position: Value::of(chars.iter().map(|c| c.position))?,
        lines: Value::of(chars.iter().map(|c| [c.underline_offset, c.underline_thickness, c.strike_offset, c.strike_thickness]))?,
        first: chars.first()?.clone(),
        align: Value::of(paragraphs.iter().map(|p| p.align))?,
        spacing: Value::of(paragraphs.iter().map(|p| p.spacing))?,
        para: Value::of(paragraphs.iter().map(paragraph_lengths))?,
        list: Value::of(paragraphs.iter().map(|p| p.list))?,
        list_start: Value::of(paragraphs.iter().map(|p| p.list_start))?,
        tabs: Value::of(paragraphs.iter().map(|p| p.tabs.clone()))?,
        features: Value::of(chars.iter().map(|c| c.features.clone()))?,
        trim: Value::of(frames.iter().map(|f| f.trim))?,
        valign: Value::of(frames.iter().map(|f| f.valign))?,
        sizing: Value::of(frames.iter().map(|f| f.sizing))?,
        columns: Value::of(frames.iter().map(|f| f.flow.columns))?,
        gap: Value::of(frames.iter().map(|f| f.flow.gap))?,
        ignore_wrap: Value::of(frames.iter().map(|f| f.flow.ignore_wrap))?,
        keep_next: Value::of(paragraphs.iter().map(|p| p.keep_next))?,
    })
}

/// Replace the given frames' contents as one undo step (or as part of the
/// latest step, `join`: dragging the weight slider).
fn replace_frames_with(doc: &mut Document, history: &mut History, changed: Vec<Object>, join: bool) -> bool {
    let commands: Vec<Command> = changed
        .into_iter()
        .filter(|o| doc.find_object(o.id) != Some(o))
        .map(|object| Command::Replace { object })
        .collect();
    if commands.is_empty() {
        return false;
    }
    if join {
        history.execute_joined(doc, Command::Batch(commands)).is_ok()
    } else {
        history.execute(doc, Command::Batch(commands)).is_ok()
    }
}

fn replace_frames(doc: &mut Document, history: &mut History, changed: Vec<Object>) -> bool {
    replace_frames_with(doc, history, changed, false)
}

/// A changed copy of each text frame.
fn changed_frames(doc: &Document, ids: &[Id], change: impl Fn(&mut TextFrame)) -> Vec<Object> {
    ids.iter()
        .filter_map(|id| doc.find_object(*id))
        .filter_map(|o| {
            let mut o = o.clone();
            let ObjectKind::Text(t) = &mut o.kind else { return None };
            change(t);
            Some(o)
        })
        .collect()
}

/// Change the characters. Returns true if anything changed (also only the
/// style for the next typed text).
pub fn change_chars(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&mut TextEdit>, change: &CharChange) -> bool {
    change_chars_joined(doc, history, ids, edit, change, false)
}

/// `change_chars`, joined to the latest undo step when `join` (the weight
/// slider moving: one step for the whole drag).
pub fn change_chars_joined(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&mut TextEdit>, change: &CharChange, join: bool) -> bool {
    match edit {
        Some(e) => {
            let range = e.selection();
            let Some(f) = e.frame(doc) else { return false };
            if range.is_empty() && !f.story.text.is_empty() {
                // Nothing selected: for the text typed next.
                let mut style = e.typing_style(doc);
                change.apply(&mut style);
                e.pending = Some(style);
                // What is typed next is a new undo step (as in Word).
                e.break_burst();
                return true;
            }
            let story = f.story.restyle(range, &|s| change.apply(s));
            let (anchor, caret) = (e.anchor, e.caret);
            let done = replace_frames_with(doc, history, changed_frames(doc, &[e.id], |t| t.story = story.clone()), join);
            // The selection stays as it was.
            e.anchor = anchor;
            e.caret = caret;
            done
        }
        None => {
            let frames = text_frames(doc, ids);
            let changed = changed_frames(doc, &frames, |t| {
                let all = 0..t.story.text.len();
                t.story = t.story.restyle(all, &|s| change.apply(s));
            });
            replace_frames_with(doc, history, changed, join)
        }
    }
}

/// Change the paragraphs (typing: those the selection or cursor touches).
pub fn change_paragraphs(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&TextEdit>, change: ParagraphChange) -> bool {
    let (frames, range) = match edit {
        Some(e) => (vec![e.id], Some(e.selection())),
        None => (text_frames(doc, ids), None),
    };
    let changed = changed_frames(doc, &frames, |t| {
        let which = match &range {
            Some(r) => t.story.paragraphs_in(r.clone()),
            None => 0..=t.story.paragraphs.len().saturating_sub(1),
        };
        // "Start at" restarts the numbering once: at the first numbered
        // paragraph (the others go on from it); the rest lose their restarts.
        if let ParagraphChange::ListStart(n) = &change {
            let n = *n;
            let mut first = true;
            for i in which {
                if let Some(p) = t.story.paragraphs.get_mut(i) {
                    if matches!(p.list, ListStyle::Number(_)) {
                        p.list_start = if first { n } else { None };
                        first = false;
                    }
                }
            }
            return;
        }
        for i in which {
            if let Some(p) = t.story.paragraphs.get_mut(i) {
                change.apply(p);
            }
        }
    });
    replace_frames(doc, history, changed)
}

/// Change the frames (sizing, vertical alignment, columns). `all`: also the
/// other frames of their linked texts (a book: every page).
pub fn change_frames(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&TextEdit>, change: FrameChange, all: bool) -> bool {
    let mut frames = match edit {
        Some(e) => vec![e.shown],
        None => selected_frames(doc, ids),
    };
    if all {
        let mut heads: Vec<Id> = Vec::new();
        for id in &frames {
            let head = document::flow::head_of(doc, *id);
            if !heads.contains(&head) {
                heads.push(head);
            }
        }
        frames = heads.into_iter().flat_map(|h| document::flow::chain_of(doc, h)).collect();
    }
    let mut changed = changed_frames(doc, &frames, |t| match change {
        FrameChange::VAlign(v) => t.valign = v,
        FrameChange::Trim(v) => t.trim = v,
        FrameChange::Sizing(s) => t.sizing = s,
        FrameChange::Columns(n) => {
            t.flow.columns = n.clamp(1, document::flow::MAX_COLUMNS);
            // Columns need a height to fill: the frame keeps the one it has.
            if n > 1 {
                t.sizing = TextSizing::Fixed;
            }
        }
        FrameChange::Gap(g) => t.flow.gap = g.max(Length::ZERO),
        FrameChange::IgnoreWrap(on) => t.flow.ignore_wrap = on,
    });
    if matches!(change, FrameChange::Sizing(_)) {
        // A linked frame and one with columns have a size of their own.
        changed.retain(|o| !matches!(&o.kind, ObjectKind::Text(t) if t.flow.columns > 1) && !document::flow::is_linked(doc, o.id));
    }
    replace_frames(doc, history, changed)
}

/// Ctrl+B: bold, or back to regular when everything is already bold.
pub fn toggle_bold(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&mut TextEdit>) -> bool {
    let bold = read(doc, ids, edit.as_deref()).is_some_and(|p| p.weight.same().is_some_and(|w| *w >= 600));
    change_chars(doc, history, ids, edit, &CharChange::Weight(if bold { 400 } else { 700 }))
}

/// Ctrl+I: italic, or back to upright when everything is already italic.
pub fn toggle_italic(doc: &mut Document, history: &mut History, ids: &[Id], edit: Option<&mut TextEdit>) -> bool {
    let italic = read(doc, ids, edit.as_deref()).is_some_and(|p| p.italic == Value::Same(true));
    change_chars(doc, history, ids, edit, &CharChange::Italic(!italic))
}

/// Typed line spacing: a plain number or one with % is a percentage of the
/// size; a distance with a unit is exact.
pub fn parse_line_spacing(text: &str) -> Option<LineSpacing> {
    let t = text.trim();
    let number = |s: &str| crate::input::parse_length(s.trim(), document::units::Unit::Pt).ok().map(|l| l.to_pt());
    if let Some(p) = t.strip_suffix('%') {
        let v = number(p)?;
        return (v > 0.0).then(|| LineSpacing::Percent((v * 10.0).round() as u32));
    }
    if t.chars().any(|c| c.is_alphabetic()) {
        let l = crate::input::parse_length(t, document::units::Unit::Pt).ok()?;
        return (l > Length::from_units(0)).then_some(LineSpacing::Exact(l));
    }
    let v = number(t)?;
    (v > 0.0).then(|| LineSpacing::Percent((v * 10.0).round() as u32))
}

/// Typed letter spacing in % (with or without the sign), as 1/1000 of the size.
pub fn parse_tracking(text: &str) -> Option<i32> {
    let t = text.trim().trim_end_matches('%');
    let v = crate::input::parse_length(t.trim(), document::units::Unit::Pt).ok()?.to_pt();
    Some((v * 10.0).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_spacing() {
        use document::text::LineSpacing;
        assert_eq!(parse_line_spacing("120"), Some(LineSpacing::Percent(1200)));
        assert_eq!(parse_line_spacing("115.5%"), Some(LineSpacing::Percent(1155)));
        assert_eq!(parse_line_spacing("14pt"), Some(LineSpacing::Exact(Length::from_pt(14.0))));
        assert_eq!(parse_line_spacing("5mm"), Some(LineSpacing::Exact(Length::from_mm(5.0))));
        assert_eq!(parse_line_spacing("x"), None);
        assert_eq!(parse_tracking("2%"), Some(20));
        assert_eq!(parse_tracking("0.1"), Some(1));
        assert_eq!(parse_tracking("-1.5"), Some(-15));
    }
    use document::text::{Caret, Story};

    fn setup(text: &str) -> (Document, History, Id) {
        let mut doc = Document::sample_pages(1);
        let id = doc.new_id();
        let frame = TextFrame { flow: Default::default(), turn: Default::default(),
            x: Length::from_mm(10.0),
            y: Length::from_mm(10.0),
            width: Length::from_mm(80.0),
            height: Length::from_mm(10.0),
            sizing: TextSizing::AutoHeight,
            valign: VerticalAlign::Top, trim: Default::default(),
            story: Story::plain(text, CharStyle::standard(), ParagraphStyle::standard()),
        };
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Text(frame)));
        (doc, History::new(), id)
    }

    #[test]
    fn a_selected_frame_changes_all_its_text_in_one_step() {
        let (mut doc, mut h, id) = setup("Hello world");
        assert!(change_chars(&mut doc, &mut h, &[id], None, &CharChange::Size(Length::from_pt(24.0))));
        let p = read(&doc, &[id], None).unwrap();
        assert_eq!(p.size, Value::Same(Length::from_pt(24.0)));
        assert!(toggle_bold(&mut doc, &mut h, &[id], None));
        assert_eq!(read(&doc, &[id], None).unwrap().weight, Value::Same(700));
        h.undo(&mut doc).unwrap();
        h.undo(&mut doc).unwrap();
        assert_eq!(read(&doc, &[id], None).unwrap().size, Value::Same(Length::from_pt(12.0)));
    }

    #[test]
    fn typing_changes_the_selection_or_the_next_text() {
        let (mut doc, mut h, id) = setup("Hello world");
        let mut e = TextEdit::new(&doc, id, 0, false).unwrap();
        e.anchor = 6;
        e.caret = Caret::at(11);
        assert!(toggle_italic(&mut doc, &mut h, &[id], Some(&mut e)));
        assert_eq!(e.selection(), 6..11, "the selection stays");
        // The whole frame now has mixed styles.
        assert_eq!(read(&doc, &[id], None).unwrap().italic, Value::Mixed);
        // Nothing selected: the next typed text is bold, the rest stays.
        e.anchor = 5;
        e.caret = Caret::at(5);
        toggle_bold(&mut doc, &mut h, &[id], Some(&mut e));
        assert_eq!(read(&doc, &[id], Some(&e)).unwrap().weight, Value::Same(700));
        e.insert(&mut doc, &mut h, "X");
        let story = &e.frame(&doc).unwrap().story;
        assert_eq!(story.style_at(5).unwrap().weight, 700);
        assert_eq!(story.style_at(4).unwrap().weight, 400);
        // Typing on after it keeps the new style.
        e.insert(&mut doc, &mut h, "Y");
        assert_eq!(e.frame(&doc).unwrap().story.style_at(6).unwrap().weight, 700);
    }

    #[test]
    fn a_style_key_between_typing_makes_two_undo_steps() {
        let (mut doc, mut h, id) = setup("");
        let mut e = TextEdit::new(&doc, id, 0, false).unwrap();
        e.insert(&mut doc, &mut h, "plain ");
        toggle_bold(&mut doc, &mut h, &[id], Some(&mut e));
        e.insert(&mut doc, &mut h, "bold");
        h.undo(&mut doc).unwrap();
        assert_eq!(e.frame(&doc).unwrap().story.text, "plain ");
        h.undo(&mut doc).unwrap();
        assert_eq!(e.frame(&doc).unwrap().story.text, "");
    }

    #[test]
    fn columns_change_on_every_page_of_a_book_in_one_step() {
        let mut doc = Document::sample_pages(1);
        let mut h = History::new();
        let (command, id) = crate::flow::fill_pages(&mut doc, 0).unwrap();
        h.execute(&mut doc, command).unwrap();
        let mut e = TextEdit::new(&doc, id, 0, false).unwrap();
        e.paste_text(&mut doc, &mut h, &"some words in a line of text\n".repeat(400));
        let pages = doc.pages.len();
        assert!(pages > 3);
        let columns = |doc: &Document| -> Vec<u32> {
            document::flow::chain_of(doc, id).iter().map(|f| document::flow::text_frame(doc, *f).unwrap().flow.columns).collect()
        };
        // From any page (here the one with the cursor, the last one).
        assert!(change_frames(&mut doc, &mut h, &[], Some(&e), FrameChange::Columns(3), true));
        assert!(columns(&doc).iter().all(|c| *c == 3), "{:?}", columns(&doc));
        assert!(doc.pages.len() < pages, "pages no longer needed are gone");
        h.undo(&mut doc).unwrap();
        assert!(columns(&doc).iter().all(|c| *c == 1));
        assert_eq!(doc.pages.len(), pages);
        // One page only.
        let second = document::flow::chain_of(&doc, id)[1];
        assert!(change_frames(&mut doc, &mut h, &[second], None, FrameChange::Columns(2), false));
        assert_eq!(columns(&doc)[..3], [1, 2, 1]);
    }

    #[test]
    fn paragraph_and_frame_settings() {
        let (mut doc, mut h, id) = setup("one\ntwo");
        let mut e = TextEdit::new(&doc, id, 5, false).unwrap();
        change_paragraphs(&mut doc, &mut h, &[id], Some(&e), ParagraphChange::Align(TextAlign::JustifyAll));
        let story = &e.frame(&doc).unwrap().story;
        assert_eq!((story.paragraphs[0].align, story.paragraphs[1].align), (TextAlign::Left, TextAlign::JustifyAll));
        e.select_all(&doc);
        assert_eq!(read(&doc, &[id], Some(&e)).unwrap().align, Value::Mixed);
        change_frames(&mut doc, &mut h, &[id], None, FrameChange::VAlign(VerticalAlign::Bottom), false);
        assert_eq!(read(&doc, &[id], None).unwrap().valign, Value::Same(VerticalAlign::Bottom));
    }
}
