//! Drawing the window's own controls (toolbar, status line, later panels):
//! simple pieces in window pixels, drawn last, over the pages. Text uses the
//! same text engine as the documents (built-in Source Sans 3); icons are
//! characters of an icon font (Lucide), drawn from their outlines.

use document::model::Document;
use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing, VerticalAlign};
use document::units::Length;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{self, Affine, BezPath, RoundedRect, Shape};
use vello_cpu::peniko::Fill;
use vello_cpu::RenderContext;

/// A color with transparency (0 = invisible, 255 = solid).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub(crate) fn paint(self) -> AlphaColor<Srgb> {
        AlphaColor::from_rgba8(self.0, self.1, self.2, self.3)
    }
}

/// A small picture for the interface (a page of a picture file in the page
/// chooser), ready to draw.
#[derive(Clone)]
pub struct Thumb(pub(crate) std::sync::Arc<vello_cpu::Pixmap>);

impl Thumb {
    pub fn size(&self) -> (u32, u32) {
        (self.0.width() as u32, self.0.height() as u32)
    }
}

impl PartialEq for Thumb {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Thumb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thumb({} x {})", self.0.width(), self.0.height())
    }
}

/// A small copy of a picture, at most `max` pixels on its long side (halved
/// down from the stored pixels, then drawn smoothly).
pub fn thumbnail(data: &document::image::ImageData, max: u32) -> Option<Thumb> {
    let (mut w, mut h, mut px) = data.rgba()?;
    while w.max(h) >= 2 * max {
        (w, h, px) = crate::halve(w, h, &px);
    }
    if w > u16::MAX as u32 || h > u16::MAX as u32 {
        return None;
    }
    let meta = vello_cpu::PixelMetadata { may_have_transparency: data.has_alpha(), alpha_type: vello_cpu::peniko::ImageAlphaType::Alpha };
    Some(Thumb(std::sync::Arc::new(vello_cpu::Pixmap::from_parts(px, w as u16, h as u16, meta))))
}

/// Text laid out for the window (a paragraph of the story editor).
#[derive(Clone)]
pub struct Laid(pub std::sync::Arc<document::text::EditLayout>);

impl PartialEq for Laid {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Laid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Laid({} runs)", self.0.runs.len())
    }
}

