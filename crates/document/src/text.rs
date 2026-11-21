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

/// A text frame: a box on the page and the story in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextFrame {
    pub x: Length,
    pub y: Length,
    pub width: Length,
    pub height: Length,
    /// How the box follows its text.
    pub sizing: TextSizing,
    pub story: Story,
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
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

/// How a paragraph is set.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ParagraphStyle {
    pub align: TextAlign,
    pub spacing: LineSpacing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    /// Both edges straight (the last line left).
    Justify,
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
            family: BUILTIN_FILE_FAMILY.to_string(),
            weight: 400,
            italic: false,
            size: Length::from_pt(12.0),
            color: Color { r: 0, g: 0, b: 0 },
            tracking: 0,
        }
    }
}

impl ParagraphStyle {
    /// New paragraphs: left aligned, 120% line spacing.
    pub fn standard() -> ParagraphStyle {
        ParagraphStyle { align: TextAlign::Left, spacing: LineSpacing::Percent(1200) }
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
            runs: if text.is_empty() { Vec::new() } else { vec![Run { len: text.len(), style }] },
            paragraphs: vec![paragraph; paragraphs],
        }
    }

    /// The runs and paragraphs match the text (lengths add up, cut only
    /// between characters, one paragraph style per paragraph).
    pub fn is_valid(&self) -> bool {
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
        let frame = TextFrame { x, y, width, height: mm(15.0), sizing, story };
        let id = doc.new_id();
        doc.pages[page].objects.push(Object::new(id, ObjectKind::Text(frame)));
    }
    // A thin gray box shows the fixed frame's size (60 x 15 mm).
    let id = doc.new_id();
    let outline = Stroke { color: Color { r: 160, g: 160, b: 160 }, width: mm(0.1), join: Join::Sharp };
    let shape = BoxShape {
        x: mm(20.0),
        y: mm(140.0),
        width: mm(60.0),
        height: mm(15.0),
        corner: Corner::default(),
        style: Style { fill: None, stroke: Some(outline) },
    };
    doc.pages[page].objects.insert(0, Object::new(id, ObjectKind::Rect(shape)));
    crate::layout::relayout(&mut doc);
    doc
}

// --- Fonts and outlines (shared by the screen and the PDF) -----------------

