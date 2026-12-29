//! Text: the model (a text frame holds a story: the text with its styles)
//! and its layout. ONE layout (parley) is used for both the screen and the
//! PDF, so they match exactly. Fonts come only from the document itself (its
//! stored fonts) and the built-in Source Sans 3, never from the computer
//! directly: a document lays out the same everywhere.

use crate::fonts::{self, FontBytes};
use crate::model::{Color, Document};
use crate::units::Length;
use parley::fontique::Blob;
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontStyle, FontWeight, LayoutContext,
    LineHeight, PositionedLayoutItem, StyleProperty,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

mod done;
#[cfg(test)]
pub(crate) use flow::forget_placed;
pub use flow::keep_shaped;
pub(crate) mod flow;

/// The page number (Step 21c): one character in the text that shows the
/// number of the page the text is on ("#" on a master, which many pages
/// share). One character, so every place in the text stays the same; it is
/// drawn as the number's letters in its own style. Unicode keeps U+FDD0..
/// U+FDEF for a program's own use: never real text.
pub const PAGE_NUMBER: char = '\u{FDD0}';
/// The number of pages of the document (Step 21c).
pub const PAGE_COUNT: char = '\u{FDD1}';

/// Whether a text holds a page number or a page count.
pub fn has_fields(text: &str) -> bool {
    text.contains([PAGE_NUMBER, PAGE_COUNT])
}

thread_local! {
    /// The number of the page being drawn or edited (None: a master, or
    /// no page in particular: "#").
    static PAGE_SHOWN: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The number a page shows, by its ID: its place among the document's
/// pages (also while a master is edited); None for a master's side.
pub fn page_number_text(doc: &Document, page: crate::model::Id) -> Option<String> {
    let pages = doc.real_pages();
    let i = pages.iter().position(|p| p.id == page)?;
    Some(crate::pages::printed_number(pages, i))
}

/// Run `f` with text showing the numbers of the page with this ID (a
/// master's side or None: "#"). Text laid out inside comes out with that
/// page's number.
pub fn on_page<R>(doc: &Document, page: Option<crate::model::Id>, f: impl FnOnce() -> R) -> R {
    let number = page.and_then(|id| page_number_text(doc, id));
    let before = PAGE_SHOWN.with(|c| c.replace(number));
    let out = f();
    PAGE_SHOWN.with(|c| *c.borrow_mut() = before);
    out
}

/// Whether any text among these objects (at any depth) holds a page
/// number or count.
pub fn any_fields(objects: &[crate::model::Object]) -> bool {
    let mut found = false;
    for o in objects {
        crate::model::for_each_object(std::slice::from_ref(o), &mut |o| {
            if let crate::model::ObjectKind::Text(t) = &o.kind {
                found |= has_fields(&t.story.text);
            }
        });
    }
    found
}

/// The layout, with cursor and selections, of the text frame with this object ID as its page shows it
/// (its page's number; "#" on a master).
pub fn layout_for(doc: &Document, id: crate::model::Id, frame: &TextFrame) -> Arc<EditLayout> {
    // (A flowing text knows its pages' numbers already; only a master's text
    // is asked. Never search all of a long text here: this runs at every
    // mouse movement while typing.)
    let own_numbers = frame.flow.placed().is_some_and(|p| !p.master);
    if own_numbers || !has_fields(&frame.story.text) {
        return edit_layout(doc, frame);
    }
    let page = crate::pages::page_of_object(doc, id).map(|i| doc.pages[i].id);
    on_page(doc, page, || edit_layout(doc, frame))
}

/// A story with its page numbers and counts written out as letters in
/// their styles (for other programs: HTML).
pub fn story_written(doc: &Document, story: &Story) -> Story {
    if !has_fields(&story.text) {
        return story.clone();
    }
    let (n, c) = field_texts(doc);
    let mut out = story.clone();
    let marks: Vec<(usize, char)> = story.text.char_indices().filter(|(_, c)| *c == PAGE_NUMBER || *c == PAGE_COUNT).collect();
    for (i, ch) in marks.into_iter().rev() {
        let style = out.style_at(i).cloned().unwrap_or_else(CharStyle::standard);
        out = out.replace(i..i + ch.len_utf8(), if ch == PAGE_NUMBER { &n } else { &c }, &style);
    }
    out
}

/// `on_page` for the page at this place in `doc.pages`.
pub fn on_page_at<R>(doc: &Document, index: usize, f: impl FnOnce() -> R) -> R {
    on_page(doc, doc.pages.get(index).map(|p| p.id), f)
}

/// The letters a page number and a page count show now.
pub(crate) fn field_texts(doc: &Document) -> (String, String) {
    let number = PAGE_SHOWN.with(|c| c.borrow().clone()).unwrap_or_else(|| "#".to_string());
    (number, doc.real_pages().len().to_string())
}

/// Plain text of a story piece with its page numbers and counts written
/// out (for other programs: copying, HTML).
pub fn fields_written(doc: &Document, text: &str) -> String {
    if !has_fields(text) {
        return text.to_string();
    }
    let (n, c) = field_texts(doc);
    text.replace(PAGE_NUMBER, &n).replace(PAGE_COUNT, &c)
}

/// A text frame: a box on the page and the story in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextFrame {
    pub x: Length,
    pub y: Length,
    pub width: Length,
    pub height: Length,
    /// How the box follows its text.
    pub sizing: TextSizing,
    /// Where the text sits in a fixed box that is taller than the text.
    #[serde(default, skip_serializing_if = "VerticalAlign::is_top")]
    pub valign: VerticalAlign,
    /// Vertical trim: the box's top at the first line's capitals and its
    /// bottom at the last line's baseline (Figma). Step 14d.
    #[serde(default, skip_serializing_if = "VerticalTrim::is_standard")]
    pub trim: VerticalTrim,
    pub story: Story,
    /// Columns, linked frames, text wrap (Step 22).
    #[serde(default, skip_serializing_if = "crate::flow::TextFlow::is_plain")]
    pub flow: crate::flow::TextFlow,
    /// Turned and/or mirrored around the box's middle (Step 16).
    #[serde(default, skip_serializing_if = "crate::turn::Turn::is_none")]
    pub turn: crate::turn::Turn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Hash)]
pub enum VerticalTrim {
    #[default]
    Standard,
    CapToBaseline,
}

impl VerticalTrim {
    fn is_standard(&self) -> bool {
        *self == VerticalTrim::Standard
    }
}

/// Where the text sits in a fixed box taller than the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VerticalAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

impl VerticalAlign {
    fn is_top(&self) -> bool {
        *self == VerticalAlign::Top
    }
}

/// How a text frame's size follows its text (Figma's three kinds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextSizing {
    /// One line per paragraph, as wide and high as the text.
    AutoWidth,
    /// A fixed width (lines wrap); as high as the text.
    AutoHeight,
    /// A fixed box; text that does not fit spills out below it.
    Fixed,
}

/// The text and its styles. Paragraphs are separated by "\n". `runs` cover
/// the text in order (their lengths, in bytes, add up to the text's);
/// `paragraphs` has one style per paragraph. Built so that one story can
/// later run through several frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Story {
    pub text: String,
    pub runs: Vec<Run>,
    pub paragraphs: Vec<ParagraphStyle>,
}

/// A stretch of text with one character style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// Its length in bytes of the story's text.
    pub len: usize,
    pub style: CharStyle,
}

/// How characters look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharStyle {
    /// A named style these words have on their own (Step 19c, owner's
    /// answer B: a style chosen with some words selected gives them its
    /// letter settings); None = the paragraph's style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// The font family, as named inside the font file.
    pub family: String,
    /// 100 thin ... 400 regular ... 700 bold ... 900 black.
    pub weight: u16,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    /// Type size (shown in points).
    pub size: Length,
    pub color: Color,
    /// Letter spacing in 1/1000 of the type size (InDesign's tracking).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tracking: i32,
    /// A variable font's other settings (width, optical size, slant, its
    /// own axes): the 4-letter axis tag and its value. The weight stays in
    /// `weight`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub axes: Vec<(String, f32)>,
    /// Shown and printed as UPPERCASE, lowercase, Title Case or Small caps;
    /// the typed letters stay as they are (owner, 26 Nov 2026).
    #[serde(default, skip_serializing_if = "TextCase::is_none")]
    pub case: TextCase,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strike: bool,
    /// Superscript or subscript: smaller and raised or lowered.
    #[serde(default, skip_serializing_if = "TextPosition::is_normal")]
    pub position: TextPosition,
    /// The underline's place (baseline down to the line's top edge) and
    /// thickness, and the strikethrough's (baseline up to its top edge) and
    /// thickness, in 1/1000 of the type size; None = the font's own value
    /// (owner, 26 Nov 2026).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline_offset: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline_thickness: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strike_offset: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strike_thickness: Option<i32>,
    /// The font's own options (OpenType features) set by the user: 4-letter
    /// tag and value (0 off, 1 on, more = an alternate); the font's
    /// defaults (ligatures, kerning) need no entry. Step 14d.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<(String, u16)>,
}

/// How letters are shown (the typed letters do not change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextCase {
    #[default]
    AsTyped,
    Upper,
    Lower,
    /// The first letter of each word in capitals.
    Title,
    /// Small letters as small capitals (made from capitals at 70%).
    SmallCaps,
}

impl TextCase {
    fn is_none(&self) -> bool {
        *self == TextCase::AsTyped
    }
}

/// Raised or lowered, smaller letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextPosition {
    #[default]
    Normal,
    Superscript,
    Subscript,
}

impl TextPosition {
    fn is_normal(&self) -> bool {
        *self == TextPosition::Normal
    }
}

/// Size of superscript / subscript letters, and how far they move (both as
/// parts of the type size; the usual values of InDesign and Word).
const POSITION_SIZE: f32 = 0.6;
const SUPER_RAISE: f32 = 0.33;
const SUB_LOWER: f32 = 0.15;
/// Small capitals: capitals at this part of the size.
const SMALL_CAPS_SIZE: f32 = 0.7;

/// A character shown in another case, if the change keeps its length in
/// bytes (so every position in the text stays the same; the few that would
/// grow, like ß -> SS, stay as typed).
fn recase(c: char, upper: bool) -> char {
    let changed: Vec<char> = if upper { c.to_uppercase().collect() } else { c.to_lowercase().collect() };
    match (changed.first().copied(), changed.get(1)) {
        (Some(one), None) if one.len_utf8() == c.len_utf8() => one,
        _ => c,
    }
}

/// The text as shown: each run's case applied (same length as `text`).
fn shown_case(story: &Story, start: usize, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    let mut cases: Vec<(usize, usize, TextCase)> = Vec::new();
    for run in &story.runs {
        cases.push((at, at + run.len, run.style.case));
        at += run.len;
    }
    let case_at = |i: usize| cases.iter().find(|(a, b, _)| i >= *a && i < *b).map_or(TextCase::AsTyped, |c| c.2);
    let mut word_start = true;
    for (i, c) in text.char_indices() {
        let shown = match case_at(start + i) {
            TextCase::AsTyped => c,
            TextCase::Upper | TextCase::SmallCaps => recase(c, true),
            TextCase::Lower => recase(c, false),
            TextCase::Title if word_start => recase(c, true),
            TextCase::Title => c,
        };
        word_start = !c.is_alphanumeric() && c != '\'' && c != '\u{2019}';
        out.push(shown);
    }
    out
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

/// How a paragraph is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParagraphStyle {
    /// The named paragraph style this paragraph has (Step 19c; None =
    /// Normal). The look itself is always stored in full here and in the
    /// runs; see `styles`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    pub align: TextAlign,
    pub spacing: LineSpacing,
    /// Space above and below the paragraph (none above the first paragraph
    /// of a frame, none below the last), and its indents: left, right and
    /// the first line (negative = a hanging first line). Step 14b.
    #[serde(default, skip_serializing_if = "Length::is_zero")]
    pub space_before: Length,
    #[serde(default, skip_serializing_if = "Length::is_zero")]
    pub space_after: Length,
    #[serde(default, skip_serializing_if = "Length::is_zero")]
    pub indent_left: Length,
    #[serde(default, skip_serializing_if = "Length::is_zero")]
    pub indent_right: Length,
    #[serde(default, skip_serializing_if = "Length::is_zero")]
    pub indent_first: Length,
    /// A list item: a bullet or a number in front, made by the app (not
    /// typed); the text hangs beside it. Step 14c.
    #[serde(default, skip_serializing_if = "ListStyle::is_none")]
    pub list: ListStyle,
    /// Numbering starts again here (else it goes on from the list item
    /// above, or 1 after other paragraphs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_start: Option<u32>,
    /// Stays on the same page or column as the paragraph after it (for
    /// headings; Step 22).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_next: bool,
    /// Starts in the next column, frame or page (Step 22). About this one
    /// paragraph, like `list_start`: never part of a style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts: Option<crate::flow::StartsIn>,
    /// Tab stops, left to right (Step 19a): where the Tab key jumps to.
    /// After the last one, default stops every 12.7 mm (`DEFAULT_TAB`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<TabStop>,
}

/// Where the Tab key jumps between default stops: every half inch
/// (12.7 mm, like Word and InDesign), measured from the text's left edge.
pub const DEFAULT_TAB: Length = Length::from_units(4_572_000);

/// One tab stop: its place (from the text's left edge, inside the frame),
/// how the text after the tab sits against it, and what fills the gap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabStop {
    pub at: Length,
    #[serde(default, skip_serializing_if = "TabKind::is_left")]
    pub kind: TabKind,
    /// Characters repeated across the gap (". " = dots); empty = none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub leader: String,
}

/// How the text after a tab sits against its stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TabKind {
    /// The text starts at the stop.
    #[default]
    Left,
    /// The text is centred on the stop.
    Center,
    /// The text ends at the stop.
    Right,
    /// Numbers line up on their decimal mark (this character; "." usually).
    Decimal(char),
}

impl TabKind {
    fn is_left(&self) -> bool {
        *self == TabKind::Left
    }
}

/// A paragraph's list marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ListStyle {
    #[default]
    None,
    Bullet(Bullet),
    Number(Numbering),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bullet {
    /// •
    Disc,
    /// ◦
    Circle,
    /// ▪
    Square,
    /// –
    Dash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Numbering {
    /// 1.
    Decimal,
    /// 1)
    DecimalParen,
    /// a.
    LowerAlpha,
    /// A.
    UpperAlpha,
    /// i.
    LowerRoman,
    /// I.
    UpperRoman,
}

impl ListStyle {
    pub fn is_none(&self) -> bool {
        *self == ListStyle::None
    }
}

/// n (from 1) as letters: a ... z, aa, ab ...
pub fn alpha_number(mut n: u32) -> String {
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push((b'a' + (n % 26) as u8) as char);
        n /= 26;
    }
    out.iter().rev().collect()
}

/// n (from 1) as a small Roman numeral.
pub fn roman_number(mut n: u32) -> String {
    let table = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
    let mut out = String::new();
    for (v, t) in table {
        while n >= v {
            out.push_str(t);
            n -= v;
        }
    }
    out
}

/// The marker shown for list item number `n` (counted from 1).
pub fn list_marker(list: ListStyle, n: u32) -> String {
    let n = n.max(1);
    match list {
        ListStyle::None => String::new(),
        ListStyle::Bullet(Bullet::Disc) => "\u{2022}".into(),
        ListStyle::Bullet(Bullet::Circle) => "\u{25E6}".into(),
        ListStyle::Bullet(Bullet::Square) => "\u{25AA}".into(),
        ListStyle::Bullet(Bullet::Dash) => "\u{2013}".into(),
        ListStyle::Number(Numbering::Decimal) => format!("{n}."),
        ListStyle::Number(Numbering::DecimalParen) => format!("{n})"),
        ListStyle::Number(Numbering::LowerAlpha) => format!("{}.", alpha_number(n)),
        ListStyle::Number(Numbering::UpperAlpha) => format!("{}.", alpha_number(n).to_uppercase()),
        ListStyle::Number(Numbering::LowerRoman) => format!("{}.", roman_number(n)),
        ListStyle::Number(Numbering::UpperRoman) => format!("{}.", roman_number(n).to_uppercase()),
    }
}

/// The numbers of a story's list items (0 for paragraphs that are not
/// numbered): a numbered item goes on from a numbered item of the same kind
/// right above it; anything else starts again at 1; `list_start` sets it.
pub fn list_numbers(paragraphs: &[ParagraphStyle]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(paragraphs.len());
    for (i, p) in paragraphs.iter().enumerate() {
        let n = match p.list {
            ListStyle::Number(_) => match (p.list_start, i.checked_sub(1)) {
                (Some(start), _) => start,
                (None, Some(prev)) if paragraphs[prev].list == p.list => out[prev] + 1,
                _ => 1,
            },
            _ => 0,
        };
        out.push(n);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    /// Both edges straight (the last line left).
    Justify,
    /// Every line stretched to both edges, also the last one and short lines
    /// before a line break (InDesign's "justify all lines").
    JustifyAll,
}

/// The distance from one line to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineSpacing {
    /// In 1/10 percent of the type size (1200 = 120%).
    Percent(u32),
    /// An exact distance.
    Exact(Length),
}