/// One piece of the window's controls, in window pixels.
#[derive(Debug, Clone, PartialEq)]
pub enum UiItem {
    /// A filled box (left, top, right, bottom), corners rounded by `radius`.
    Rect { rect: [f64; 4], color: Rgba, radius: f64 },
    /// One line of text; (x, y) is the top-left of its line.
    Text { x: f64, y: f64, size: f64, weight: u16, color: Rgba, text: String },
    /// A small picture of a page of the document (`page` = its index),
    /// filling `rect`: white paper with its objects, cut at the page edges
    /// and at `clip` (a scrolled list's visible part).
    Page { page: usize, rect: [f64; 4], clip: [f64; 4] },
    /// A small picture of any page found by its id (a master side, or a page
    /// waiting while a master is edited; Step 21b), like `Page`.
    PageById { id: document::model::Id, rect: [f64; 4], clip: [f64; 4] },
    /// A small picture (`Thumb`) filling `rect`, keeping its proportions
    /// (centered); None = not ready yet (a light box).
    Picture { rect: [f64; 4], thumb: Option<Thumb> },
    /// A color picker's square for one hue: white at the left, the pure hue
    /// at the right, darker downwards to black (`hue` in degrees).
    ColorSquare { rect: [f64; 4], hue: f64 },
    /// A strip of all hues, left to right (red, yellow, green, cyan, blue,
    /// magenta, red).
    HueStrip { rect: [f64; 4] },
    /// A line of text in a font of its own (a font preview); `y` is the
    /// top of the line. Falls back to the interface font when the font lacks
    /// a letter.
    FontText { x: f64, y: f64, size: f64, max_width: f64, color: Rgba, text: String, font: std::sync::Arc<Vec<u8>>, index: u32 },
    /// Laid-out text (1 point = 1 window pixel) from its top-left corner, in
    /// one color, cut to `clip`.
    Laid { x: f64, y: f64, clip: [f64; 4], color: Rgba, layout: Laid },
    /// A filled shape (window pixels; nonzero), e.g. a line with an
    /// arrowhead in a list.
    Shape { path: BezPath, color: Rgba },
    /// An icon (a character of an icon font) centered in a square box.
    Icon { x: f64, y: f64, size: f64, color: Rgba, ch: char, font: &'static [u8] },
}

thread_local! {
    /// UI text needs no document: its own small one holds the interface
    /// font's files (the desktop's font; else the built-in one).
    static UI_DOC: std::cell::RefCell<Document> = std::cell::RefCell::new(Document::new());
    static UI_FAMILY: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The interface's font: the desktop's own (owner, 28 Nov 2026), from its files.
pub fn set_interface_font(family: &str, files: Vec<Vec<u8>>) {
    UI_DOC.with(|d| {
        let mut d = d.borrow_mut();
        for f in files {
            d.font_data.insert(document::fonts::font_key(&f), std::sync::Arc::new(f));
        }
    });
    UI_FAMILY.with(|f| *f.borrow_mut() = Some(family.to_string()));
}

fn ui_frame(text: &str, size: f64, weight: u16) -> TextFrame {
    let family = UI_FAMILY.with(|f| f.borrow().clone());
    let standard = CharStyle::standard();
    // The interface font first, the built-in font for what it lacks (▾, ✓, …).
    let family = family.map_or(standard.family.clone(), |f| format!("\"{f}\", \"{}\"", standard.family));
    let style = CharStyle { size: Length::from_pt(size), weight, family, ..standard };
    TextFrame { flow: Default::default(), turn: Default::default(),
        x: Length::default(),
        y: Length::default(),
        width: Length::default(),
        height: Length::default(),
        sizing: TextSizing::AutoWidth,
        valign: VerticalAlign::Top, trim: Default::default(),
        story: Story::plain(text, style, ParagraphStyle::standard()),
    }
}

/// Interface text is thickened by this much (window pixels, both sides
/// together) to keep its weight at small sizes.
const UI_TEXT_BOLDEN: f64 = 0.35;

/// How wide a line of UI text is (window pixels).
pub fn text_width(text: &str, size: f64, weight: u16) -> f64 {
    UI_DOC.with(|doc| document::text::layout(&doc.borrow(), &ui_frame(text, size, weight)).width as f64)
}

/// Draw the window's controls; `factor` = real pixels per window pixel.
pub(crate) fn draw(ctx: &mut RenderContext, doc: &Document, items: &[UiItem], factor: f64) {
    for item in items {
        match item {
            UiItem::ColorSquare { rect, hue } => {
                use vello_cpu::peniko::Gradient;
                let r = kurbo::Rect::new(rect[0] * factor, rect[1] * factor, rect[2] * factor, rect[3] * factor);
                let (hr, hg, hb) = hue_rgb(*hue);
                ctx.set_fill_rule(Fill::NonZero);
                let across = Gradient::new_linear((r.x0, r.y0), (r.x1, r.y0))
                    .with_stops([AlphaColor::<Srgb>::from_rgb8(255, 255, 255), AlphaColor::<Srgb>::from_rgb8(hr, hg, hb)]);
                ctx.set_paint(across);
                ctx.fill_rect(&r);
                let down = Gradient::new_linear((r.x0, r.y0), (r.x0, r.y1))
                    .with_stops([AlphaColor::<Srgb>::from_rgba8(0, 0, 0, 0), AlphaColor::<Srgb>::from_rgba8(0, 0, 0, 255)]);
                ctx.set_paint(down);
                ctx.fill_rect(&r);
            }
            UiItem::Picture { rect, thumb } => {
                let r = kurbo::Rect::new(rect[0] * factor, rect[1] * factor, rect[2] * factor, rect[3] * factor);
                ctx.set_fill_rule(Fill::NonZero);
                let Some(Thumb(pixmap)) = thumb else {
                    ctx.set_paint(AlphaColor::<Srgb>::from_rgba8(128, 128, 128, 60));
                    ctx.fill_rect(&r);
                    continue;
                };
                let (pw, ph) = (pixmap.width() as f64, pixmap.height() as f64);
                let scale = (r.width() / pw).min(r.height() / ph);
                let (w, h) = (pw * scale, ph * scale);
                let (x, y) = (r.x0 + (r.width() - w) / 2.0, r.y0 + (r.height() - h) / 2.0);
                // Paper under see-through parts.
                ctx.set_paint(crate::PAPER);
                ctx.fill_rect(&kurbo::Rect::new(x, y, x + w, y + h));
                ctx.set_paint_transform(Affine::new([scale, 0.0, 0.0, scale, x, y]));
                ctx.set_paint(vello_cpu::Image {
                    image: vello_cpu::ImageSource::Pixmap(pixmap.clone()),
                    sampler: vello_cpu::peniko::ImageSampler { quality: vello_cpu::peniko::ImageQuality::Medium, ..Default::default() },
                });
                ctx.fill_rect(&kurbo::Rect::new(x, y, x + w, y + h));
                ctx.reset_paint_transform();
            }
            UiItem::HueStrip { rect } => {
                use vello_cpu::peniko::Gradient;
                let r = kurbo::Rect::new(rect[0] * factor, rect[1] * factor, rect[2] * factor, rect[3] * factor);
                let stops: Vec<AlphaColor<Srgb>> = (0..=6)
                    .map(|i| {
                        let (r, g, b) = hue_rgb(i as f64 * 60.0);
                        AlphaColor::from_rgb8(r, g, b)
                    })
                    .collect();
                ctx.set_fill_rule(Fill::NonZero);
                ctx.set_paint(Gradient::new_linear((r.x0, r.y0), (r.x1, r.y0)).with_stops(stops.as_slice()));
                ctx.fill_rect(&r);
            }
            UiItem::Page { rect, clip, .. } | UiItem::PageById { rect, clip, .. } => {
                let (p, masters) = match item {
                    UiItem::PageById { id, .. } => match doc.shown_page(*id) {
                        Some(found) => found,
                        None => continue,
                    },
                    UiItem::Page { page, .. } => match doc.pages.get(*page) {
                        Some(p) => (p, doc.master_objects(*page)),
                        None => continue,
                    },
                    _ => continue,
                };
                let r = kurbo::Rect::new(rect[0] * factor, rect[1] * factor, rect[2] * factor, rect[3] * factor);
                let c = kurbo::Rect::new(clip[0] * factor, clip[1] * factor, clip[2] * factor, clip[3] * factor);
                let visible = r.intersect(c);
                if visible.width() <= 0.0 || visible.height() <= 0.0 {
                    continue;
                }
                ctx.set_fill_rule(Fill::NonZero);
                ctx.set_paint(crate::PAPER);
                ctx.fill_rect(&visible);
                let scale = r.width() / p.width.to_pt().max(1e-9);
                let view = crate::View { scale, left: r.x0, top: r.y0 };
                ctx.push_clip_layer(&visible.to_path(0.1));
                let id = p.id;
                document::text::on_page(doc, Some(id), || {
                    crate::draw_objects(ctx, doc, &masters, &view);
                    crate::draw_objects(ctx, doc, &p.objects, &view);
                });
                ctx.pop_layer();
            }
            UiItem::Shape { path, color } => {
                ctx.set_fill_rule(Fill::NonZero);
                ctx.set_paint(color.paint());
                ctx.fill_path(&(Affine::scale(factor) * path.clone()));
            }
            UiItem::Rect { rect, color, radius } => {
                let r = kurbo::Rect::new(rect[0] * factor, rect[1] * factor, rect[2] * factor, rect[3] * factor);
                ctx.set_fill_rule(Fill::NonZero);
                ctx.set_paint(color.paint());
                if *radius > 0.0 {
                    ctx.fill_path(&RoundedRect::from_rect(r, radius * factor).to_path(0.1));
                } else {
                    ctx.fill_rect(&r);
                }
            }
            UiItem::Text { x, y, size, weight, color, text } => {
                UI_DOC.with(|doc| {
                    let doc = &*doc.borrow();
                    let frame = ui_frame(text, *size, *weight);
                    let layout = document::text::layout(doc, &frame);
                    draw_runs(ctx, doc, &layout.runs, (*x, *y), *color, factor);
                });
            }
            UiItem::Laid { x, y, clip, color, layout } => {
                let cut = *y < clip[1] || y + layout.0.height as f64 > clip[3];
                if cut {
                    let r = kurbo::Rect::new(clip[0] * factor, clip[1] * factor, clip[2] * factor, clip[3] * factor);
                    ctx.push_clip_layer(&r.to_path(0.1));
                }
                // (Only the lines in view of a long paragraph.)
                let seen = |r: &&document::text::GlyphRun| r.glyphs.first().is_some_and(|g| {
                    let at = y + g.2 as f64;
                    at > clip[1] - 40.0 && at < clip[3] + 40.0
                });
                draw_runs(ctx, doc, layout.0.runs.iter().filter(seen), (*x, *y), *color, factor);
                if cut {
                    ctx.pop_layer();
                }
            }
            UiItem::FontText { x, y, size, max_width, color, text, font, index } => {
                // Fonts without drawable outlines (bitmap only) fall back too.
                let path = document::text::line_outline(font, *index, text, *size, *max_width).filter(|p| p.elements().len() > 2);
                match path {
                    Some(path) => {
                        ctx.set_fill_rule(Fill::NonZero);
                        ctx.set_paint(color.paint());
                        ctx.fill_path(&(Affine::scale(factor) * Affine::translate((*x, y + size * 0.95)) * path));
                    }
                    None => draw(ctx, doc, &[UiItem::Text { x: *x, y: *y, size: *size * 0.85, weight: 400, color: *color, text: text.clone() }], factor),
                }
            }
            UiItem::Icon { x, y, size, color, ch, font } => {
                let Some(outline) = document::text::char_outline(font, *ch, *size) else { continue };
                let b = outline.bounding_box();
                // Centered in its square box (icon fonts sit on a baseline).
                let (cx, cy) = (x + size / 2.0 - b.center().x, y + size / 2.0 - b.center().y);
                ctx.set_fill_rule(Fill::NonZero);
                ctx.set_paint(color.paint());
                ctx.fill_path(&(Affine::scale(factor) * Affine::translate((cx, cy)) * outline));
            }
        }
    }
}

/// Runs of letters from a top-left corner (window pixels), in one color.
fn draw_runs<'a>(ctx: &mut RenderContext, doc: &Document, runs: impl IntoIterator<Item = &'a document::text::GlyphRun>, at: (f64, f64), color: Rgba, factor: f64) {
    for run in runs {
        let Some(bytes) = document::text::font_bytes(doc, &run.font_key) else { continue };
        let mut path = BezPath::new();
        // Hinted at the real pixel size, the baseline on a
        // whole pixel: sharp like the desktop's own text.
        let ppem = run.size * factor as f32;
        for &(glyph, gx, gy) in &run.glyphs {
            let base = ((at.1 + gy as f64) * factor).round();
            // Each letter starts on a whole pixel, so its
            // upright strokes land on whole pixels too.
            let left = ((at.0 + gx as f64) * factor).round();
            if let Some(outline) = document::text::hinted_glyph_outline(&bytes, run, glyph, ppem) {
                path.extend(Affine::translate((left, base)) * outline);
            }
        }
        ctx.set_paint(color.paint());
        // Stem darkening (as desktop text does): a hair of
        // outline thickens small letters so they keep their
        // weight, most of all light letters on dark.
        fill_text(ctx, &path, factor);
    }
}

/// A number drawn over the pages (distances, rulers) in the built-in Source
/// Sans 3, whatever the interface's font is: its outline in real pixels, from
/// its baseline's start.
pub(crate) fn number_path(text: &str, size: f64, weight: u16, factor: f64) -> BezPath {
    UI_DOC.with(|doc| {
        let doc = &*doc.borrow();
        let mut frame = ui_frame("", size, weight);
        let style = CharStyle { size: Length::from_pt(size), weight, ..CharStyle::standard() };
        frame.story = Story::plain(text, style, ParagraphStyle::standard());
        let mut path = BezPath::new();
        for run in &document::text::layout(doc, &frame).runs {
            let Some(bytes) = document::text::font_bytes(doc, &run.font_key) else { continue };
            for &(glyph, x, _) in &run.glyphs {
                if let Some(outline) = document::text::hinted_glyph_outline(&bytes, run, glyph, run.size * factor as f32) {
                    path.extend(Affine::translate(((x as f64 * factor).round(), 0.0)) * outline);
                }
            }
        }
        path
    })
}

/// Fill letters in the current color, thickened like all interface text.
pub(crate) fn fill_text(ctx: &mut RenderContext, path: &BezPath, factor: f64) {
    ctx.set_fill_rule(Fill::NonZero);
    ctx.fill_path(path);
    ctx.set_stroke(kurbo::Stroke::new(UI_TEXT_BOLDEN * factor));
    ctx.stroke_path(path);
}

/// The pure color of a hue (degrees, 0 = red).
pub fn hue_rgb(hue: f64) -> (u8, u8, u8) {
    let h = hue.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    let byte = |v: f64| (v * 255.0).round() as u8;
    (byte(r), byte(g), byte(b))
}

/// A small picture of a line with an arrowhead (Step 17c) filling `rect`
/// (window pixels): the head at the left for a line's start, at the right
/// for its end; no head = the plain line.
pub fn arrow_picture(head: Option<document::model::Head>, start: bool, rect: [f64; 4], color: Rgba) -> Vec<UiItem> {
    use document::model::{Arrowhead, Stroke};
    let y = (rect[1] + rect[3]) / 2.0;
    let mut line = BezPath::new();
    line.move_to((rect[0] + 2.0, y));
    line.line_to((rect[2] - 2.0, y));
    let width = 1.6;
    let arrow = head.map(|head| Arrowhead { head, size: 225 });
    let stroke = Stroke {
        width: document::units::Length::from_pt(width),
        start_arrow: if start { arrow } else { None },
        end_arrow: if start { None } else { arrow },
        ..Default::default()
    };
    let mut out = Vec::new();
    let (line, heads) = match document::geometry::arrows(&stroke, &line, 1.0) {
        Some(a) => (a.line, a.heads),
        None => (line, Vec::new()),
    };
    let outline = kurbo::stroke(line, &kurbo::Stroke::new(width), &kurbo::StrokeOpts::default(), 0.01);
    out.push(UiItem::Shape { path: outline, color });
    out.extend(heads.into_iter().map(|path| UiItem::Shape { path, color }));
    out
}