/// The built-in font files: (file name, key), worked out once.
fn builtin_keys() -> &'static [(&'static str, String)] {
    static KEYS: std::sync::OnceLock<Vec<(&'static str, String)>> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| crate::fonts::builtin_fonts().iter().map(|(name, b)| (*name, crate::fonts::font_key(b))).collect())
}

/// Keeps the document's font list (`Document::fonts`) in step with its text:
/// every font file the text uses is listed, together with the other files of
/// its family that belong with it (a variable font's italic file, a static
/// weight's italic; for the built-in Source Sans 3 both files). Families no
/// longer used leave the list. Runs after every change (`layout::relayout`).
pub fn sync_fonts(doc: &mut Document) {
    let mut used: Vec<String> = Vec::new();
    for page in &doc.pages {
        crate::model::for_each_object(&page.objects, &mut |o| {
            if let crate::model::ObjectKind::Text(t) = &o.kind {
                for run in &layout(doc, t).runs {
                    if !used.contains(&run.font_key) {
                        used.push(run.font_key.clone());
                    }
                }
            }
        });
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

/// A glyph's true outline in points at the run's size and variable
/// settings (baseline at y = 0, y down), without hinting: the screen and the
/// PDF draw exactly this.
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
    pub texts: Vec<(u32, String)>,
}

/// A laid-out story: its glyphs and the size it needs (points).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextLayout {
    pub width: f32,
    pub height: f32,
    pub runs: Vec<GlyphRun>,
}

/// The brush parley carries per character: our color.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Ink(u8, u8, u8);

/// The text engine of this thread: parley's font and layout contexts with
/// the fonts registered so far, and the layouts made so far.
struct Engine {
    fonts: FontContext,
    layout: LayoutContext<Ink>,
    /// Font key -> registered; blob id -> font key.
    registered: HashMap<String, ()>,
    keys: HashMap<u64, String>,
    cache: HashMap<String, Arc<TextLayout>>,
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}

/// The layouts kept for reuse (each one is small; text rarely changes).
const CACHE_LIMIT: usize = 2000;

impl Engine {
    fn new() -> Engine {
        let mut e = Engine {
            fonts: FontContext::new(),
            layout: LayoutContext::new(),
            registered: HashMap::new(),
            keys: HashMap::new(),
            cache: HashMap::new(),
        };
        for (_, bytes) in fonts::builtin_fonts() {
            e.register(&fonts::font_key(bytes), Arc::new(bytes.to_vec()));
        }
        e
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
}

/// Lay out a frame's story with the document's fonts. Cached: the same
/// story at the same width is laid out once.
pub fn layout(doc: &Document, frame: &TextFrame) -> Arc<TextLayout> {
    let width = match frame.sizing {
        TextSizing::AutoWidth => None,
        _ => Some(frame.width.to_pt() as f32),
    };
    let key = format!(
        "{}|{:?}|{}",
        serde_json::to_string(&frame.story).unwrap_or_default(),
        width,
        doc.fonts.iter().map(|f| f.key.as_str()).collect::<Vec<_>>().join(",")
    );
    ENGINE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let engine = slot.get_or_insert_with(Engine::new);
        if let Some(done) = engine.cache.get(&key) {
            return done.clone();
        }
        for (k, bytes) in &doc.font_data {
            engine.register(k, bytes.clone());
        }
        let result = Arc::new(lay_out(engine, &frame.story, width));
        if engine.cache.len() >= CACHE_LIMIT {
            engine.cache.clear();
        }
        engine.cache.insert(key, result.clone());
        result
    })
}

/// Each paragraph is laid out on its own (its own alignment and line
/// spacing) and they are stacked; an empty paragraph keeps one line of the
/// style around it.
fn lay_out(engine: &mut Engine, story: &Story, width: Option<f32>) -> TextLayout {
    let mut out = TextLayout::default();
    let mut paragraphs = Vec::new();
    let mut start = 0;
    for (i, para_text) in story.text.split('\n').enumerate() {
        let style = story.paragraphs.get(i).copied().unwrap_or_else(ParagraphStyle::standard);
        paragraphs.push((start, para_text, style));
        start += para_text.len() + 1;
    }
    // Auto width: the paragraphs are aligned within the widest one.
    let mut laid = Vec::new();
    for (start, para_text, style) in &paragraphs {
        let mut layout = lay_out_paragraph(engine, story, *start, para_text, *style, width);
        if width.is_none() {
            // Measure the unbroken line first.
            layout.break_all_lines(None);
        }
        laid.push(layout);
    }
    // A hair wider than the widest line, so the line never breaks again.
    let container = width.unwrap_or_else(|| laid.iter().map(|l| l.width()).fold(0.0, f32::max) + 0.001);
    let mut y = 0.0f32;
    for (mut layout, (_, para_text, style)) in laid.into_iter().zip(paragraphs) {
        let alignment = match style.align {
            TextAlign::Left => Alignment::Left,
            TextAlign::Center => Alignment::Center,
            TextAlign::Right => Alignment::Right,
            TextAlign::Justify => Alignment::Justify,
        };
        layout.set_alignment(alignment, AlignmentOptions::default());
        layout.break_all_lines(Some(container));
        out.width = out.width.max(layout.width());
        for line in layout.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else { continue };
                let run = glyph_run.run();
                // The first glyph of each cluster stands for the cluster's text.
                let mut texts = Vec::new();
                for cluster in run.visual_clusters() {
                    let range = cluster.text_range();
                    let chars = para_text.get(range).unwrap_or("").to_string();
                    // The rest of a ligature ("t" of "ft") has no glyph of its
                    // own: it belongs to the ligature glyph before it.
                    if cluster.is_ligature_continuation() {
                        if let Some(last) = texts.iter_mut().rev().find(|(_, t): &&mut (u32, String)| !t.is_empty()) {
                            last.1.push_str(&chars);
                        }
                        continue;
                    }
                    let mut glyphs = cluster.glyphs();
                    if let Some(first) = glyphs.next() {
                        texts.push((first.id, chars));
                    }
                    for other in glyphs {
                        texts.push((other.id, String::new()));
                    }
                }
                let font = run.font();
                let Some(font_key) = engine.keys.get(&font.data.id()).cloned() else { continue };
                let Ink(r, g, b) = glyph_run.style().brush;
                out.runs.push(GlyphRun {
                    font_key,
                    font_index: font.index,
                    coords: run.normalized_coords().iter().map(|c| c.to_bits()).collect(),
                    variations: run.synthesis().variation_settings().iter().map(|(t, v)| (t.to_be_bytes(), *v)).collect(),
                    size: run.font_size(),
                    color: Color { r, g, b },
                    glyphs: glyph_run.positioned_glyphs().map(|g| (g.id, g.x, g.y + y)).collect(),
                    texts,
                });
            }
        }
        y += layout.height();
    }
    out.height = y;
    out
}