impl CharStyle {
    /// New text: Source Sans 3 Regular, 12 pt, black.
    pub fn standard() -> CharStyle {
        CharStyle {
            style: None,
            family: BUILTIN_FILE_FAMILY.to_string(),
            weight: 400,
            italic: false,
            size: Length::from_pt(12.0),
            color: Color { r: 0, g: 0, b: 0 },
            tracking: 0,
            axes: Vec::new(),
            case: TextCase::AsTyped,
            underline: false,
            strike: false,
            position: TextPosition::Normal,
            underline_offset: None,
            underline_thickness: None,
            strike_offset: None,
            strike_thickness: None,
            features: Vec::new(),
        }
    }
}

impl ParagraphStyle {
    /// New paragraphs: left aligned, 120% line spacing.
    pub fn standard() -> ParagraphStyle {
        ParagraphStyle {
            style: None,
            align: TextAlign::Left,
            spacing: LineSpacing::Percent(1200),
            space_before: Length::ZERO,
            space_after: Length::ZERO,
            indent_left: Length::ZERO,
            indent_right: Length::ZERO,
            indent_first: Length::ZERO,
            list: ListStyle::None,
            list_start: None,
            keep_next: false,
            starts: None,
            tabs: Vec::new(),
        }
    }
}

/// The family name inside the built-in font files ("Source Sans 3").
pub const BUILTIN_FILE_FAMILY: &str = "SourceSans3VF";

impl Story {
    /// Plain text in one style; one paragraph style for every paragraph.
    pub fn plain(text: &str, style: CharStyle, paragraph: ParagraphStyle) -> Story {
        let paragraphs = text.split('\n').count();
        Story {
            text: text.to_string(),
            // An empty story keeps its style in an empty run (for typing).
            runs: vec![Run { len: text.len(), style }],
            paragraphs: vec![paragraph; paragraphs],
        }
    }

    /// The runs and paragraphs match the text (lengths add up, cut only
    /// between characters, one paragraph style per paragraph).
    pub fn is_valid(&self) -> bool {
        // An empty story may keep one empty run: the style for new text.
        if self.text.is_empty() && self.runs.len() == 1 && self.runs[0].len == 0 {
            return self.paragraphs.len() == 1;
        }
        let mut at = 0;
        for run in &self.runs {
            at += run.len;
            if run.len == 0 || !self.text.is_char_boundary(at) {
                return false;
            }
        }
        at == self.text.len() && self.paragraphs.len() == self.text.split('\n').count()
    }

    /// The character style at byte `at` (the run holding it, or the last one).
    pub fn style_at(&self, at: usize) -> Option<&CharStyle> {
        let mut end = 0;
        for run in &self.runs {
            end += run.len;
            if at < end {
                return Some(&run.style);
            }
        }
        self.runs.last().map(|r| &r.style)
    }
}

impl Story {
    /// A story made of styled pieces; `paragraph` is used for every paragraph.
    pub fn from_pieces(pieces: &[(&str, CharStyle)], paragraph: ParagraphStyle) -> Story {
        let mut story = Story { text: String::new(), runs: Vec::new(), paragraphs: Vec::new() };
        for (text, style) in pieces {
            if text.is_empty() {
                continue;
            }
            story.text.push_str(text);
            story.runs.push(Run { len: text.len(), style: style.clone() });
        }
        story.paragraphs = vec![paragraph; story.text.split('\n').count()];
        story
    }
}

/// A test poster with text frames: mixed styles, the four alignments,
/// automatic and fixed sizes (one overflowing), Cyrillic and Uzbek Latin.
pub fn sample_document() -> crate::model::Document {
    use crate::model::{BoxShape, Color, Corner, Document, Join, Object, ObjectKind, Stroke, Style};
    let mut doc = Document::new();
    doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
    let mm = Length::from_mm;
    let style = |size: f64, weight: u16, italic: bool, color: Color| CharStyle {
        size: Length::from_pt(size),
        weight,
        italic,
        color,
        ..CharStyle::standard()
    };
    let black = Color { r: 0, g: 0, b: 0 };
    let red = Color { r: 200, g: 40, b: 40 };
    let blue = Color { r: 40, g: 90, b: 200 };
    let para = |align| ParagraphStyle { align, ..ParagraphStyle::standard() };
    let body = "Desktop publishing places text and pictures on pages with exact sizes. \
                This paragraph is justified: both edges are straight, only the last line \
                is not stretched.";
    let frames = vec![
        (
            mm(20.0), mm(20.0), mm(170.0), TextSizing::AutoWidth,
            Story::from_pieces(
                &[("Poster ", style(48.0, 700, false, black)), ("headline", style(48.0, 300, true, red))],
                para(TextAlign::Left),
            ),
        ),
        (
            mm(20.0), mm(50.0), mm(120.0), TextSizing::AutoHeight,
            Story::plain(body, style(12.0, 400, false, black), para(TextAlign::Justify)),
        ),
        (
            mm(20.0), mm(90.0), mm(80.0), TextSizing::AutoHeight,
            Story::from_pieces(
                &[
                    ("Left aligned\n", style(14.0, 400, false, black)),
                    ("Centered, ", style(14.0, 400, false, black)),
                    ("bold", style(14.0, 700, false, blue)),
                    (" and ", style(14.0, 400, false, black)),
                    ("italic", style(14.0, 400, true, blue)),
                    ("\nRight aligned", style(14.0, 600, false, black)),
                ],
                para(TextAlign::Left),
            ),
        ),
        (
            mm(110.0), mm(90.0), mm(80.0), TextSizing::AutoHeight,
            Story::plain(
                "Русский текст: съешь же ещё этих мягких французских булок.\n\
                 Oʻzbekcha: Gʻalaba, oʻqish, shoʻrva.",
                style(12.0, 400, false, black),
                para(TextAlign::Left),
            ),
        ),
        (
            mm(20.0), mm(140.0), mm(60.0), TextSizing::Fixed,
            Story::plain(
                "This fixed box is too small, so its text spills out below it and still prints.",
                style(16.0, 400, false, black),
                para(TextAlign::Left),
            ),
        ),
    ];
    let page = 0;
    for (x, y, width, sizing, mut story) in frames {
        if story.paragraphs.len() == 3 {
            story.paragraphs[1].align = TextAlign::Center;
            story.paragraphs[2].align = TextAlign::Right;
        }
        let frame = TextFrame { flow: Default::default(), turn: Default::default(), x, y, width, height: mm(15.0), sizing, valign: VerticalAlign::Top, trim: Default::default(), story };
        let id = doc.new_id();
        doc.pages[page].objects.push(Object::new(id, ObjectKind::Text(frame)));
    }
    // A thin gray box shows the fixed frame's size (60 x 15 mm).
    let id = doc.new_id();
    let outline = Stroke { color: Color { r: 160, g: 160, b: 160 }, width: mm(0.1), join: Join::Sharp, ..Default::default() };
    let shape = BoxShape { turn: Default::default(),
        x: mm(20.0),
        y: mm(140.0),
        width: mm(60.0),
        height: mm(15.0),
        corner: Corner::default(),
        style: Style { fill: None, stroke: Some(outline), image: None },
    };
    doc.pages[page].objects.insert(0, Object::new(id, ObjectKind::Rect(shape)));
    crate::layout::relayout(&mut doc);
    doc
}

// --- Fonts and outlines (shared by the screen and the PDF) -----------------

/// The font families the document's text asks for that are neither stored
/// in it nor built in (they are shown in Source Sans 3 until they are there).
pub fn missing_families(doc: &Document) -> Vec<String> {
    let mut wanted: Vec<String> = Vec::new();
    for list in doc.every_list() {
        crate::model::for_each_object(list, &mut |o| {
            if let crate::model::ObjectKind::Text(t) = &o.kind {
                for run in &t.story.runs {
                    if !wanted.contains(&run.style.family) {
                        wanted.push(run.style.family.clone());
                    }
                }
            }
        });
    }
    ENGINE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let engine = slot.get_or_insert_with(Engine::new);
        for (k, bytes) in &doc.font_data {
            engine.register(k, bytes.clone());
        }
        wanted.retain(|f| engine.fonts.collection.family_id(f).is_none());
    });
    wanted
}

/// The built-in font files: (file name, key), worked out once.
fn builtin_keys() -> &'static [(&'static str, String)] {
    static KEYS: std::sync::OnceLock<Vec<(&'static str, String)>> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| crate::fonts::builtin_fonts().iter().map(|(name, b)| (*name, crate::fonts::font_key(b))).collect())
}

/// The font files the text in some lists uses, how many text frames there
/// are and their bytes of text.
fn text_use<'a>(doc: &Document, lists: impl Iterator<Item = &'a Vec<crate::model::Object>>) -> (Vec<String>, usize, usize) {
    let (mut used, mut texts, mut letters): (Vec<String>, usize, usize) = (Vec::new(), 0, 0);
    for list in lists {
        crate::model::for_each_object(list, &mut |o| {
            if let crate::model::ObjectKind::Text(t) = &o.kind {
                texts += 1;
                letters += t.story.text.len();
                let mut add = |key: &String| {
                    if !used.contains(key) {
                        used.push(key.clone());
                    }
                };
                match t.flow.placed() {
                    // (Never lays out all pages of a long text.)
                    Some(piece) => flow::for_fonts_of(doc, piece, &mut add),
                    None => layout(doc, t).runs.iter().for_each(|r| add(&r.font_key)),
                }
            }
        });
    }
    (used, texts, letters)
}

/// Keeps the document's font list (`Document::fonts`) in step with its text:
/// every font file the text uses is listed, together with the other files of
/// its family that belong with it (a variable font's italic file, a static
/// weight's italic; for the built-in Source Sans 3 both files). Families no
/// longer used leave the list. Runs after every change (`layout::relayout`).
pub fn sync_fonts(doc: &mut Document) {
    // The active item (and the masters) each time; the waiting ones once.
    let own = text_use(doc, doc.object_lists().chain(doc.own.masters.iter().flat_map(|m| [&m.left.objects, &m.right.objects])));
    let mut used = own.0.clone();
    doc.text_use = crate::items::TextUse(Some(Arc::new(own)));
    for i in 0..doc.waiting.len() {
        let known = doc.waiting[i].text_use.0.clone().unwrap_or_else(|| {
            let item = &doc.waiting[i];
            Arc::new(text_use(doc, item.pages.iter().map(|p| &p.objects).chain(item.own.masters.iter().flat_map(|m| [&m.left.objects, &m.right.objects]))))
        });
        for key in &known.0 {
            if !used.contains(key) {
                used.push(key.clone());
            }
        }
        doc.waiting[i].text_use = crate::items::TextUse(Some(known));
    }
    let builtin = builtin_keys();
    let mut wanted: Vec<(String, String)> = Vec::new(); // (key, file name)
    for key in &used {
        if builtin.iter().any(|(_, k)| k == key) {
            // The built-in family: all its files.
            for (name, k) in builtin {
                if !wanted.iter().any(|(w, _)| w == k) {
                    wanted.push((k.clone(), name.to_string()));
                }
            }
        } else if !wanted.iter().any(|(w, _)| w == key) {
            let name = doc.fonts.iter().find(|f| &f.key == key).map_or_else(|| key.clone(), |f| f.file_name.clone());
            wanted.push((key.clone(), name));
        }
    }
    // Families in use; their other files already listed stay with them.
    let mut families: Vec<String> = Vec::new();
    for (key, name) in &wanted {
        if let Some(f) = doc.fonts.iter().find(|f| &f.key == key) {
            families.push(f.family.clone());
        } else if let Some(bytes) = font_bytes(doc, key) {
            if let Some(record) = crate::model::DocFont::of(name, &bytes) {
                families.push(record.family.clone());
                doc.fonts.push(record);
            }
        }
    }
    let keep = |f: &crate::model::DocFont| families.contains(&f.family) || wanted.iter().any(|(k, _)| *k == f.key);
    if !doc.fonts.iter().all(keep) {
        doc.fonts.retain(keep);
    }
}

/// The bytes of a font file by key: stored in the document, or built in.
pub fn font_bytes(doc: &Document, key: &str) -> Option<FontBytes> {
    if let Some(bytes) = doc.font_data.get(key) {
        return Some(bytes.clone());
    }
    thread_local! {
        static BUILTIN: Vec<(String, FontBytes)> = crate::fonts::builtin_fonts()
            .iter()
            .map(|(_, b)| (crate::fonts::font_key(b), Arc::new(b.to_vec())))
            .collect();
    }
    BUILTIN.with(|list| list.iter().find(|(k, _)| k == key).map(|(_, b)| b.clone()))
}

/// Builds a glyph outline (font coordinates: y up) as a path with y down.
struct Pen(kurbo::BezPath);

impl skrifa::outline::OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((x as f64, -y as f64));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((x as f64, -y as f64));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.quad_to((cx0 as f64, -cy0 as f64), (x as f64, -y as f64));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.curve_to((cx0 as f64, -cy0 as f64), (cx1 as f64, -cy1 as f64), (x as f64, -y as f64));
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

/// The outline of one character of a font (first face), at `size` points,
/// baseline at y = 0, y down. For icon fonts and other single characters.
pub fn char_outline(bytes: &[u8], ch: char, size: f64) -> Option<kurbo::BezPath> {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::DrawSettings;
    use skrifa::MetadataProvider;
    let font = skrifa::FontRef::new(bytes).ok()?;
    let glyph = font.charmap().map(ch)?;
    let outline = font.outline_glyphs().get(glyph)?;
    let mut pen = Pen(kurbo::BezPath::new());
    outline.draw(DrawSettings::unhinted(Size::new(size as f32), LocationRef::default()), &mut pen).ok()?;
    Some(pen.0)
}

/// A line of text in one font, glyph after glyph with their own advances
/// (no shaping: for font previews in the font list), baseline at y = 0, at
/// most `max_width` wide. None if the font lacks one of the characters (a
/// symbol font: the list then shows the name in the interface font).
pub fn line_outline(bytes: &[u8], index: u32, text: &str, size: f64, max_width: f64) -> Option<kurbo::BezPath> {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::DrawSettings;
    use skrifa::MetadataProvider;
    let font = skrifa::FontRef::from_index(bytes, index).ok()?;
    let charmap = font.charmap();
    let metrics = font.glyph_metrics(Size::new(size as f32), LocationRef::default());
    let outlines = font.outline_glyphs();
    let mut path = kurbo::BezPath::new();
    let mut x = 0.0;
    for ch in text.chars() {
        let glyph = charmap.map(ch)?;
        let advance = metrics.advance_width(glyph).unwrap_or(0.0) as f64;
        if x + advance > max_width {
            break;
        }
        if let Some(outline) = outlines.get(glyph) {
            let mut pen = Pen(kurbo::BezPath::new());
            if outline.draw(DrawSettings::unhinted(Size::new(size as f32), LocationRef::default()), &mut pen).is_ok() {
                path.extend(kurbo::Affine::translate((x, 0.0)) * pen.0);
            }
        }
        x += advance;
    }
    Some(path)
}

/// A glyph's true outline in points at the run's size and variable
/// settings (baseline at y = 0, y down), without hinting: the screen and the
/// PDF draw exactly this.
/// How high a face's capital "H" really reaches above the baseline, in
/// points at `size` (None without an "H").
fn real_cap_height(bytes: &[u8], index: u32, coords: &[i16], size: f32) -> Option<f32> {
    use kurbo::Shape;
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::DrawSettings;
    use skrifa::MetadataProvider;
    let font = skrifa::FontRef::from_index(bytes, index).ok()?;
    let glyph = font.charmap().map('H')?;
    let outline = font.outline_glyphs().get(glyph)?;
    let coords: Vec<skrifa::raw::types::F2Dot14> = coords.iter().map(|c| skrifa::raw::types::F2Dot14::from_bits(*c)).collect();
    let mut pen = Pen(kurbo::BezPath::new());
    outline.draw(DrawSettings::unhinted(Size::new(size), LocationRef::new(&coords)), &mut pen).ok()?;
    let top = -pen.0.bounding_box().y0 as f32;
    (top > 0.0).then_some(top)
}

