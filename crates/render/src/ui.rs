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
    TextFrame { turn: Default::default(),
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
            UiItem::Page { page, rect, clip } => {
                let Some(p) = doc.pages.get(*page) else { continue };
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
                crate::draw_objects(ctx, doc, &p.objects, &view);
                ctx.pop_layer();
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
                    for run in &layout.runs {
                        let Some(bytes) = document::text::font_bytes(doc, &run.font_key) else { continue };
                        let mut path = BezPath::new();
                        // Hinted at the real pixel size, the baseline on a
                        // whole pixel: sharp like the desktop's own text.
                        let ppem = run.size * factor as f32;
                        for &(glyph, gx, gy) in &run.glyphs {
                            let base = ((y + gy as f64) * factor).round();
                            // Each letter starts on a whole pixel, so its
                            // upright strokes land on whole pixels too.
                            let left = ((x + gx as f64) * factor).round();
                            if let Some(outline) = document::text::hinted_glyph_outline(&bytes, run, glyph, ppem) {
                                path.extend(Affine::translate((left, base)) * outline);
                            }
                        }
                        ctx.set_fill_rule(Fill::NonZero);
                        ctx.set_paint(color.paint());
                        ctx.fill_path(&path);
                        // Stem darkening (as desktop text does): a hair of
                        // outline thickens small letters so they keep their
                        // weight, most of all light letters on dark.
                        ctx.set_stroke(kurbo::Stroke::new(UI_TEXT_BOLDEN * factor));
                        ctx.stroke_path(&path);
                    }
                });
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