/// One paragraph as a parley layout (lines not broken yet).
fn lay_out_paragraph(
    engine: &mut Engine,
    story: &Story,
    start: usize,
    text: &str,
    style: ParagraphStyle,
    width: Option<f32>,
) -> parley::Layout<Ink> {
    // An empty paragraph still needs a line: lay out a space.
    let shown = if text.is_empty() { " " } else { text };
    let mut builder = engine.layout.ranged_builder(&mut engine.fonts, shown, 1.0, false);
    let base = story.style_at(start.saturating_sub(usize::from(text.is_empty() && start > 0))).cloned().unwrap_or_else(CharStyle::standard);
    push_style(&mut builder, &base, None);
    match style.spacing {
        LineSpacing::Percent(p) => builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(p as f32 / 1000.0))),
        LineSpacing::Exact(l) => builder.push_default(StyleProperty::LineHeight(LineHeight::Absolute(l.to_pt() as f32))),
    }
    if !text.is_empty() {
        // The runs that fall into this paragraph.
        let end = start + text.len();
        let mut at = 0;
        for run in &story.runs {
            let (a, b) = (at, at + run.len);
            at = b;
            let (from, to) = (a.max(start), b.min(end));
            if from < to {
                push_style(&mut builder, &run.style, Some((from - start)..(to - start)));
            }
        }
    }
    let _ = width;
    builder.build(shown)
}

fn push_style(builder: &mut parley::RangedBuilder<'_, Ink>, style: &CharStyle, range: Option<std::ops::Range<usize>>) {
    let size = style.size.to_pt() as f32;
    let properties = [
        StyleProperty::FontFamily(FontFamily::named(&style.family)),
        StyleProperty::FontSize(size),
        StyleProperty::FontWeight(FontWeight::new(style.weight as f32)),
        StyleProperty::FontStyle(if style.italic { FontStyle::Italic } else { FontStyle::Normal }),
        StyleProperty::Brush(Ink(style.color.r, style.color.g, style.color.b)),
        StyleProperty::LetterSpacing(size * style.tracking as f32 / 1000.0),
    ];
    for p in properties {
        match &range {
            Some(r) => builder.push(p, r.clone()),
            None => builder.push_default(p),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(text: &str, sizing: TextSizing, width_mm: f64) -> TextFrame {
        TextFrame {
            x: Length::from_mm(10.0),
            y: Length::from_mm(10.0),
            width: Length::from_mm(width_mm),
            height: Length::from_mm(10.0),
            sizing,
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
}