/// A glyph's outline HINTED for the screen at `ppem` real pixels (light
/// hinting: lined up with whole pixels up and down, like the desktop's
/// "slight" setting), y down, in pixels. For the INTERFACE only: documents
/// keep the exact, unhinted outlines (`glyph_outline`).
pub fn hinted_glyph_outline(bytes: &[u8], run: &GlyphRun, glyph: u32, ppem: f32) -> Option<kurbo::BezPath> {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::{DrawSettings, HintingInstance, SmoothMode, Target};
    use skrifa::MetadataProvider;
    type Key = (usize, usize, u32, Vec<i16>, u32);
    thread_local! {
        static HINTERS: RefCell<HashMap<Key, Option<HintingInstance>>> = RefCell::new(HashMap::new());
    }
    let font = skrifa::FontRef::from_index(bytes, run.font_index).ok()?;
    let outlines = font.outline_glyphs();
    let outline = outlines.get(skrifa::GlyphId::new(glyph))?;
    let coords: Vec<skrifa::raw::types::F2Dot14> = run.coords.iter().map(|c| skrifa::raw::types::F2Dot14::from_bits(*c)).collect();
    let key: Key = (bytes.as_ptr() as usize, bytes.len(), run.font_index, run.coords.clone(), ppem.to_bits());
    HINTERS.with(|cell| {
        let mut hinters = cell.borrow_mut();
        if hinters.len() > 64 {
            hinters.clear();
        }
        let hinter = hinters
            .entry(key)
            .or_insert_with(|| {
                let target = Target::Smooth { mode: SmoothMode::Light, symmetric_rendering: true, preserve_linear_metrics: true };
                HintingInstance::new(&outlines, Size::new(ppem), LocationRef::new(&coords), target).ok()
            })
            .as_ref()?;
        let mut pen = Pen(kurbo::BezPath::new());
        outline.draw(DrawSettings::hinted(hinter, false), &mut pen).ok()?;
        Some(pen.0)
    })
}

pub fn glyph_outline(bytes: &[u8], run: &GlyphRun, glyph: u32) -> Option<kurbo::BezPath> {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::DrawSettings;
    use skrifa::MetadataProvider;
    let font = skrifa::FontRef::from_index(bytes, run.font_index).ok()?;
    let outline = font.outline_glyphs().get(skrifa::GlyphId::new(glyph))?;
    let coords: Vec<skrifa::raw::types::F2Dot14> =
        run.coords.iter().map(|c| skrifa::raw::types::F2Dot14::from_bits(*c)).collect();
    let mut pen = Pen(kurbo::BezPath::new());
    outline.draw(DrawSettings::unhinted(Size::new(run.size), LocationRef::new(&coords)), &mut pen).ok()?;
    Some(pen.0)
}

// --- Layout -----------------------------------------------------------------

/// One run of glyphs in one font, size and color, positioned in points
/// from the frame's top-left (y = the baseline).
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphRun {
    /// The font file (`fonts::font_key`) and its face in the file.
    pub font_key: String,
    pub font_index: u32,
    /// Variable font settings (normalized, as the font file counts them).
    pub coords: Vec<i16>,
    /// The same settings as axis values (e.g. weight 700), for fixing a
    /// variable font at this setting in the PDF.
    pub variations: Vec<([u8; 4], f32)>,
    /// Type size in points.
    pub size: f32,
    pub color: Color,
    /// (glyph number in the font, x, baseline y) in points.
    pub glyphs: Vec<(u32, f32, f32)>,
    /// The characters each glyph stands for (for copying text out of the
    /// PDF): a ligature "fi" is one glyph with two characters.
    pub texts: GlyphTexts,
}

/// The characters each glyph stands for, in one string (a small string per
/// letter would take several times the memory of everything else).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GlyphTexts {
    /// (glyph number, where its characters end in `letters`).
    ends: Vec<(u32, u32)>,
    letters: String,
}

impl GlyphTexts {
    pub fn push(&mut self, glyph: u32, chars: &str) {
        self.letters.push_str(chars);
        self.ends.push((glyph, self.letters.len() as u32));
    }

    /// More characters for the last glyph that has any (the rest of a ligature).
    fn add_to_last(&mut self, chars: &str) {
        let start = |k: usize| if k == 0 { 0 } else { self.ends[k - 1].1 };
        // Glyphs after it have no characters, so the string's end is its end.
        let Some(k) = (0..self.ends.len()).rev().find(|&k| self.ends[k].1 > start(k)) else { return };
        self.letters.push_str(chars);
        for e in &mut self.ends[k..] {
            e.1 += chars.len() as u32;
        }
    }

    /// Each glyph with its characters ("" for the further glyphs of one character).
    pub fn iter(&self) -> impl Iterator<Item = (u32, &str)> {
        let mut from = 0;
        self.ends.iter().map(move |&(glyph, end)| {
            let chars = &self.letters[from as usize..end as usize];
            from = end;
            (glyph, chars)
        })
    }

    fn compact(&mut self) {
        self.ends.shrink_to_fit();
        self.letters.shrink_to_fit();
    }
}

/// A laid-out story: its glyphs and the size it needs (points).
#[derive(Clone, Default)]
pub struct TextLayout {
    pub width: f32,
    pub height: f32,
    /// How far the text starts below the frame's top (middle/bottom
    /// alignment in a fixed box; 0 otherwise).
    pub top: f32,
    pub runs: Vec<GlyphRun>,
    /// Underlines and strike-through lines: (left, top, right, bottom) in
    /// points from the frame's top-left, and their color.
    pub lines: Vec<([f32; 4], Color)>,
    /// The first line's capital height and the last line's baseline
    /// (points from the top), for vertical trim.
    pub cap_top: f32,
    pub last_baseline: f32,
}

/// A laid-out story with each paragraph's parley layout, for the cursor and
/// selections. It takes many times the memory of the glyphs, so it is kept
/// only for the few texts being edited (`layout_for`).
pub struct EditLayout {
    laid: Arc<TextLayout>,
    paragraphs: Vec<ParagraphLayout>,
}

impl std::ops::Deref for EditLayout {
    type Target = TextLayout;
    fn deref(&self) -> &TextLayout {
        &self.laid
    }
}

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextLayout").field("width", &self.width).field("height", &self.height).field("runs", &self.runs.len()).finish()
    }
}

/// One paragraph as laid out: where it starts in the story (bytes), its
/// length, its top (points from the frame's top), and parley's layout.
#[derive(Clone)]
struct ParagraphLayout {
    start: usize,
    len: usize,
    top: f32,
    /// Where its lines start (the left indent; less for a hanging first line).
    left: f32,
    layout: Arc<parley::Layout<Ink>>,
    /// In a flowing text (`flow`): where each line really is (None: its
    /// lines are stacked, as parley put them).
    lines: Option<Vec<flow::Shown>>,
}

// --- Editing: cursor, moving, selecting (built on parley's editing tools) ---

/// A cursor position in a story: a byte index (between characters) and
/// which side it belongs to where a line wraps (`upstream` = the end of the
/// line before, otherwise the start of the next line).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Caret {
    pub index: usize,
    pub upstream: bool,
}

impl Caret {
    pub fn at(index: usize) -> Caret {
        Caret { index, upstream: false }
    }
}

/// Where the cursor can move with the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaretMove {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    LineStart,
    LineEnd,
    TextStart,
    TextEnd,
}

/// A rectangle in points from the frame's top-left: (left, top, right, bottom).
pub type TextRect = (f32, f32, f32, f32);

impl TextLayout {
    /// Moves everything down (text placed lower in its box).
    fn shift_down(&mut self, dy: f32) {
        self.top += dy;
        for run in &mut self.runs {
            for g in &mut run.glyphs {
                g.2 += dy;
            }
        }
        for (r, _) in &mut self.lines {
            r[1] += dy;
            r[3] += dy;
        }
    }

    /// Gives back spare room, and about how many bytes it takes.
    fn compact(&mut self) -> usize {
        let mut bytes = std::mem::size_of::<TextLayout>();
        for run in &mut self.runs {
            run.glyphs.shrink_to_fit();
            run.texts.compact();
            bytes += std::mem::size_of::<GlyphRun>() + run.font_key.len() + run.coords.len() * 2 + run.variations.len() * 8;
            bytes += run.glyphs.len() * 12 + run.texts.ends.len() * 8 + run.texts.letters.len();
        }
        self.runs.shrink_to_fit();
        bytes + self.lines.len() * 20
    }
}

impl EditLayout {
    /// The paragraph holding byte `index` (a paragraph break belongs to the
    /// paragraph before it).
    fn paragraph_of(&self, index: usize) -> Option<usize> {
        if self.paragraphs.is_empty() {
            return None;
        }
        Some(self.paragraphs.iter().rposition(|p| p.start <= index).unwrap_or(0))
    }

    fn cursor_in(&self, p: &ParagraphLayout, caret: Caret) -> parley::Cursor {
        let local = caret.index.saturating_sub(p.start).min(p.len);
        let affinity = if caret.upstream { parley::Affinity::Upstream } else { parley::Affinity::Downstream };
        parley::Cursor::from_byte_index(&p.layout, local, affinity)
    }

    fn caret_from(&self, p: &ParagraphLayout, cursor: parley::Cursor) -> Caret {
        let local = if p.len == 0 { 0 } else { cursor.index().min(p.len) };
        Caret { index: p.start + local, upstream: cursor.affinity() == parley::Affinity::Upstream }
    }

    /// The cursor's line: (x, top, bottom) in points from the frame's top-left.
    /// In a flowing text None when another frame shows it.
    pub fn caret_line(&self, caret: Caret) -> Option<(f32, f32, f32)> {
        if self.flows() {
            return self.flow_caret_line(caret);
        }
        let p = &self.paragraphs[self.paragraph_of(caret.index)?];
        let b = self.cursor_in(p, caret).geometry(&p.layout, 1.0);
        Some((b.x0 as f32 + p.left, b.y0 as f32 + p.top, b.y1 as f32 + p.top))
    }

    /// The cursor position nearest to a point (points from the frame's top-left).
    pub fn caret_at(&self, x: f32, y: f32) -> Caret {
        if self.flows() {
            return self.flow_caret_at(x, y);
        }
        let Some(p) = self
            .paragraphs
            .iter()
            .find(|p| y < p.top + p.layout.height())
            .or(self.paragraphs.last())
        else {
            return Caret::default();
        };
        self.caret_from(p, parley::Cursor::from_point(&p.layout, x - p.left, y - p.top))
    }

    /// Moves the cursor. `goal_x` keeps the column while going up and down
    /// (returned for the next move; None after other moves).
    pub fn move_caret(&self, text_len: usize, caret: Caret, how: CaretMove, goal_x: Option<f32>) -> (Caret, Option<f32>) {
        let Some(i) = self.paragraph_of(caret.index) else { return (caret, None) };
        let p = &self.paragraphs[i];
        let selection = parley::Selection::new(self.cursor_in(p, caret), self.cursor_in(p, caret));
        // Within the paragraph, or on into the next/previous one.
        let step = |moved: parley::Selection, forward: bool| -> Caret {
            let next = self.caret_from(p, moved.focus());
            let stuck = p.len == 0 || next.index == caret.index;
            match (stuck, forward) {
                // (A line feed lies between them; the paragraph itself may be
                // shown in another linked frame.)
                (true, true) if p.start + p.len < text_len => Caret::at(p.start + p.len + 1),
                (true, false) if p.start > 0 => Caret::at(p.start - 1),
                _ => next,
            }
        };
        match how {
            CaretMove::Left => (step(selection.previous_visual(&p.layout, false), false), None),
            CaretMove::Right => (step(selection.next_visual(&p.layout, false), true), None),
            CaretMove::WordLeft => (step(selection.previous_visual_word(&p.layout, false), false), None),
            CaretMove::WordRight => (step(selection.next_visual_word(&p.layout, false), true), None),
            CaretMove::LineStart => (self.caret_from(p, selection.line_start(&p.layout, false).focus()), None),
            CaretMove::LineEnd => (self.caret_from(p, selection.line_end(&p.layout, false).focus()), None),
            CaretMove::TextStart => (Caret::at(0), None),
            CaretMove::TextEnd => (Caret::at(text_len), None),
            CaretMove::Up | CaretMove::Down if self.flows() => {
                let (moved, goal) = self.flow_up_down(caret, how == CaretMove::Up, goal_x);
                (moved.unwrap_or(caret), Some(goal))
            }
            CaretMove::Up | CaretMove::Down => {
                let Some((x, top, bottom)) = self.caret_line(caret) else { return (caret, goal_x) };
                let x = goal_x.unwrap_or(x);
                if how == CaretMove::Up {
                    if top <= 0.01 {
                        return (Caret::at(0), Some(x));
                    }
                    (self.caret_at(x, top - 0.5), Some(x))
                } else {
                    if bottom >= self.height - 0.01 {
                        return (Caret::at(text_len), Some(x));
                    }
                    (self.caret_at(x, bottom + 0.5), Some(x))
                }
            }
        }
    }

    /// The highlight rectangles of a selection (byte range).
    pub fn selection_rects(&self, range: std::ops::Range<usize>) -> Vec<TextRect> {
        self.selection_rects_between(range, f32::NEG_INFINITY, f32::INFINITY)
    }

    /// The same, but only of the paragraphs reaching between two heights
    /// (what is in view of a very long text).
    pub fn selection_rects_between(&self, range: std::ops::Range<usize>, from: f32, to: f32) -> Vec<TextRect> {
        if self.flows() {
            return self.flow_selection_rects(range);
        }
        let mut out = Vec::new();
        for p in &self.paragraphs {
            if p.top > to || p.top + p.layout.height() < from {
                continue;
            }
            let (a, b) = (range.start.max(p.start), range.end.min(p.start + p.len));
            let reaches_break = range.end > p.start + p.len && range.start <= p.start + p.len;
            if a < b {
                let s = parley::Selection::new(
                    parley::Cursor::from_byte_index(&p.layout, a - p.start, parley::Affinity::Downstream),
                    parley::Cursor::from_byte_index(&p.layout, b - p.start, parley::Affinity::Upstream),
                );
                for (r, _) in s.geometry(&p.layout) {
                    out.push((r.x0 as f32 + p.left, r.y0 as f32 + p.top, r.x1 as f32 + p.left, r.y1 as f32 + p.top));
                }
            }
            // A selected paragraph break shows as a small block at the line's end.
            if reaches_break {
                let c = parley::Cursor::from_byte_index(&p.layout, p.len, parley::Affinity::Upstream);
                let g = c.geometry(&p.layout, 1.0);
                let w = ((g.y1 - g.y0) * 0.25) as f32;
                out.push((g.x0 as f32 + p.left, g.y0 as f32 + p.top, g.x0 as f32 + p.left + w, g.y1 as f32 + p.top));
            }
        }
        out
    }
}

/// A word (letters and digits) around byte `index`, or the single other
/// character there (double-click).
/// The nearest character boundary at or before `index`.
pub fn floor_boundary(text: &str, index: usize) -> usize {
    let mut i = index.min(text.len());
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub fn word_range(text: &str, index: usize) -> std::ops::Range<usize> {
    let index = floor_boundary(text, index);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'' || c == '\u{2BC}' || c == '\u{2BB}' || c == '\u{2019}';
    let index = index.min(text.len());
    let after = text[index..].chars().next();
    let before = text[..index].chars().next_back();
    // The character after the position decides (the one clicked on); at the
    // end of a line, the one before.
    let word_here = match after {
        Some(c) if c != '\n' => is_word(c),
        _ => before.is_some_and(is_word),
    };
    if !word_here {
        return match after {
            Some(c) if c != '\n' => index..index + c.len_utf8(),
            _ => index..index,
        };
    }
    let start = text[..index].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(index, |(i, _)| i);
    let end = index + text[index..].chars().take_while(|c| is_word(*c)).map(char::len_utf8).sum::<usize>();
    start..end
}

/// The paragraph around byte `index` (without its break), for a triple-click.
pub fn paragraph_range(text: &str, index: usize) -> std::ops::Range<usize> {
    let index = floor_boundary(text, index);
    let start = text[..index].rfind('\n').map_or(0, |i| i + 1);
    let end = text[index..].find('\n').map_or(text.len(), |i| index + i);
    start..end
}

impl Story {
    /// Changes the character style of a byte range (`change` edits each
    /// style there); neighbours that end up equal are joined. An empty range
    /// in an empty story changes the style kept for typing.
    pub fn restyle(&self, range: std::ops::Range<usize>, change: &dyn Fn(&mut CharStyle)) -> Story {
        let mut out = self.clone();
        if self.text.is_empty() {
            for run in &mut out.runs {
                change(&mut run.style);
            }
            return out;
        }
        let mut runs: Vec<Run> = Vec::new();
        let mut push = |run: Run| {
            if run.len == 0 {
                return;
            }
            match runs.last_mut() {
                Some(last) if last.style == run.style => last.len += run.len,
                _ => runs.push(run),
            }
        };
        let mut at = 0;
        for run in &self.runs {
            let end = at + run.len;
            let (a, b) = (at.max(range.start), end.min(range.end));
            if a < b {
                push(Run { len: a - at, style: run.style.clone() });
                let mut style = run.style.clone();
                change(&mut style);
                push(Run { len: b - a, style });
                push(Run { len: end - b, style: run.style.clone() });
            } else {
                push(run.clone());
            }
            at = end;
        }
        out.runs = runs;
        out
    }

    /// The character styles used in a byte range (at least the one at its
    /// start, for an empty range).
    pub fn styles_in(&self, range: std::ops::Range<usize>) -> Vec<&CharStyle> {
        let mut out: Vec<&CharStyle> = Vec::new();
        let mut at = 0;
        for run in &self.runs {
            let end = at + run.len;
            if at.max(range.start) < end.min(range.end) && !out.contains(&&run.style) {
                out.push(&run.style);
            }
            at = end;
        }
        if out.is_empty() {
            out.extend(self.style_at(range.start));
        }
        out
    }

    /// The paragraph numbers a byte range touches.
    pub fn paragraphs_in(&self, range: std::ops::Range<usize>) -> std::ops::RangeInclusive<usize> {
        self.paragraph_index(range.start)..=self.paragraph_index(range.end)
    }

    /// The paragraph number holding byte `index`.
    pub fn paragraph_index(&self, index: usize) -> usize {
        self.text[..index.min(self.text.len())].matches('\n').count()
    }

    /// A copy of part of the story (text, styles, the paragraphs it touches).
    pub fn slice(&self, range: std::ops::Range<usize>) -> Story {
        let text = self.text[range.clone()].to_string();
        let mut runs = Vec::new();
        let mut at = 0;
        for run in &self.runs {
            let (a, b) = (at.max(range.start), (at + run.len).min(range.end));
            if a < b {
                runs.push(Run { len: b - a, style: run.style.clone() });
            }
            at += run.len;
        }
        if text.is_empty() {
            runs = self.style_at(range.start).map(|s| Run { len: 0, style: s.clone() }).into_iter().collect();
        }
        let (pa, pb) = (self.paragraph_index(range.start), self.paragraph_index(range.end));
        Story { text, runs, paragraphs: self.paragraphs[pa..=pb.min(self.paragraphs.len().saturating_sub(1))].to_vec() }
    }

    /// Replaces a byte range with plain text in one style. New paragraphs
    /// (line feeds in the text) take the style of the paragraph they start in.
    pub fn replace(&self, range: std::ops::Range<usize>, text: &str, style: &CharStyle) -> Story {
        let pa = self.paragraph_index(range.start);
        let paragraph = self.paragraphs.get(pa).cloned().unwrap_or_else(ParagraphStyle::standard);
        let piece = Story {
            text: text.to_string(),
            runs: if text.is_empty() { Vec::new() } else { vec![Run { len: text.len(), style: style.clone() }] },
            paragraphs: {
                // New paragraphs keep the list but never its restart.
                let next = ParagraphStyle { list_start: None, starts: None, ..paragraph.clone() };
                let mut v = vec![next; text.split('\n').count()];
                v[0] = paragraph;
                v
            },
        };
        self.replace_with(range, &piece)
    }

    /// Replaces a byte range with another story's text and styles. The first
    /// pasted paragraph joins the paragraph it lands in (keeping its style);
    /// the following ones keep their own; the text after the range joins the
    /// last pasted paragraph.
    pub fn replace_with(&self, range: std::ops::Range<usize>, piece: &Story) -> Story {
        let (pa, pb) = (self.paragraph_index(range.start), self.paragraph_index(range.end));
        let mut text = String::with_capacity(self.text.len() + piece.text.len());
        text.push_str(&self.text[..range.start]);
        text.push_str(&piece.text);
        text.push_str(&self.text[range.end..]);
        // Runs: before the range, the piece, after the range; equal neighbours joined.
        let mut runs: Vec<Run> = Vec::new();
        let push = |run: Run, runs: &mut Vec<Run>| {
            if run.len == 0 {
                return;
            }
            match runs.last_mut() {
                Some(last) if last.style == run.style => last.len += run.len,
                _ => runs.push(run),
            }
        };
        let mut at = 0;
        for run in &self.runs {
            let end = at + run.len;
            if at < range.start {
                push(Run { len: end.min(range.start) - at, style: run.style.clone() }, &mut runs);
            }
            at = end;
        }
        for run in &piece.runs {
            push(run.clone(), &mut runs);
        }
        let mut at = 0;
        for run in &self.runs {
            let end = at + run.len;
            if end > range.end {
                push(Run { len: end - at.max(range.end), style: run.style.clone() }, &mut runs);
            }
            at = end;
        }
        if text.is_empty() {
            // Keep the style for what is typed next.
            let style = piece.runs.first().or_else(|| self.runs.first()).map(|r| r.style.clone());
            runs = style.map(|style| Run { len: 0, style }).into_iter().collect();
        }
        let mut paragraphs = self.paragraphs[..pa.min(self.paragraphs.len())].to_vec();
        paragraphs.push(self.paragraphs.get(pa).cloned().unwrap_or_else(ParagraphStyle::standard));
        paragraphs.extend(piece.paragraphs.iter().skip(1).cloned());
        paragraphs.extend(self.paragraphs.iter().skip(pb + 1).cloned());
        Story { text, runs, paragraphs }
    }
}


/// The brush parley carries per character: our color, the variable font
/// settings (axes) asked for (so the PDF fixes the font there too), how far
/// superscript/subscript moves (points, down = positive), and the lines.
#[derive(Debug, Clone, PartialEq, Default)]
struct Ink {
    color: (u8, u8, u8),
    axes: Vec<([u8; 4], f32)>,
    shift: f32,
    underline: bool,
    strike: bool,
    /// The style's type size, and its size as superscript/subscript (both
    /// before small caps): lines keep one place and thickness along a run
    /// of mixed small and big letters.
    full: f32,
    sized: f32,
    /// Own line settings as parts of the size (underline offset and
    /// thickness, strike height and thickness); None = the font's.
    lines: [Option<f32>; 4],
}

/// The text engine of this thread: parley's font and layout contexts with
/// the fonts registered so far, and the layouts made so far.
struct Engine {
    fonts: FontContext,
    layout: LayoutContext<Ink>,
    /// Font key -> registered; blob id -> font key.
    registered: HashMap<String, ()>,
    keys: HashMap<u64, String>,
    cache: HashMap<String, Kept>,
    /// Bytes the layouts in `cache` take, and how many they may take before
    /// the ones not used for longest are dropped.
    bytes: usize,
    limit: usize,
    /// Counts the uses of layouts (`Kept::used`).
    clock: u64,
    /// The texts being edited (the newest last).
    editing: Vec<(String, Arc<EditLayout>)>,
    /// The latest layout per frame look (story, width, box), whatever the
    /// document's fonts: for questions asked without the document.
    latest: HashMap<String, Arc<TextLayout>>,
    /// (font blob, face, feature tag) -> the glyphs the feature changes.
    features: HashMap<(u64, u32, [u8; 4]), Arc<std::collections::HashSet<u32>>>,
    /// What page numbers and page counts show in the layout being made.
    fields: (String, String),
    /// Finished paragraphs (`done`).
    done: done::Kept,
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}

/// A layout kept for reuse: its place in `Engine::latest`, its bytes, and
/// when it was last used.
struct Kept {
    laid: Arc<TextLayout>,
    look: String,
    bytes: usize,
    used: u64,
}

/// The layouts kept for reuse take at most this many bytes, more in a
/// document with much text (`keep_layouts`).
const CACHE_BYTES: usize = 64 << 20;
/// How many layouts with cursor data are kept.
const EDITING: usize = 16;

/// Makes room for the layouts of `letters` bytes of text in `texts` frames,
/// about twice over. With less room than the document needs, every change
/// would lay out all its text again.
pub(crate) fn keep_layouts(texts: usize, letters: usize) {
    ENGINE.with(|cell| cell.borrow_mut().get_or_insert_with(Engine::new).limit = CACHE_BYTES + 2 * (texts * 2000 + letters * 40));
}

impl Engine {
    fn new() -> Engine {
        let mut e = Engine {
            fonts: FontContext::new(),
            layout: LayoutContext::new(),
            registered: HashMap::new(),
            keys: HashMap::new(),
            cache: HashMap::new(),
            bytes: 0,
            limit: CACHE_BYTES,
            clock: 0,
            editing: Vec::new(),
            latest: HashMap::new(),
            features: HashMap::new(),
            fields: (String::new(), String::new()),
            done: Default::default(),
        };
        for (_, bytes) in fonts::builtin_fonts() {
            e.register(&fonts::font_key(bytes), Arc::new(bytes.to_vec()));
        }
        e
    }

    /// Another engine with the same fonts, for a thread of its own.
    fn helper(&self) -> Engine {
        Engine {
            fonts: self.fonts.clone(),
            layout: LayoutContext::new(),
            registered: self.registered.clone(),
            keys: self.keys.clone(),
            cache: HashMap::new(),
            bytes: 0,
            limit: 0,
            clock: 0,
            editing: Vec::new(),
            latest: HashMap::new(),
            features: self.features.clone(),
            fields: self.fields.clone(),
            done: Default::default(),
        }
    }

    fn register(&mut self, key: &str, bytes: FontBytes) {
        if self.registered.contains_key(key) {
            return;
        }
        let blob = Blob::new(Arc::new(bytes.as_ref().clone()));
        self.keys.insert(blob.id(), key.to_string());
        self.fonts.collection.register_fonts(blob, None);
        self.registered.insert(key.to_string(), ());
    }

    fn keep(&mut self, key: String, look: String, laid: Arc<TextLayout>, bytes: usize) {
        let bytes = bytes + key.len() + 2 * look.len() + 200;
        self.clock += 1;
        self.latest.insert(look.clone(), laid.clone());
        if let Some(old) = self.cache.insert(key, Kept { laid, look, bytes, used: self.clock }) {
            self.bytes -= old.bytes;
        }
        self.bytes += bytes;
        if self.bytes <= self.limit {
            return;
        }
        // Over the limit: the ones not used for longest go, down to 3/4 of it.
        let mut by_age: Vec<(u64, usize)> = self.cache.values().map(|k| (k.used, k.bytes)).collect();
        by_age.sort_unstable();
        let mut over = self.bytes.saturating_sub(self.limit / 4 * 3);
        let mut before = 0;
        for (used, bytes) in by_age {
            if over == 0 || used == self.clock {
                break;
            }
            over = over.saturating_sub(bytes);
            before = used;
        }
        let latest = &mut self.latest;
        let gone = &mut self.bytes;
        self.cache.retain(|_, k| {
            if k.used > before {
                return true;
            }
            *gone -= k.bytes;
            if latest.get(&k.look).is_some_and(|l| Arc::ptr_eq(l, &k.laid)) {
                latest.remove(&k.look);
            }
            false
        });
    }
}

fn look_key(frame: &TextFrame) -> String {
    if let Some(piece) = frame.flow.placed() {
        return format!("flow {:x}", piece.stamp);
    }
    format!(
        "{}|{:?}|{:?}|{:?}|{:?}|{}",
        serde_json::to_string(&frame.story).unwrap_or_default(),
        frame.trim,
        frame.sizing,
        frame.width.units(),
        frame.valign,
        frame.height.units()
    )
}

/// The area a frame's text covers (points: left, top, right, bottom on the
/// page): its box, and text spilling out of a fixed box below or beside it.
/// Uses the layout already made (the frame was drawn before anyone clicks
/// it); without one, just the box.
pub fn text_area(frame: &TextFrame) -> (f64, f64, f64, f64) {
    let (x, y) = (frame.x.to_pt(), frame.y.to_pt());
    let (mut right, mut bottom) = (x + frame.width.to_pt(), y + frame.height.to_pt());
    let laid = ENGINE.with(|cell| cell.borrow().as_ref().and_then(|e| e.latest.get(&look_key(frame)).cloned()));
    if let Some(l) = laid {
        right = right.max(x + l.width as f64);
        bottom = bottom.max(y + (l.top + l.height) as f64);
    }
    (x, y, right, bottom)
}

/// Names what a frame's text looks like (not where it is, nor where in a
/// long text it stands): two frames with the same number look the same.
pub fn look_number(doc: &Document, frame: &TextFrame) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    match frame.flow.placed() {
        Some(piece) if !piece.master => {
            piece.drawn.hash(&mut h);
            doc.font_data.keys().for_each(|k| k.hash(&mut h));
        }
        _ => Asked::of(doc, frame).key.hash(&mut h),
    }
    h.finish()
}

/// Names a frame of a flowing text whatever it shows now (None: another
/// kind of text).
pub fn frame_number(frame: &TextFrame) -> Option<u64> {
    frame.flow.placed().map(|p| p.head.get().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ p.first_column() as u64)
}

/// The biggest letters of what the frame shows, in points.
pub fn biggest_letters(frame: &TextFrame) -> f64 {
    let of = |story: &Story| story.runs.iter().map(|r| r.style.size.to_pt()).fold(0.0, f64::max);
    match frame.flow.placed() {
        Some(piece) => piece.paragraphs.iter().map(|p| of(&p.story)).fold(0.0, f64::max),
        None => of(&frame.story),
    }
}

/// Does its look depend on the page it is on (page numbers, masters)?
pub fn depends_on_page(frame: &TextFrame) -> bool {
    frame.flow.placed().is_some_and(|p| p.master) || has_fields(&frame.story.text)
}

/// Lay out a frame's story with the document's fonts. Cached: the same
/// story at the same width is laid out once.
pub fn layout(doc: &Document, frame: &TextFrame) -> Arc<TextLayout> {
    let asked = Asked::of(doc, frame);
    ENGINE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let engine = slot.get_or_insert_with(Engine::new);
        engine.clock += 1;
        if let Some(done) = engine.cache.get_mut(&asked.key) {
            done.used = engine.clock;
            return done.laid.clone();
        }
        make(engine, doc, frame, asked).0
    })
}

/// `layout` as if nothing stood in the text's way (one column, not linked).
pub(crate) fn layout_plain(doc: &Document, frame: &TextFrame) -> Arc<TextLayout> {
    if frame.flow.placed().is_none() {
        return layout(doc, frame);
    }
    let mut plain = frame.clone();
    plain.flow = Default::default();
    layout(doc, &plain)
}

/// `layout` with what the cursor and selections need.
fn edit_layout(doc: &Document, frame: &TextFrame) -> Arc<EditLayout> {
    let asked = Asked::of(doc, frame);
    ENGINE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let engine = slot.get_or_insert_with(Engine::new);
        if let Some(i) = engine.editing.iter().position(|e| e.0 == asked.key) {
            let found = engine.editing.remove(i);
            engine.editing.push(found.clone());
            return found.1;
        }
        let key = asked.key.clone();
        let (laid, paragraphs) = make(engine, doc, frame, asked);
        let result = Arc::new(EditLayout { laid, paragraphs });
        if engine.editing.len() >= EDITING {
            engine.editing.remove(0);
        }
        engine.editing.push((key, result.clone()));
        result
    })
}

/// What a layout depends on, and its name in the cache.
struct Asked {
    key: String,
    width: Option<f32>,
    lower: Option<(VerticalAlign, i64)>,
    fields: (String, String),
}

impl Asked {
    fn of(doc: &Document, frame: &TextFrame) -> Asked {
        if frame.flow.placed().is_some() {
            let fonts = doc.font_data.keys().map(|k| k.as_str()).collect::<Vec<_>>().join(",");
            let mut key = format!("{}|{fonts}", look_key(frame));
            // A master's text shows another number on each page.
            let mut fields = (String::new(), String::new());
            if frame.flow.placed().is_some_and(|p| p.master) && has_fields(&frame.story.text) {
                fields = field_texts(doc);
                key = format!("{key}|{fields:?}");
            }
            return Asked { key, width: None, lower: None, fields };
        }
        let width = match frame.sizing {
            TextSizing::AutoWidth => None,
            _ => Some(frame.width.to_pt() as f32),
        };
        // Text in a fixed box can sit lower (middle, bottom).
        let lower = (frame.sizing == TextSizing::Fixed && frame.valign != VerticalAlign::Top)
            .then(|| (frame.valign, frame.height.units()));
        // Page numbers: the same text lays out differently on each page.
        let fields = if has_fields(&frame.story.text) { field_texts(doc) } else { (String::new(), String::new()) };
        let key = format!(
            "{}|{:?}|{:?}|{:?}|{:?}|{}",
            serde_json::to_string(&frame.story).unwrap_or_default(),
            width,
            lower,
            frame.trim,
            fields,
            // The font files at hand (a font found later lays the text out again).
            doc.font_data.keys().map(|k| k.as_str()).collect::<Vec<_>>().join(",")
        );
        Asked { key, width, lower, fields }
    }
}

/// Lays a frame out and keeps the result.
fn make(engine: &mut Engine, doc: &Document, frame: &TextFrame, asked: Asked) -> (Arc<TextLayout>, Vec<ParagraphLayout>) {
    let Asked { key, width, lower, fields } = asked;
    for (k, bytes) in &doc.font_data {
        engine.register(k, bytes.clone());
    }
    if let Some(piece) = frame.flow.placed() {
        let (mut laid, paragraphs) = flow::lay_out_piece(engine, piece, &fields);
        let bytes = laid.compact();
        let result = Arc::new(laid);
        engine.keep(key, look_key(frame), result.clone(), bytes);
        return (result, paragraphs);
    }
    engine.fields = fields;
    let (mut laid, mut paragraphs) = lay_out(engine, &frame.story, width);
    let mut shift_down = |laid: &mut TextLayout, dy: f32| {
        laid.shift_down(dy);
        for p in &mut paragraphs {
            p.top += dy;
        }
    };
    // Vertical trim: from the first line's capitals to the last baseline.
    if frame.trim == VerticalTrim::CapToBaseline {
        let (top, bottom) = (laid.cap_top, laid.last_baseline);
        shift_down(&mut laid, -top);
        laid.top = 0.0;
        laid.height = (bottom - top).max(0.0);
    }
    if let Some((valign, _)) = lower {
        let spare = frame.height.to_pt() as f32 - laid.height;
        let shift = match valign {
            VerticalAlign::Middle => spare / 2.0,
            _ => spare,
        };
        // Text taller than the box stays at the top (it spills out below).
        if shift > 0.0 {
            shift_down(&mut laid, shift);
        }
    }
    let bytes = laid.compact();
    let result = Arc::new(laid);
    engine.keep(key, look_key(frame), result.clone(), bytes);
    (result, paragraphs)
}

/// Each paragraph is laid out on its own (its own alignment and line
/// spacing) and they are stacked; an empty paragraph keeps one line of the
/// style around it.
fn lay_out(engine: &mut Engine, story: &Story, width: Option<f32>) -> (TextLayout, Vec<ParagraphLayout>) {
    match width {
        Some(w) => done::lay_out_wide(engine, story, w),
        None => lay_out_auto(engine, story),
    }
}

/// Auto width: as wide as the longest line.
fn lay_out_auto(engine: &mut Engine, story: &Story) -> (TextLayout, Vec<ParagraphLayout>) {
    let mut out = TextLayout::default();
    let mut kept = Vec::new();
    let mut paragraphs = Vec::new();
    let mut start = 0;
    for (i, para_text) in story.text.split('\n').enumerate() {
        let style = story.paragraphs.get(i).cloned().unwrap_or_else(ParagraphStyle::standard);
        paragraphs.push((start, para_text, style));
        start += para_text.len() + 1;
    }
    // Auto width: the paragraphs are aligned within the widest one.
    let mut laid = Vec::new();
    for (start, para_text, style) in &paragraphs {
        let mut layout = lay_out_paragraph(engine, story, *start, para_text, style.clone(), &[]);
        // Measure the unbroken line first.
        layout.break_all_lines(None);
        laid.push(layout);
    }
    // List markers: laid out on their own in the style at the paragraph's
    // start; the text hangs beside them (1.5 em, or the marker and half an em).
    let numbers = list_numbers(&paragraphs.iter().map(|p| p.2.clone()).collect::<Vec<_>>());
    let mut markers: Vec<Option<(parley::Layout<Ink>, f32)>> = Vec::new();
    for (i, (start, _, style)) in paragraphs.iter().enumerate() {
        if style.list.is_none() {
            markers.push(None);
            continue;
        }
        markers.push(Some(marker_of(engine, story, *start, &list_marker(style.list, numbers[i]))));
    }
    let hang_of = |i: usize| markers[i].as_ref().map(|m| m.1);
    // Auto width with tabs: measured with the tabs reaching their stops.
    for (i, (start, para_text, style)) in paragraphs.iter().enumerate() {
        if para_text.contains('\t') {
            let left = indents(style, hang_of(i)).0;
            laid[i] = tabbed(engine, story, *start, para_text, style, &|_| left, &|l| l.break_all_lines(None)).0;
        }
    }
    // Auto width: a hair wider than the widest line (with its indents), so
    // the line never breaks again.
    let auto_width = laid
        .iter()
        .zip(&paragraphs)
        .enumerate()
        .map(|(i, (l, (_, _, style)))| {
            let (left, first, right) = indents(style, hang_of(i));
            left + l.width() + if style.indent_first.units() > 0 && hang_of(i).is_none() { first } else { 0.0 } + right
        })
        .fold(0.0, f32::max);
    let container = auto_width + 0.001;
    let count = paragraphs.len();
    let mut y = 0.0f32;
    for (i, (mut layout, (para_start, para_text, style))) in laid.into_iter().zip(paragraphs).enumerate() {
        if i > 0 {
            y += style.space_before.to_pt() as f32;
        }
        let (left, first, right) = indents(&style, hang_of(i));
        let setup = |layout: &mut parley::Layout<Ink>| {
            set_up(layout, &style, first);
            layout.break_all_lines(Some((container - left - right).max(1.0)));
        };
        let mut fits = Vec::new();
        if para_text.contains('\t') {
            (layout, fits) = tabbed(engine, story, para_start, para_text, &style, &|_| left, &setup);
        } else {
            setup(&mut layout);
        }
        // Vertical trim's edges: the capitals of the first line (the
        // tallest capitals on it), the baseline of the last.
        if i == 0 {
            if let Some(line) = layout.lines().next() {
                out.cap_top = y + line.metrics().baseline - line_caps(&line);
            }
        }
        if let Some(line) = layout.lines().last() {
            out.last_baseline = y + line.metrics().baseline;
        }
        out.width = out.width.max(auto_width);
        emit(engine, &mut out, story, para_start, para_text, &layout, &fits, markers[i].as_ref().map(|m| (&m.0, style.indent_left.to_pt() as f32)), &|_| Some((left, y)));
        let height = layout.height();
        kept.push(ParagraphLayout { start: para_start, len: para_text.len(), top: y, left, layout: Arc::new(layout), lines: None });
        y += height;
        if i + 1 < count {
            y += style.space_after.to_pt() as f32;
        }
    }
    out.height = y;
    (out, kept)
}

/// A list marker laid out in the style at the paragraph's start, and how far
/// the text hangs beside it (1.5 em, or the marker and half an em).
fn marker_of(engine: &mut Engine, story: &Story, start: usize, text: &str) -> (parley::Layout<Ink>, f32) {
    let mut st = story.style_at(start).cloned().unwrap_or_else(CharStyle::standard);
    st.underline = false;
    st.strike = false;
    st.position = TextPosition::Normal;
    st.case = TextCase::AsTyped;
    if engine.fonts.collection.family_id(&st.family).is_none() {
        st.family = BUILTIN_FILE_FAMILY.to_string();
    }
    // A font without the bullet's shape: the built-in font draws it.
    let has_all = face_of(engine, &st).is_some_and(|(blob, index)| text.chars().all(|c| fonts::glyph_for(blob.data(), index, c) != 0));
    if !has_all {
        st.family = BUILTIN_FILE_FAMILY.to_string();
        st.axes.clear();
    }
    let size = st.size.to_pt() as f32;
    let mut builder = engine.layout.ranged_builder(&mut engine.fonts, text, 1.0, false);
    push_style(&mut builder, &st, None);
    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    let hang = (1.5 * size).max(layout.width() + 0.5 * size);
    (layout, hang)
}

/// Indents in points: where the lines start (a hanging first line starts
/// further left), the first line's extra indent, and the right indent. A
/// list item's lines all start beside its marker.
fn indents(style: &ParagraphStyle, hang: Option<f32>) -> (f32, f32, f32) {
    let (l, r, f) = (style.indent_left.to_pt() as f32, style.indent_right.to_pt() as f32, style.indent_first.to_pt() as f32);
    match hang {
        Some(h) => (l + h, 0.0, r),
        None => (l + f.min(0.0), f.abs(), r),
    }
}

/// The first line's indent and the alignment (before the lines are broken).
fn set_up(layout: &mut parley::Layout<Ink>, style: &ParagraphStyle, first: f32) {
    let alignment = match style.align {
        TextAlign::Left => Alignment::Left,
        TextAlign::Center => Alignment::Center,
        TextAlign::Right => Alignment::Right,
        TextAlign::Justify | TextAlign::JustifyAll => Alignment::Justify,
    };
    let options = AlignmentOptions {
        last_line_alignment: (style.align == TextAlign::JustifyAll).then_some(Alignment::Justify),
        ..AlignmentOptions::default()
    };
    if first > 0.0 {
        layout.set_text_indent(first, parley::IndentOptions { each_line: false, hanging: style.indent_first.units() < 0 });
    }
    layout.set_alignment(alignment, options);
}

/// The height of the tallest capitals on a line.
fn line_caps(line: &parley::Line<'_, Ink>) -> f32 {
    let mut cap = 0.0f32;
    for item in line.items() {
        if let PositionedLayoutItem::GlyphRun(g) = item {
            let m = g.run().font_metrics();
            // The real top of the font's "H" at this weight (the
            // cap height a font states is often a little off).
            let run = g.run();
            let bits: Vec<i16> = run.normalized_coords().iter().map(|c| c.to_bits()).collect();
            let real = real_cap_height(run.font().data.data(), run.font().index, &bits, run.font_size());
            cap = cap.max(real.or(m.cap_height).unwrap_or(m.ascent * 0.7));
        }
    }
    cap
}

/// Adds a paragraph's letters and lines to a layout. `place` says how far
/// each of its lines moves right and down from where parley put it (None: the
/// line is shown elsewhere, in another linked frame); `marker`: its list
/// marker and where that starts.
#[allow(clippy::too_many_arguments)]
fn emit(
    engine: &mut Engine,
    out: &mut TextLayout,
    story: &Story,
    para_start: usize,
    para_text: &str,
    layout: &parley::Layout<Ink>,
    fits: &[TabFit],
    marker: Option<(&parley::Layout<Ink>, f32)>,
    place: &dyn Fn(usize) -> Option<(f32, f32)>,
) {
    let mut tabs_seen: Vec<(usize, f32, f32, f32)> = Vec::new();
    let mut fields_seen: Vec<(usize, char, f32, f32)> = Vec::new();
    for (number, line) in layout.lines().enumerate() {
        let Some((left, y)) = place(number) else { continue };
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else { continue };
            let run = glyph_run.run();
            // The first glyph of each cluster stands for the cluster's text.
            // Tabs draw nothing (their glyph is left out); their gaps
            // are remembered for leaders.
            let mut texts = GlyphTexts::default();
            let mut skip: Vec<usize> = Vec::new();
            let mut gi = 0;
            let mut cx = glyph_run.offset();
            for cluster in run.visual_clusters() {
                let range = cluster.text_range();
                let n = cluster.glyphs().count();
                let piece = para_text.get(range.clone());
                if piece == Some("\t") {
                    skip.extend(gi..gi + n);
                    tabs_seen.push((range.start, cx + left, cx + cluster.advance() + left, glyph_run.baseline() + y));
                }
                let field = piece.and_then(|t| t.chars().next()).filter(|c| *c == PAGE_NUMBER || *c == PAGE_COUNT);
                if let Some(c) = field {
                    skip.extend(gi..gi + n);
                    fields_seen.push((range.start, c, cx + left, glyph_run.baseline() + y));
                }
                gi += n;
                cx += cluster.advance();
                if piece == Some("\t") || field.is_some() {
                    continue;
                }
                let chars = para_text.get(range).unwrap_or("");
                // The rest of a ligature ("t" of "ft") has no glyph of its
                // own: it belongs to the ligature glyph before it.
                if cluster.is_ligature_continuation() {
                    texts.add_to_last(chars);
                    continue;
                }
                let mut glyphs = cluster.glyphs();
                if let Some(first) = glyphs.next() {
                    texts.push(first.id, chars);
                }
                for other in glyphs {
                    texts.push(other.id, "");
                }
            }
            let font = run.font();
            let Some(font_key) = engine.keys.get(&font.data.id()).cloned() else { continue };
            let Ink { color: (r, g, b), axes, shift, underline, strike, full, sized, lines } = glyph_run.style().brush.clone();
            // Underline and strike-through: the font's own place and
            // thickness for them, under the whole run, measured at the
            // style's full size (small caps keep the same line). The
            // underline stays on the normal baseline under superscript
            // and subscript; the strike goes through the moved letters.
            let metrics = run.font_metrics();
            let per = 1.0 / run.font_size().max(0.01);
            // (Fonts give the line's TOP edge, as OpenType says;
            // own settings come from the Typography list.)
            let thick = |own: Option<f32>, font: f32| own.map_or((font * full * per).max(full * 0.02), |t| (t * full).max(0.0));
            let base = glyph_run.baseline() + y;
            let (x0, x1) = (glyph_run.offset() + left, glyph_run.offset() + glyph_run.advance() + left);
            if underline {
                let size = thick(lines[1], metrics.underline_size);
                let top = base + lines[0].map_or(-metrics.underline_offset * full * per, |o| o * full);
                out.lines.push(([x0, top, x1, top + size], Color { r, g, b }));
            }
            if strike {
                let size = thick(lines[3], metrics.strikethrough_size);
                let top = base + shift - lines[2].map_or(metrics.strikethrough_offset * sized * per, |o| o * sized);
                out.lines.push(([x0, top, x1, top + size], Color { r, g, b }));
            }
            // The settings used: parley's own (weight, slant), then ours.
            let mut variations: Vec<([u8; 4], f32)> = run.synthesis().variation_settings().iter().map(|(t, v)| (t.to_be_bytes(), *v)).collect();
            for (tag, value) in axes {
                match variations.iter_mut().find(|(t, _)| *t == tag) {
                    Some(v) => v.1 = value,
                    None => variations.push((tag, value)),
                }
            }
            let glyphs: Vec<(u32, f32, f32)> = glyph_run
                .positioned_glyphs()
                .enumerate()
                .filter(|(k, _)| !skip.contains(k))
                .map(|(_, g)| (g.id, g.x + left, g.y + y + shift))
                .collect();
            if glyphs.is_empty() {
                continue;
            }
            out.runs.push(GlyphRun {
                font_key,
                font_index: font.index,
                coords: run.normalized_coords().iter().map(|c| c.to_bits()).collect(),
                variations,
                size: run.font_size(),
                color: Color { r, g, b },
                glyphs,
                texts,
            });
        }
    }
    // Leaders across the tabs' gaps.
    for (at, x0, x1, base) in tabs_seen {
        let Some(fit) = fits.iter().find(|f: &&TabFit| f.at == at) else { continue };
        if fit.leader.is_empty() {
            continue;
        }
        let st = story.style_at(para_start + at).cloned().unwrap_or_else(CharStyle::standard);
        out.runs.extend(leader_runs(engine, &st, &fit.leader, x0, x1, base));
    }
    // Page numbers and counts: their letters where their characters are.
    for (at, c, x, base) in fields_seen {
        let st = field_style(engine, story, para_start + at);
        let shown = if c == PAGE_NUMBER { engine.fields.0.clone() } else { engine.fields.1.clone() };
        let laid = field_layout(engine, &st, &shown);
        let top = laid.lines().next().map_or(0.0, |l| l.metrics().baseline);
        let shift = ink(&st, false).shift;
        out.runs.extend(marker_runs(engine, &laid, x, base - top + shift, Some(&shown)));
    }
    // The marker on the first line's baseline, at the left indent.
    if let (Some((marker, at)), Some((_, y))) = (marker, place(0)) {
        let base = |l: &parley::Layout<Ink>| l.lines().next().map_or(0.0, |line| line.metrics().baseline);
        let dy = y + base(layout) - base(marker);
        out.runs.extend(marker_runs(engine, marker, at, dy, None));
    }
}

/// A list marker's glyphs, moved to its place.
fn marker_runs(engine: &Engine, marker: &parley::Layout<Ink>, dx: f32, dy: f32, copied: Option<&str>) -> Vec<GlyphRun> {
    let mut out = Vec::new();
    for line in marker.lines() {
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else { continue };
            let run = glyph_run.run();
            let font = run.font();
            let Some(font_key) = engine.keys.get(&font.data.id()).cloned() else { continue };
            let ink = glyph_run.style().brush.clone();
            let mut variations: Vec<([u8; 4], f32)> = run.synthesis().variation_settings().iter().map(|(t, v)| (t.to_be_bytes(), *v)).collect();
            for (tag, value) in ink.axes {
                match variations.iter_mut().find(|(t, _)| *t == tag) {
                    Some(v) => v.1 = value,
                    None => variations.push((tag, value)),
                }
            }
            // The marker's characters (for copying out of the PDF).
            let glyphs: Vec<(u32, f32, f32)> = glyph_run.positioned_glyphs().map(|g| (g.id, g.x + dx, g.y + dy)).collect();
            let mut texts = GlyphTexts::default();
            for cluster in run.visual_clusters() {
                let mut gs = cluster.glyphs();
                if let Some(first) = gs.next() {
                    let chars = copied.and_then(|t| t.get(cluster.text_range())).unwrap_or("");
                    texts.push(first.id, chars);
                }
                for other in gs {
                    texts.push(other.id, "");
                }
            }
            out.push(GlyphRun {
                font_key,
                font_index: font.index,
                coords: run.normalized_coords().iter().map(|c| c.to_bits()).collect(),
                variations,
                size: run.font_size(),
                color: Color { r: ink.color.0, g: ink.color.1, b: ink.color.2 },
                glyphs,
                texts,
            });
        }
    }
    out
}

/// What a page number's character is laid out as (same length in bytes):
/// a narrow no-break space, widened to the number.
const FIELD_STAND_IN: &str = "\u{202F}";

/// The style a page number or count is drawn in: its character's, without
/// lines (the text's own lines run under it), in a font that is there.
fn field_style(engine: &mut Engine, story: &Story, at: usize) -> CharStyle {
    let mut st = story.style_at(at).cloned().unwrap_or_else(CharStyle::standard);
    st.underline = false;
    st.strike = false;
    if !st.family.contains(',') && engine.fonts.collection.family_id(&st.family).is_none() {
        st.family = BUILTIN_FILE_FAMILY.to_string();
        st.axes.clear();
    }
    st
}

/// A page number's or count's letters laid out on one line.
fn field_layout(engine: &mut Engine, style: &CharStyle, text: &str) -> parley::Layout<Ink> {
    let mut builder = engine.layout.ranged_builder(&mut engine.fonts, text, 1.0, false);
    push_style(&mut builder, style, None);
    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    layout
}

/// A tab as laid out: its byte in the paragraph, the extra width given to
/// its character, and the leader drawn across its gap.
#[derive(Debug, Clone, PartialEq)]
struct TabFit {
    at: usize,
    extra: f32,
    leader: String,
}

/// A paragraph with tabs: laid out, then the tabs widened to their stops
/// and laid out again (a few rounds, since wider tabs can move line breaks).
/// `left`: what to add to a line's positions to count them from the frame's
/// left edge, where stops count from (its column's, by line); `setup` sets indents and alignment and breaks the lines.
fn tabbed(
    engine: &mut Engine,
    story: &Story,
    start: usize,
    text: &str,
    style: &ParagraphStyle,
    left: &dyn Fn(usize) -> f32,
    setup: &dyn Fn(&mut parley::Layout<Ink>),
) -> (parley::Layout<Ink>, Vec<TabFit>) {
    let mut fits: Vec<TabFit> = Vec::new();
    let mut layout = lay_out_paragraph(engine, story, start, text, style.clone(), &fits);
    setup(&mut layout);
    for _ in 0..5 {
        let new = fit_tabs(&layout, text, style, left, &fits);
        let same = new.len() == fits.len() && new.iter().zip(&fits).all(|(a, b)| a.at == b.at && (a.extra - b.extra).abs() < 0.001);
        if same {
            break;
        }
        fits = new;
        layout = lay_out_paragraph(engine, story, start, text, style.clone(), &fits);
        setup(&mut layout);
    }
    (layout, fits)
}

/// The stop a tab starting at `x` (points from the frame's left) jumps to:
/// the first own stop past it, else the next default stop (every 12.7 mm,
/// after the last own stop).
fn next_stop(style: &ParagraphStyle, x: f32) -> TabStop {
    let mut own: Vec<&TabStop> = style.tabs.iter().collect();
    own.sort_by_key(|t| t.at.units());
    if let Some(t) = own.iter().find(|t| t.at.to_pt() as f32 > x + 0.01) {
        return (*t).clone();
    }
    let step = DEFAULT_TAB.to_pt() as f32;
    let last = own.last().map_or(0.0, |t| t.at.to_pt() as f32);
    let mut k = ((x.max(last) + 0.01) / step).floor() + 1.0;
    while k * step <= last {
        k += 1.0;
    }
    TabStop { at: Length::from_pt(f64::from(k * step)), kind: TabKind::Left, leader: String::new() }
}

/// How wide each tab of a laid-out paragraph must be to reach its stop.
fn fit_tabs(layout: &parley::Layout<Ink>, text: &str, style: &ParagraphStyle, left: &dyn Fn(usize) -> f32, old: &[TabFit]) -> Vec<TabFit> {
    let mut out = Vec::new();
    for (number, line) in layout.lines().enumerate() {
        let left = left(number);
        // The line's characters in order: (range, x, advance).
        let mut items: Vec<(std::ops::Range<usize>, f32, f32)> = Vec::new();
        // Tabs are placed as in left-aligned text; a centred or
        // right-aligned line then moves as a whole (so its tabs keep their
        // gaps and the rounds never chase the alignment).
        let m = line.metrics();
        let aligned = m.offset - m.indent;
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(g) = item else { continue };
            let mut x = g.offset() - aligned;
            for c in g.run().visual_clusters() {
                items.push((c.text_range(), x, c.advance()));
                x += c.advance();
            }
        }
        let is_tab = |r: &std::ops::Range<usize>| text.get(r.clone()) == Some("\t");
        let mut shift = 0.0;
        for (k, (r, x, adv)) in items.iter().enumerate() {
            if !is_tab(r) {
                continue;
            }
            let extra_before = old.iter().find(|f| f.at == r.start).map_or(0.0, |f| f.extra);
            let natural = adv - extra_before;
            let x0 = x + shift;
            let segment: Vec<_> = items[k + 1..].iter().take_while(|(r, _, _)| !is_tab(r)).collect();
            let seg_w: f32 = segment.iter().map(|s| s.2).sum();
            let stop = next_stop(style, x0 + left);
            let at = stop.at.to_pt() as f32 - left;
            let end = match stop.kind {
                TabKind::Left => at,
                TabKind::Right => at - seg_w,
                TabKind::Center => at - seg_w / 2.0,
                TabKind::Decimal(mark) => {
                    // Up to the decimal mark (the whole text when it has none).
                    let mut w = 0.0;
                    let mut found = false;
                    for s in &segment {
                        if text.get(s.0.clone()).is_some_and(|t| t.contains(mark)) {
                            found = true;
                            break;
                        }
                        w += s.2;
                    }
                    at - if found { w } else { seg_w }
                }
            };
            let width = (end - x0).max(0.0);
            shift += width - adv;
            out.push(TabFit { at: r.start, extra: width - natural, leader: stop.leader });
        }
    }
    out
}

/// A leader: its characters repeated across a tab's gap (x0..x1, points
/// from the frame's left), on a grid from the frame's left so leaders on
/// different lines line up.
fn leader_runs(engine: &mut Engine, style: &CharStyle, leader: &str, x0: f32, x1: f32, baseline: f32) -> Vec<GlyphRun> {
    let mut st = style.clone();
    st.underline = false;
    st.strike = false;
    st.position = TextPosition::Normal;
    if engine.fonts.collection.family_id(&st.family).is_none() {
        st.family = BUILTIN_FILE_FAMILY.to_string();
    }
    let mut builder = engine.layout.ranged_builder(&mut engine.fonts, leader, 1.0, false);
    push_style(&mut builder, &st, None);
    let mut layout = builder.build(leader);
    layout.break_all_lines(None);
    let unit = layout.width();
    if unit < 0.1 {
        return Vec::new();
    }
    let pad = st.size.to_pt() as f32 * 0.15;
    let base = layout.lines().next().map_or(0.0, |l| l.metrics().baseline);
    let first = ((x0 + pad) / unit).ceil() as i64;
    let last = ((x1 - pad) / unit).floor() as i64 - 1;
    if last < first || last - first > 20_000 {
        return Vec::new();
    }
    let mut out = marker_runs(engine, &layout, 0.0, baseline - base, None);
    for run in &mut out {
        let (glyphs, texts) = (run.glyphs.clone(), run.texts.clone());
        run.glyphs.clear();
        run.texts = GlyphTexts::default();
        for k in first..=last {
            let dx = k as f32 * unit;
            run.glyphs.extend(glyphs.iter().map(|g| (g.0, g.1 + dx, g.2)));
            for (glyph, chars) in texts.iter() {
                run.texts.push(glyph, chars);
            }
        }
    }
    out
}

/// One paragraph as a parley layout (lines not broken yet).
fn lay_out_paragraph(
    engine: &mut Engine,
    story: &Story,
    start: usize,
    text: &str,
    style: ParagraphStyle,
    tabs: &[TabFit],
) -> parley::Layout<Ink> {
    // An empty paragraph still needs a line: lay out a space. The text is
    // laid out in the case its style asks for (same length as typed).
    let cased = shown_case(story, start, text);
    let shown = if text.is_empty() { " " } else { cased.as_str() };
    // Fonts not on this computer and not in the document: Source Sans 3
    // stands in (the text keeps its own font's name; it comes back when the
    // font is there).
    let mut stand_in: HashMap<String, String> = HashMap::new();
    for run in &story.runs {
        if !stand_in.contains_key(&run.style.family) {
            let there = run.style.family.contains(',') || engine.fonts.collection.family_id(&run.style.family).is_some();
            let used = if there { run.style.family.clone() } else { BUILTIN_FILE_FAMILY.to_string() };
            stand_in.insert(run.style.family.clone(), used);
        }
    }
    let resolve = |style: &CharStyle| -> CharStyle {
        match stand_in.get(&style.family) {
            Some(f) if *f != style.family => CharStyle { family: f.clone(), ..style.clone() },
            _ => style.clone(),
        }
    };
    // Small caps, superscript and subscript: the font's own shapes where it
    // has them (OpenType smcp + c2sc, sups, subs), else made from capitals
    // or smaller letters (owner, 26 Nov: A).
    let mut shown_text = shown.to_string();
    // The font options per piece of text (one list each: parley takes the
    // last list given for a range, so they are merged here).
    let mut features: Vec<(std::ops::Range<usize>, Vec<String>)> = Vec::new();
    let mut add_feature = |r: std::ops::Range<usize>, css: String| match features.iter_mut().find(|(x, _)| *x == r) {
        Some((_, list)) => list.push(css),
        None => features.push((r, vec![css])),
    };
    let mut real_position: Vec<(std::ops::Range<usize>, CharStyle)> = Vec::new();
    let mut shrink: Vec<(std::ops::Range<usize>, f32)> = Vec::new();
    if !text.is_empty() {
        let end = start + text.len();
        let mut at = 0;
        for run in &story.runs {
            let (a, b) = (at, at + run.len);
            at = b;
            let (from, to) = (a.max(start) - start, b.min(end).saturating_sub(start));
            if a.max(start) >= b.min(end) {
                continue;
            }
            // The user's font options, and the font's capital forms of
            // punctuation for text shown in capitals (UPPER, or typed so).
            let piece = &text[from..to];
            for (tag, value) in &run.style.features {
                if tag.len() == 4 {
                    add_feature(from..to, format!("\"{tag}\" {value}"));
                }
            }
            let capitals = run.style.case == TextCase::Upper
                || (run.style.case == TextCase::AsTyped && piece.chars().any(char::is_uppercase) && !piece.chars().any(char::is_lowercase));
            if capitals && !run.style.features.iter().any(|(t, _)| t == "case") {
                add_feature(from..to, "\"case\" 1".into());
            }
            let small_caps = run.style.case == TextCase::SmallCaps;
            if !small_caps && run.style.position == TextPosition::Normal {
                continue;
            }
            let style = resolve(&run.style);
            let face = face_of(engine, &style);
            let has = |engine: &mut Engine, tag: &[u8; 4], c: char| -> bool {
                let Some((blob, index)) = &face else { return false };
                let set = engine
                    .features
                    .entry((blob.id(), *index, *tag))
                    .or_insert_with(|| Arc::new(fonts::feature_glyphs(blob.data(), *index, tag)))
                    .clone();
                let g = fonts::glyph_for(blob.data(), *index, c);
                g != 0 && set.contains(&g)
            };
            let piece = &text[from..to];
            // Superscript / subscript: real shapes only when the font has
            // them for every character of the piece (one consistent look).
            let mut real_pos = false;
            if run.style.position != TextPosition::Normal {
                let tag = if run.style.position == TextPosition::Superscript { b"sups" } else { b"subs" };
                real_pos = piece.chars().filter(|c| !c.is_whitespace()).all(|c| has(engine, tag, c)) && piece.chars().any(|c| !c.is_whitespace());
                if real_pos {
                    add_feature(from..to, if tag == b"sups" { "\"sups\" 1".into() } else { "\"subs\" 1".into() });
                    real_position.push((from..to, style.clone()));
                }
            }
            if small_caps {
                let full = run.style.size.to_pt() as f32 * if run.style.position == TextPosition::Normal || real_pos { 1.0 } else { POSITION_SIZE };
                let mut any_real = false;
                for (i, c) in piece.char_indices() {
                    if c.is_whitespace() {
                        continue;
                    }
                    let real = if c.is_lowercase() { has(engine, b"smcp", c) } else { has(engine, b"c2sc", c) || has(engine, b"smcp", c) };
                    let r = from + i..from + i + c.len_utf8();
                    if real {
                        // The typed letter goes to the font as it is; the
                        // feature gives it its small capital.
                        shown_text.replace_range(r, &c.to_string());
                        any_real = true;
                    } else {
                        // Made up: a capital (or digit, sign) at 70%.
                        shrink.push((r, full * SMALL_CAPS_SIZE));
                    }
                }
                if any_real {
                    add_feature(from..to, "\"smcp\" 1, \"c2sc\" 1".into());
                }
            }
        }
    }
    // Page numbers and counts: an invisible character of the same length
    // (a narrow no-break space: no line break inside "Page 12"; an
    // invisible joiner would be dropped by the shaping) made as wide as the
    // number; the number's letters are drawn there afterwards.
    let mut field_widths: Vec<(std::ops::Range<usize>, f32)> = Vec::new();
    if has_fields(text) {
        for (i, c) in text.char_indices() {
            if c != PAGE_NUMBER && c != PAGE_COUNT {
                continue;
            }
            let r = i..i + c.len_utf8();
            shown_text.replace_range(r.clone(), FIELD_STAND_IN);
            let st = field_style(engine, story, start + i);
            let shown = if c == PAGE_NUMBER { engine.fields.0.clone() } else { engine.fields.1.clone() };
            let width = field_layout(engine, &st, &shown).width();
            let own = field_layout(engine, &resolve(&story.style_at(start + i).cloned().unwrap_or_else(CharStyle::standard)), FIELD_STAND_IN).width();
            field_widths.push((r, width - own));
        }
    }
    let shown = shown_text.as_str();
    let mut builder = engine.layout.ranged_builder(&mut engine.fonts, shown, 1.0, false);
    let base = story.style_at(start.saturating_sub(usize::from(text.is_empty() && start > 0))).cloned().unwrap_or_else(CharStyle::standard);
    push_style(&mut builder, &resolve(&base), None);
    match style.spacing {
        LineSpacing::Percent(p) => builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(p as f32 / 1000.0))),
        LineSpacing::Exact(l) => builder.push_default(StyleProperty::LineHeight(LineHeight::Absolute(l.to_pt() as f32))),
    }
    if !text.is_empty() {
        let end = start + text.len();
        let mut at = 0;
        for run in &story.runs {
            let (a, b) = (at, at + run.len);
            at = b;
            let (from, to) = (a.max(start), b.min(end));
            if from < to {
                push_style(&mut builder, &resolve(&run.style), Some((from - start)..(to - start)));
            }
        }
        // Real superscript / subscript shapes: full size, on the baseline
        // (the font draws them raised or lowered).
        for (r, st) in real_position {
            builder.push(StyleProperty::FontSize(st.size.to_pt() as f32), r.clone());
            builder.push(StyleProperty::Brush(ink(&st, true)), r.clone());
            builder.push(StyleProperty::LetterSpacing(st.size.to_pt() as f32 * st.tracking as f32 / 1000.0), r);
        }
        for (r, size) in shrink {
            builder.push(StyleProperty::FontSize(size), r);
        }
        for (r, list) in features {
            let css = list.join(", ");
            builder.push(StyleProperty::FontFeatures(parley::style::FontFeatures::Source(std::borrow::Cow::Owned(css))), r);
        }
    }
    for (r, width) in field_widths {
        builder.push(StyleProperty::LetterSpacing(width), r);
    }
    // Tabs: each tab character is widened to reach its stop.
    for t in tabs {
        builder.push(StyleProperty::LetterSpacing(t.extra), t.at..t.at + 1);
    }
    builder.build(shown)
}

/// Axis tags as the 4 bytes fonts use.
fn axis_tags(axes: &[(String, f32)]) -> Vec<([u8; 4], f32)> {
    axes.iter()
        .filter_map(|(t, v)| <[u8; 4]>::try_from(t.as_bytes()).ok().map(|b| (b, *v)))
        .collect()
}

/// The brush of a style (`real_position`: the font's own superscript or
/// subscript shapes, so no made-up raising).
fn ink(style: &CharStyle, real_position: bool) -> Ink {
    let full = style.size.to_pt() as f32;
    let made_up = !real_position && style.position != TextPosition::Normal;
    Ink {
        color: (style.color.r, style.color.g, style.color.b),
        axes: axis_tags(&style.axes),
        shift: match (made_up, style.position) {
            (true, TextPosition::Superscript) => -SUPER_RAISE * full,
            (true, TextPosition::Subscript) => SUB_LOWER * full,
            _ => 0.0,
        },
        underline: style.underline,
        strike: style.strike,
        full,
        sized: if made_up { full * POSITION_SIZE } else { full },
        lines: [style.underline_offset, style.underline_thickness, style.strike_offset, style.strike_thickness].map(|v| v.map(|v| v as f32 / 1000.0)),
    }
}

/// The font's own underline and strikethrough of a style, in 1/1000 of
/// the size: [underline offset (down), thickness, strike height (up),
/// thickness] (HarfBuzz's fallback when the font has none).
pub fn auto_lines(doc: &Document, style: &CharStyle) -> [i32; 4] {
    use skrifa::instance::{LocationRef, Size};
    let fallback = [56, 56, 250, 56];
    ENGINE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let engine = slot.get_or_insert_with(Engine::new);
        for (k, bytes) in &doc.font_data {
            engine.register(k, bytes.clone());
        }
        let mut style = style.clone();
        if engine.fonts.collection.family_id(&style.family).is_none() {
            style.family = BUILTIN_FILE_FAMILY.to_string();
        }
        let Some((blob, index)) = face_of(engine, &style) else { return fallback };
        let Ok(font) = skrifa::FontRef::from_index(blob.data(), index) else { return fallback };
        let m = skrifa::metrics::Metrics::new(&font, Size::new(1000.0), LocationRef::default());
        let r = |v: f32| v.round() as i32;
        let (uo, ut) = m.underline.map_or((fallback[0], fallback[1]), |d| (r(-d.offset), r(d.thickness)));
        let (so, st) = m.strikeout.map_or((fallback[2], fallback[3]), |d| (r(d.offset), r(d.thickness)));
        [uo, ut, so, st]
    })
}

/// The font options (OpenType features) of the face a style uses, with
/// the font's own names where it gives them.
pub fn style_features(doc: &Document, style: &CharStyle) -> Vec<(String, Option<String>)> {
    ENGINE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let engine = slot.get_or_insert_with(Engine::new);
        for (k, bytes) in &doc.font_data {
            engine.register(k, bytes.clone());
        }
        let mut style = style.clone();
        if engine.fonts.collection.family_id(&style.family).is_none() {
            style.family = BUILTIN_FILE_FAMILY.to_string();
        }
        face_of(engine, &style).map_or(Vec::new(), |(blob, index)| fonts::feature_list(blob.data(), index))
    })
}

/// The face parley picks for a style (family, weight, slant).
fn face_of(engine: &mut Engine, style: &CharStyle) -> Option<(Blob<u8>, u32)> {
    use parley::fontique::{Attributes, FontStyle as Slant, FontWeight as Weight, FontWidth, QueryFamily, QueryStatus};
    let mut found = None;
    let mut q = engine.fonts.collection.query(&mut engine.fonts.source_cache);
    q.set_families([QueryFamily::Named(&style.family)]);
    q.set_attributes(Attributes::new(FontWidth::NORMAL, if style.italic { Slant::Italic } else { Slant::Normal }, Weight::new(style.weight as f32)));
    q.matches_with(|f| {
        found = Some((f.blob.clone(), f.index));
        QueryStatus::Stop
    });
    found
}

fn push_style(builder: &mut parley::RangedBuilder<'_, Ink>, style: &CharStyle, range: Option<std::ops::Range<usize>>) {
    let full = style.size.to_pt() as f32;
    let size = if style.position == TextPosition::Normal { full } else { full * POSITION_SIZE };
    let properties = [
        // A list ("A", "B": the interface's font, then the built-in one for
        // characters it lacks) or one family (documents).
        if style.family.contains(',') {
            StyleProperty::FontFamily(FontFamily::Source(std::borrow::Cow::Owned(style.family.clone())))
        } else {
            StyleProperty::FontFamily(FontFamily::named(&style.family))
        },
        StyleProperty::FontSize(size),
        StyleProperty::FontWeight(FontWeight::new(style.weight as f32)),
        StyleProperty::FontStyle(if style.italic { FontStyle::Italic } else { FontStyle::Normal }),
        StyleProperty::Brush(ink(style, false)),
        StyleProperty::LetterSpacing(size * style.tracking as f32 / 1000.0),
    ];
    for p in properties {
        match &range {
            Some(r) => builder.push(p, r.clone()),
            None => builder.push_default(p),
        }
    }
    // A variable font's other axes, as CSS-style settings ("wdth" 75).
    if !style.axes.is_empty() {
        let css: Vec<String> = style.axes.iter().filter(|(t, _)| t.len() == 4).map(|(t, v)| format!("\"{t}\" {v}")).collect();
        let p = StyleProperty::FontVariations(parley::style::FontVariations::Source(std::borrow::Cow::Owned(css.join(", "))));
        match &range {
            Some(r) => builder.push(p, r.clone()),
            None => builder.push_default(p),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_is_shown_without_changing_the_typed_letters() {
        let mut story = Story::plain("straße and the ﬁsh", CharStyle { case: TextCase::Upper, ..CharStyle::standard() }, ParagraphStyle::standard());
        let shown = shown_case(&story, 0, &story.text.clone());
        assert_eq!(shown.len(), story.text.len(), "same length: positions stay");
        assert!(shown.starts_with("STRAßE AND"), "{shown}");
        story.runs[0].style.case = TextCase::Title;
        assert_eq!(shown_case(&story, 0, &story.text.clone()), "Straße And The ﬁsh");
        assert_eq!(story.text, "straße and the ﬁsh", "typed letters kept");
    }

    #[test]
    fn vertical_trim_and_font_options() {
        let doc = Document::new();
        let glyphs = |l: &TextLayout| l.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| g.0)).collect::<Vec<_>>();
        // Trim: the box runs from the capitals to the baseline.
        let mut f = frame("Hello", TextSizing::AutoWidth, 50.0);
        let plain = layout(&doc, &f);
        f.trim = VerticalTrim::CapToBaseline;
        let l = layout(&doc, &f);
        let baseline = l.runs[0].glyphs[0].2;
        assert!((l.height - baseline).abs() < 0.01, "{} {}", l.height, baseline);
        assert!(l.height < plain.height * 0.75 && l.height > 12.0 * 0.6, "{}", l.height);
        // Source Sans 3 Regular's capitals reach 656.32/1000 (it states 660).
        assert!((l.height - 12.0 * 0.65632).abs() < 0.001, "{}", l.height);
        // Old-style numbers: other glyphs for the same digits.
        let mut f = frame("2026", TextSizing::AutoWidth, 50.0);
        let lining = glyphs(&layout(&doc, &f));
        f.story.runs[0].style.features = vec![("onum".into(), 1)];
        assert_ne!(glyphs(&layout(&doc, &f)), lining);
        // Text in capitals gets the font's capital punctuation by itself.
        let brackets = |t: &str| {
            let g = glyphs(&layout(&doc, &frame(t, TextSizing::AutoWidth, 50.0)));
            (g[0], g[g.len() - 1])
        };
        // (Source Sans 3's parentheses suit capitals already; its ¿ ¡ @ change.)
        assert_ne!(brackets("¿HOLA?").0, brackets("¿hola?").0);
        assert_eq!(brackets("¿Hola?").0, brackets("¿hola?").0, "mixed text keeps the normal forms");
    }

    #[test]
    fn list_markers_and_numbers() {
        assert_eq!(list_marker(ListStyle::Number(Numbering::LowerAlpha), 28), "ab.");
        assert_eq!(list_marker(ListStyle::Number(Numbering::UpperRoman), 1994), "MCMXCIV.");
        assert_eq!(list_marker(ListStyle::Number(Numbering::DecimalParen), 3), "3)");
        let num = ParagraphStyle { list: ListStyle::Number(Numbering::Decimal), ..ParagraphStyle::standard() };
        let plain = ParagraphStyle::standard();
        let restart = ParagraphStyle { list_start: Some(7), ..num.clone() };
        assert_eq!(list_numbers(&[num.clone(), num.clone(), plain, num.clone(), restart.clone(), num.clone()]), vec![1, 2, 0, 1, 7, 8]);
        // Enter in a list item: the new item is in the list, without the restart.
        let story = Story::plain("One", CharStyle::standard(), restart);
        let next = story.replace(3..3, "\n", &CharStyle::standard());
        assert_eq!(next.paragraphs[1], num);
    }

    #[test]
    fn list_items_hang_beside_their_marker() {
        let doc = Document::new();
        let mut f = frame("Apples", TextSizing::AutoWidth, 50.0);
        let plain = layout(&doc, &f);
        f.story.paragraphs[0].list = ListStyle::Bullet(Bullet::Disc);
        let l = layout(&doc, &f);
        // A marker glyph at x 0, the text 1.5 em (18 pt) in, on the same baseline.
        assert_eq!(l.runs.iter().map(|r| r.glyphs.len()).sum::<usize>(), plain.runs.iter().map(|r| r.glyphs.len()).sum::<usize>() + 1);
        let text_run = l.runs.iter().find(|r| r.glyphs.len() > 1).unwrap();
        let marker = l.runs.iter().find(|r| r.glyphs.len() == 1).unwrap();
        assert!(marker.glyphs[0].1.abs() < 0.01);
        assert!((text_run.glyphs[0].1 - 18.0).abs() < 0.01, "{:?}", text_run.glyphs[0]);
        assert!((text_run.glyphs[0].2 - marker.glyphs[0].2).abs() < 0.01);
        assert!((l.width - plain.width - 18.0).abs() < 0.01);
    }

    #[test]
    fn paragraph_spacing_and_indents() {
        let doc = Document::new();
        let lines_x = |l: &TextLayout| {
            let mut ys: Vec<(f32, f32)> = Vec::new();
            for r in &l.runs {
                for g in &r.glyphs {
                    if !ys.iter().any(|(y, _)| (y - g.2).abs() < 0.1) {
                        ys.push((g.2, g.1));
                    }
                }
            }
            ys
        };
        // Spacing: none above the first paragraph or below the last.
        let mut f = frame("One\nTwo", TextSizing::AutoWidth, 50.0);
        let plain = layout(&doc, &f);
        for p in &mut f.story.paragraphs {
            p.space_before = Length::from_pt(6.0);
            p.space_after = Length::from_pt(4.0);
        }
        let spaced = layout(&doc, &f);
        assert!((spaced.height - plain.height - 10.0).abs() < 0.01, "{} {}", spaced.height, plain.height);
        assert_eq!(lines_x(&spaced)[0].0, lines_x(&plain)[0].0, "the first paragraph stays at the top");
        // Indents: left 10 pt, first line +5 pt; auto width grows with them.
        let mut f = frame("Hello", TextSizing::AutoWidth, 50.0);
        let plain = layout(&doc, &f);
        f.story.paragraphs[0].indent_left = Length::from_pt(10.0);
        f.story.paragraphs[0].indent_first = Length::from_pt(5.0);
        f.story.paragraphs[0].indent_right = Length::from_pt(3.0);
        let l = edit_layout(&doc, &f);
        assert!((lines_x(&l)[0].1 - 15.0).abs() < 0.01, "{:?}", lines_x(&l));
        // The typing cursor and clicks follow the indents.
        assert!((l.caret_line(Caret::at(0)).unwrap().0 - 15.0).abs() < 0.01);
        assert_eq!(l.caret_at(15.5, 5.0).index, 0);
        assert!((l.width - plain.width - 18.0).abs() < 0.01, "{} {}", l.width, plain.width);
        // A hanging first line: it starts 5 pt left of the others.
        let mut f = frame("word word word word word word word word", TextSizing::Fixed, 30.0);
        f.story.paragraphs[0].indent_left = Length::from_pt(10.0);
        f.story.paragraphs[0].indent_first = Length::from_pt(-5.0);
        let xs = lines_x(&layout(&doc, &f));
        assert!(xs.len() > 1);
        assert!((xs[0].1 - 5.0).abs() < 0.01 && (xs[1].1 - 10.0).abs() < 0.01, "{xs:?}");
    }

    #[test]
    fn underlines_follow_the_font_or_their_own_settings() {
        let doc = Document::new();
        let mut f = frame("Hello", TextSizing::AutoWidth, 50.0);
        f.story.runs[0].style.underline = true;
        let base = layout(&doc, &f).runs[0].glyphs[0].2;
        let auto = auto_lines(&doc, &f.story.runs[0].style);
        let line = layout(&doc, &f).lines[0].0;
        // The font's own: its top edge at the font's offset below the baseline.
        assert!((line[1] - (base + auto[0] as f32 * 0.012)).abs() < 0.01, "{line:?} {auto:?}");
        assert!((line[3] - line[1] - auto[1] as f32 * 0.012).abs() < 0.01);
        // Own settings: 20% down, 10% thick (12 pt: 2.4 pt and 1.2 pt).
        f.story.runs[0].style.underline_offset = Some(200);
        f.story.runs[0].style.underline_thickness = Some(100);
        let line = layout(&doc, &f).lines[0].0;
        assert!((line[1] - (base + 2.4)).abs() < 0.001 && (line[3] - line[1] - 1.2).abs() < 0.001, "{line:?}");
    }

    #[test]
    fn the_fonts_own_small_caps_and_superscripts_are_used() {
        let doc = Document::new();
        let mut f = frame("Hello", TextSizing::AutoWidth, 50.0);
        let plain: Vec<u32> = layout(&doc, &f).runs.iter().flat_map(|r| r.glyphs.iter().map(|g| g.0)).collect();
        f.story.runs[0].style.case = TextCase::SmallCaps;
        let l = layout(&doc, &f);
        // Source Sans 3 has small capitals (smcp, c2sc): full size, other glyphs.
        assert!(l.runs.iter().all(|r| r.size == 12.0), "real small caps are not shrunk");
        let caps: Vec<u32> = l.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| g.0)).collect();
        assert_eq!(caps.len(), plain.len());
        assert!(caps.iter().zip(&plain).all(|(a, b)| a != b), "every letter is a small capital glyph");
        // It has superscript figures (sups): "2" at full size on the baseline.
        let mut f = frame("m2", TextSizing::AutoWidth, 50.0);
        let base = layout(&doc, &f).runs[0].glyphs[0].2;
        f.story.runs = vec![Run { len: 1, style: CharStyle::standard() }, Run { len: 1, style: CharStyle { position: TextPosition::Superscript, ..CharStyle::standard() } }];
        let l = layout(&doc, &f);
        let two = l.runs.iter().flat_map(|r| r.glyphs.iter().map(move |g| (r.size, g.2))).nth(1).unwrap();
        assert_eq!(two, (12.0, base), "the font's own superscript two");
    }

    #[test]
    fn underline_strike_and_superscript_are_laid_out() {
        let doc = Document::new();
        let mut f = frame("Hello", TextSizing::AutoWidth, 50.0);
        let plain = layout(&doc, &f).runs[0].glyphs[0];
        f.story.runs[0].style = CharStyle { underline: true, strike: true, position: TextPosition::Superscript, ..CharStyle::standard() };
        let l = layout(&doc, &f);
        assert_eq!(l.lines.len(), 2, "an underline and a strike-through");
        assert!(l.lines[0].0[1] > l.lines[1].0[1], "the underline is below the strike-through");
        // Source Sans 3 has superscript letters of its own: other glyphs
        // (else the letters would be made smaller and raised).
        let g = l.runs[0].glyphs[0];
        assert!(g.0 != plain.0 || (g.2 < plain.2 && l.runs[0].size < 12.0), "superscript");
    }

    #[test]
    fn tabs_jump_to_their_stops() {
        let doc = Document::new();
        let xs = |l: &TextLayout| l.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| g.1)).collect::<Vec<_>>();
        // Default stops every 12.7 mm = 36 pt; the tab itself draws nothing.
        let f = frame("a\tb\tc", TextSizing::Fixed, 150.0);
        let l = layout(&doc, &f);
        let x = xs(&l);
        assert_eq!(x.len(), 3, "no glyph for the tabs");
        assert!((x[1] - 36.0).abs() < 0.01 && (x[2] - 72.0).abs() < 0.01, "{x:?}");
        // Own stops: right, centre and decimal.
        let mut f = frame("x\t12\t1.5\tab", TextSizing::Fixed, 150.0);
        f.story.paragraphs[0].tabs = vec![
            TabStop { at: Length::from_pt(100.0), kind: TabKind::Right, leader: ". ".into() },
            TabStop { at: Length::from_pt(200.0), kind: TabKind::Decimal('.'), leader: String::new() },
            TabStop { at: Length::from_pt(300.0), kind: TabKind::Center, leader: String::new() },
        ];
        let l = layout(&doc, &f);
        let main: Vec<_> = l.runs.iter().filter(|r| r.texts.iter().any(|t| !t.1.is_empty())).flat_map(|r| r.glyphs.iter().map(|g| g.1)).collect();
        // x, 1 2 (ends at 100 pt), 1 . 5 (the dot at 200 pt), a b (centred on 300 pt).
        assert_eq!(main.len(), 8, "{main:?}");
        assert!(main[1] < 100.0 && main[2] > 90.0 && main[2] < 100.0, "{main:?}");
        assert!((main[4] - 200.0).abs() < 0.01, "{main:?}");
        assert!(main[6] < 300.0 && main[7] > 297.0 && main[7] < 300.0, "{main:?}");
        // The leader: dots between "x" and "12".
        let dots: Vec<_> = l.runs.iter().filter(|r| r.texts.iter().all(|t| t.1.is_empty())).flat_map(|r| r.glyphs.iter().map(|g| g.1)).collect();
        assert!(dots.len() > 10 && dots.iter().all(|x| *x > 6.0 && *x < 88.0), "{dots:?}");
        // Centred and right-aligned lines keep the tab's gap and move as a whole.
        for align in [TextAlign::Center, TextAlign::Right] {
            let mut f = frame("a\tb", TextSizing::Fixed, 150.0);
            f.story.paragraphs[0].align = align;
            let x = xs(&layout(&doc, &f));
            assert!((x[1] - x[0] - 36.0).abs() < 0.01, "{align:?}: {x:?}");
        }
        // A left indent: the tab still goes to the stop counted from the frame's edge.
        let mut f = frame("ab\tc", TextSizing::Fixed, 150.0);
        f.story.paragraphs[0].indent_left = Length::from_pt(20.0);
        let x = xs(&layout(&doc, &f));
        assert!((x[0] - 20.0).abs() < 0.01 && (x[2] - 36.0).abs() < 0.01, "{x:?}");
    }

    #[test]
    fn a_page_number_shows_each_pages_own_number_and_keeps_its_place_in_the_text() {
        let mut doc = Document::sample_pages(12);
        let plain = edit_layout(&doc, &frame("Page 12 of 12", TextSizing::AutoWidth, 0.0));
        let f = frame(&format!("Page {PAGE_NUMBER} of {PAGE_COUNT}"), TextSizing::AutoWidth, 0.0);
        let last = doc.pages[11].id;
        let numbered = on_page(&doc, Some(last), || edit_layout(&doc, &f));
        assert!((numbered.width - plain.width).abs() < 0.5, "{} vs {}", numbered.width, plain.width);
        let copied: String = numbered.runs.iter().flat_map(|r| r.texts.iter().map(|t| t.1)).collect();
        for part in ["Page", "12", "of"] {
            assert!(copied.contains(part), "{copied}");
        }
        let glyphs = |l: &TextLayout| l.runs.iter().map(|r| r.glyphs.len()).sum::<usize>();
        assert_eq!(glyphs(&numbered), glyphs(&plain));
        // On a master (no page): "#".
        let master = layout(&doc, &f);
        assert!(master.width < numbered.width);
        // The first page: "1", narrower than "12".
        let first = on_page(&doc, Some(doc.pages[0].id), || layout(&doc, &f));
        assert!(first.width < numbered.width);
        // The cursor steps over the number as one character.
        let after = "Page ".len() + PAGE_NUMBER.len_utf8();
        let (x, _, _) = numbered.caret_line(Caret::at(after)).expect("a cursor");
        let (x5, _, _) = plain.caret_line(Caret::at("Page 12".len())).expect("a cursor");
        assert!((x - x5).abs() < 0.5, "{x} vs {x5}");
        doc.pages.truncate(3);
        assert_eq!(fields_written(&doc, &f.story.text), "Page # of 3");
    }

    fn frame(text: &str, sizing: TextSizing, width_mm: f64) -> TextFrame {
        TextFrame { flow: Default::default(), turn: Default::default(),
            x: Length::from_mm(10.0),
            y: Length::from_mm(10.0),
            width: Length::from_mm(width_mm),
            height: Length::from_mm(10.0),
            sizing,
            valign: crate::text::VerticalAlign::Top, trim: Default::default(),
            story: Story::plain(text, CharStyle::standard(), ParagraphStyle::standard()),
        }
    }

    #[test]
    fn stories_check_their_runs() {
        let s = Story::plain("Hello\nworld", CharStyle::standard(), ParagraphStyle::standard());
        assert!(s.is_valid());
        assert_eq!(s.paragraphs.len(), 2);
        let mut bad = s.clone();
        bad.runs[0].len = 3;
        assert!(!bad.is_valid());
    }

    #[test]
    fn text_is_laid_out_with_the_built_in_font() {
        let doc = Document::new();
        let l = layout(&doc, &frame("Hello", TextSizing::AutoWidth, 0.0));
        assert_eq!(l.runs.len(), 1);
        let run = &l.runs[0];
        assert_eq!(run.glyphs.len(), 5);
        assert_eq!(run.size, 12.0);
        // 120% of 12 pt.
        assert!((l.height - 14.4).abs() < 0.01, "{}", l.height);
        assert!(l.width > 20.0 && l.width < 35.0, "{}", l.width);
        // Glyphs go left to right on one baseline.
        assert!(run.glyphs.windows(2).all(|w| w[1].1 > w[0].1 && w[1].2 == w[0].2));
    }

    #[test]
    fn lines_wrap_at_the_frame_width_and_paragraphs_stack() {
        let doc = Document::new();
        let text = "One two three four five six seven eight nine ten";
        let narrow = layout(&doc, &frame(text, TextSizing::AutoHeight, 30.0));
        assert!(narrow.height > 14.4 * 2.0, "wrapped: {}", narrow.height);
        let two = layout(&doc, &frame("A\nB", TextSizing::AutoWidth, 0.0));
        assert!((two.height - 28.8).abs() < 0.01);
        let ys: Vec<f32> = two.runs.iter().map(|r| r.glyphs[0].2).collect();
        assert!((ys[1] - ys[0] - 14.4).abs() < 0.01, "{ys:?}");
    }

    #[test]
    fn centered_text_sits_in_the_middle() {
        let doc = Document::new();
        let mut f = frame("Hi", TextSizing::Fixed, 100.0);
        f.story.paragraphs[0].align = TextAlign::Center;
        let l = layout(&doc, &f);
        let first_x = l.runs[0].glyphs[0].1;
        let middle = Length::from_mm(100.0).to_pt() as f32 / 2.0;
        assert!(first_x > middle - 20.0 && first_x < middle, "{first_x}");
    }

    #[test]
    fn the_sample_poster_is_valid_and_sized() {
        let doc = sample_document();
        let mut texts = 0;
        for o in &doc.pages[0].objects {
            if let crate::model::ObjectKind::Text(t) = &o.kind {
                assert!(t.story.is_valid());
                assert!(t.height > Length::from_mm(1.0));
                texts += 1;
            }
        }
        assert_eq!(texts, 5);
    }

    #[test]
    fn auto_width_never_breaks_a_line() {
        let doc = sample_document();
        let crate::model::ObjectKind::Text(t) = &doc.pages[0].objects[1].kind else { panic!() };
        assert_eq!(t.sizing, TextSizing::AutoWidth);
        let l = layout(&doc, t);
        // "Poster headline" at 48 pt on one line: one line high (120%).
        assert!((l.height - 57.6).abs() < 0.01, "{}", l.height);
    }

    fn styled(size: f64) -> CharStyle {
        CharStyle { size: Length::from_pt(size), ..CharStyle::standard() }
    }

    #[test]
    fn replacing_text_keeps_styles_and_paragraphs() {
        let a = styled(10.0);
        let b = styled(20.0);
        let story = Story::from_pieces(&[("Hello ", a.clone()), ("world", b.clone())], ParagraphStyle::standard());
        // Typing inside the second style.
        let typed = story.replace(8..8, "XY", &b);
        assert_eq!(typed.text, "Hello woXYrld");
        assert!(typed.is_valid());
        assert_eq!(typed.runs.len(), 2, "joined with its neighbour");
        // Enter: a new paragraph with the same paragraph style.
        let centered = Story { paragraphs: vec![ParagraphStyle { align: TextAlign::Center, ..ParagraphStyle::standard() }], ..story.clone() };
        let split = centered.replace(5..6, "\n", &a);
        assert_eq!(split.text, "Hello\nworld");
        assert_eq!(split.paragraphs.len(), 2);
        assert_eq!(split.paragraphs[1].align, TextAlign::Center);
        assert!(split.is_valid());
        // Deleting the break joins them again, keeping the first one's style.
        let left = Story { paragraphs: vec![ParagraphStyle::standard(), split.paragraphs[1].clone()], ..split.clone() };
        let joined = left.replace(5..6, "", &a);
        assert_eq!(joined.text, "Helloworld");
        assert_eq!(joined.paragraphs, vec![ParagraphStyle::standard()]);
        // Everything deleted: the style stays for the next typing.
        let empty = story.replace(0..story.text.len(), "", &a);
        assert!(empty.is_valid());
        assert_eq!(empty.style_at(0), Some(&a));
    }

    #[test]
    fn slices_paste_back_with_their_styles() {
        let a = styled(10.0);
        let b = styled(20.0);
        let story = Story::from_pieces(&[("one\ntwo ", a.clone()), ("three", b.clone())], ParagraphStyle::standard());
        let piece = story.slice(2..11);
        assert_eq!(piece.text, "e\ntwo thr");
        assert!(piece.is_valid());
        let pasted = story.replace_with(0..0, &piece);
        assert_eq!(pasted.text, "e\ntwo throne\ntwo three");
        assert!(pasted.is_valid());
        assert_eq!(pasted.style_at(7), Some(&b));
    }

    #[test]
    fn words_and_paragraphs_for_clicks() {
        let t = "Oʻzbekcha matn, ikki.\nNext";
        assert_eq!(&t[word_range(t, 3)], "Oʻzbekcha");
        assert_eq!(&t[word_range(t, t.find(',').unwrap())], ",");
        assert_eq!(&t[paragraph_range(t, 2)], "Oʻzbekcha matn, ikki.");
        assert_eq!(&t[paragraph_range(t, t.len())], "Next");
    }

    #[test]
    fn the_cursor_moves_through_lines_and_paragraphs() {
        let doc = Document::new();
        let frame = TextFrame { flow: Default::default(), turn: Default::default(),
            x: Length::from_mm(0.0),
            y: Length::from_mm(0.0),
            width: Length::from_mm(30.0),
            height: Length::from_mm(10.0),
            sizing: TextSizing::AutoHeight,
            valign: crate::text::VerticalAlign::Top, trim: Default::default(),
            story: Story::plain("first paragraph wraps onto lines\nsecond", CharStyle::standard(), ParagraphStyle::standard()),
        };
        let l = edit_layout(&doc, &frame);
        let len = frame.story.text.len();
        // Right at the end of the first paragraph goes into the second.
        let end_of_first = frame.story.text.find('\n').unwrap();
        let (c, _) = l.move_caret(len, Caret::at(end_of_first), CaretMove::Right, None);
        assert_eq!(c.index, end_of_first + 1);
        let (c, _) = l.move_caret(len, c, CaretMove::Left, None);
        assert_eq!(c.index, end_of_first);
        // Down from the first line reaches a later line, keeping the column.
        let (x0, top0, _) = l.caret_line(Caret::at(3)).unwrap();
        let (down, goal) = l.move_caret(len, Caret::at(3), CaretMove::Down, None);
        let (x1, top1, _) = l.caret_line(down).unwrap();
        assert!(top1 > top0);
        assert!((x1 - x0).abs() < 8.0, "{x0} {x1}");
        assert_eq!(goal, Some(x0));
        // Clicking left of the second paragraph puts the cursor at its start.
        let (_, top, _) = l.caret_line(Caret::at(end_of_first + 1)).unwrap();
        assert_eq!(l.caret_at(-5.0, top + 1.0).index, end_of_first + 1);
        // A selection across the break highlights both paragraphs.
        assert!(l.selection_rects(5..end_of_first + 3).len() >= 3);
        assert_eq!(l.move_caret(len, Caret::at(5), CaretMove::TextEnd, None).0.index, len);
    }

    #[test]
    fn a_line_separator_breaks_the_line_inside_a_paragraph() {
        let doc = Document::new();
        let frame = |text: &str| TextFrame { flow: Default::default(), turn: Default::default(),
            x: Length::from_mm(0.0),
            y: Length::from_mm(0.0),
            width: Length::from_mm(100.0),
            height: Length::from_mm(10.0),
            sizing: TextSizing::AutoWidth,
            valign: crate::text::VerticalAlign::Top, trim: Default::default(),
            story: Story::plain(text, CharStyle::standard(), ParagraphStyle::standard()),
        };
        let one = layout(&doc, &frame("ab"));
        let two = layout(&doc, &frame("a\u{2028}b"));
        assert!((two.height - 2.0 * one.height).abs() < 0.01, "{} {}", one.height, two.height);
    }

    #[test]
    fn restyling_part_of_the_text() {
        let a = styled(10.0);
        let story = Story::plain("Hello world", a.clone(), ParagraphStyle::standard());
        let bold = story.restyle(6..11, &|s| s.weight = 700);
        assert!(bold.is_valid());
        assert_eq!(bold.runs.len(), 2);
        assert_eq!(bold.style_at(7).unwrap().weight, 700);
        assert_eq!(bold.styles_in(0..11).len(), 2);
        // Back to normal: the runs join again.
        let plain = bold.restyle(0..11, &|s| s.weight = 400);
        assert_eq!(plain.runs.len(), 1);
        // An empty story keeps the style for typing.
        let empty = Story::plain("", a, ParagraphStyle::standard()).restyle(0..0, &|s| s.italic = true);
        assert!(empty.style_at(0).unwrap().italic);
    }

    #[test]
    fn justify_all_and_vertical_alignment() {
        let doc = Document::new();
        let mut f = frame("one two three four five six seven eight nine ten x", TextSizing::AutoHeight, 40.0);
        f.story.paragraphs[0].align = TextAlign::Justify;
        let normal = layout(&doc, &f);
        f.story.paragraphs[0].align = TextAlign::JustifyAll;
        let all = layout(&doc, &f);
        // The last line is stretched to the right edge only with JustifyAll.
        let last_x = |l: &TextLayout| l.runs.last().unwrap().glyphs.last().unwrap().1;
        assert!(last_x(&all) > last_x(&normal) + 5.0);
        // A fixed box taller than its text: the text can sit in the middle.
        let mut fixed = frame("Hi", TextSizing::Fixed, 40.0);
        fixed.height = Length::from_pt(100.0);
        let top = layout(&doc, &fixed).runs[0].glyphs[0].2;
        fixed.valign = VerticalAlign::Middle;
        let middle = layout(&doc, &fixed).runs[0].glyphs[0].2;
        let text_h = layout(&doc, &fixed).height;
        assert!((middle - top - (100.0 - text_h) / 2.0).abs() < 0.01);
    }

    #[test]
    fn a_missing_font_is_shown_in_source_sans_3() {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(100.0), Length::from_mm(100.0));
        let mut f = frame("Hi", TextSizing::AutoWidth, 0.0);
        f.story.runs[0].style.family = "No Such Font".into();
        let id = doc.new_id();
        doc.pages[0].objects.push(crate::model::Object::new(id, crate::model::ObjectKind::Text(f.clone())));
        assert_eq!(missing_families(&doc), vec!["No Such Font".to_string()]);
        let l = layout(&doc, &f);
        assert!(l.runs[0].glyphs.len() == 2 && l.runs[0].glyphs[0].0 != 0, "drawn with the stand-in");
    }

    #[test]
    fn spilled_text_counts_as_part_of_the_frame() {
        let doc = Document::new();
        let mut f = frame("This is far too much text for a tiny fixed box", TextSizing::Fixed, 20.0);
        f.height = Length::from_pt(10.0);
        assert_eq!(text_area(&f).3, f.y.to_pt() + 10.0, "not laid out yet: the box");
        let l = layout(&doc, &f);
        assert!(l.height > 30.0);
        assert!((text_area(&f).3 - (f.y.to_pt() + l.height as f64)).abs() < 0.01);
    }

    #[test]
    fn a_document_with_very_many_texts_keeps_all_their_layouts() {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(100.0), Length::from_mm(100.0));
        for i in 0..2050 {
            let id = doc.new_id();
            let f = frame(&i.to_string(), TextSizing::AutoWidth, 0.0);
            doc.pages[0].objects.push(crate::model::Object::new(id, crate::model::ObjectKind::Text(f)));
        }
        let first = |doc: &Document| match &doc.pages[0].objects[0].kind {
            crate::model::ObjectKind::Text(t) => layout(doc, t),
            _ => unreachable!(),
        };
        crate::layout::relayout(&mut doc);
        let before = first(&doc);
        crate::layout::relayout(&mut doc);
        assert!(Arc::ptr_eq(&before, &first(&doc)), "not laid out again");
    }

    /// Typing makes a new layout for every letter: the oldest must go.
    #[test]
    fn layouts_not_used_any_more_leave_memory() {
        let doc = Document::new();
        let limit = 300_000;
        ENGINE.with(|cell| cell.borrow_mut().get_or_insert_with(Engine::new).limit = limit);
        let used = frame("always on screen", TextSizing::AutoWidth, 0.0);
        let kept = layout(&doc, &used);
        for i in 0..200 {
            layout(&doc, &frame(&format!("{i} {}", "typed ".repeat(20)), TextSizing::AutoWidth, 0.0));
            assert!(Arc::ptr_eq(&kept, &layout(&doc, &used)), "in use, so never dropped");
        }
        ENGINE.with(|cell| {
            let cell = cell.borrow();
            let e = cell.as_ref().unwrap();
            assert!(e.bytes <= limit && e.cache.len() < 200, "{} bytes in {}", e.bytes, e.cache.len());
            assert_eq!(e.bytes, e.cache.values().map(|k| k.bytes).sum::<usize>());
            assert_eq!(e.latest.len(), e.cache.len());
        });
    }

    #[test]
    fn a_ligatures_letters_stay_together() {
        let mut t = GlyphTexts::default();
        t.push(1, "a");
        t.push(2, "f");
        t.push(3, "");
        t.add_to_last("i");
        t.push(4, "b");
        assert_eq!(t.iter().collect::<Vec<_>>(), vec![(1, "a"), (2, "fi"), (3, ""), (4, "b")]);
    }
}
