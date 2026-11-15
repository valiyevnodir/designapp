//! Draws a document page into pixels with Vello CPU (pure Rust).
//! No window code here: the window only shows the finished picture, so the
//! window toolkit can be replaced without touching the drawing.

use document::geometry::{ellipse_segments, rect_segments};
use document::model::{Color, Object, ObjectKind, Page, Point, Segment, Style};
use document::units::Length;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{self, BezPath, Cap, Join, Rect};
use vello_cpu::peniko::Fill;
use vello_cpu::{Pixmap, RenderContext, RenderSettings, Resources};

/// The gray around the page.
const BACKGROUND: AlphaColor<Srgb> = AlphaColor::from_rgb8(89, 89, 89);
const PAPER: AlphaColor<Srgb> = AlphaColor::from_rgb8(255, 255, 255);
/// PDF's default for sharp corners, so outlines look the same on screen and on paper.
const PDF_MITER_LIMIT: f64 = 10.0;
/// Selection marks.
const SELECTION_BLUE: AlphaColor<Srgb> = AlphaColor::from_rgb8(13, 153, 255);
const SELECTION_AREA: AlphaColor<Srgb> = AlphaColor::from_rgba8(13, 153, 255, 30);
const SNAP_RED: AlphaColor<Srgb> = AlphaColor::from_rgb8(242, 72, 34);

/// Editing marks drawn over the page; not part of the document and never printed.
/// Boxes are page positions in PDF points: [left, top, right, bottom].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overlay {
    /// A thin blue box around each selected object.
    pub selected: Vec<[f64; 4]>,
    /// The selection box being dragged on empty space.
    pub selection_box: Option<[f64; 4]>,
    /// Snap lines: (vertical?, position, from, to), all in points. A vertical
    /// line at x = position runs from y = from to y = to (and the other way round).
    pub guides: Vec<(bool, f64, f64, f64)>,
    /// A box around what a click would select (the mouse is over it).
    pub hover: Option<[f64; 4]>,
    /// The shape being drawn, before it becomes part of the document.
    pub preview: Option<ObjectKind>,
    /// The selection's resize handles (centers, in points).
    pub handles: Vec<[f64; 2]>,
    /// Number labels (distances): center in points, and the text. Only the
    /// characters 0-9 . - are drawn (a small built-in number font).
    pub labels: Vec<(f64, f64, String)>,
    /// Objects drawn shifted for a moment (a short sliding animation): the
    /// object's ID and the shift in points.
    pub slides: Vec<(document::model::Id, f64, f64)>,
}

/// Resize handles: squares of this many window pixels.
const HANDLE_PX: f64 = 7.0;
/// Number labels: digit height in window pixels.
const DIGIT_PX: f64 = 9.0;

/// A tiny number font drawn as lines on a 3 x 5 grid (y down). Each character
/// is a list of strokes; each stroke a list of points. Ours, so no font file
/// or font license is needed; real text rendering replaces it later.
fn glyph(c: char) -> &'static [&'static [(f64, f64)]] {
    match c {
        '0' => &[&[(0.0, 0.0), (3.0, 0.0), (3.0, 5.0), (0.0, 5.0), (0.0, 0.0)]],
        '1' => &[&[(0.5, 1.0), (1.5, 0.0), (1.5, 5.0)]],
        '2' => &[&[(0.0, 0.0), (3.0, 0.0), (3.0, 2.5), (0.0, 2.5), (0.0, 5.0), (3.0, 5.0)]],
        '3' => &[&[(0.0, 0.0), (3.0, 0.0), (3.0, 5.0), (0.0, 5.0)], &[(0.0, 2.5), (3.0, 2.5)]],
        '4' => &[&[(0.0, 0.0), (0.0, 2.5), (3.0, 2.5)], &[(3.0, 0.0), (3.0, 5.0)]],
        '5' => &[&[(3.0, 0.0), (0.0, 0.0), (0.0, 2.5), (3.0, 2.5), (3.0, 5.0), (0.0, 5.0)]],
        '6' => &[&[(3.0, 0.0), (0.0, 0.0), (0.0, 5.0), (3.0, 5.0), (3.0, 2.5), (0.0, 2.5)]],
        '7' => &[&[(0.0, 0.0), (3.0, 0.0), (3.0, 5.0)]],
        '8' => &[&[(0.0, 0.0), (3.0, 0.0), (3.0, 5.0), (0.0, 5.0), (0.0, 0.0)], &[(0.0, 2.5), (3.0, 2.5)]],
        '9' => &[&[(3.0, 2.5), (0.0, 2.5), (0.0, 0.0), (3.0, 0.0), (3.0, 5.0), (0.0, 5.0)]],
        '.' => &[&[(0.5, 4.4), (0.5, 5.0)]],
        '-' => &[&[(0.0, 2.5), (3.0, 2.5)]],
        _ => &[],
    }
}

/// How wide a character is on the grid, with the space after it.
fn advance(c: char) -> f64 {
    if c == '.' { 2.0 } else { 4.0 }
}

/// A red box with the text in white, centered on (cx, cy) in real pixels.
fn draw_label(ctx: &mut RenderContext, cx: f64, cy: f64, text: &str, pixel_factor: f64) {
    let unit = DIGIT_PX * pixel_factor / 5.0;
    let width: f64 = text.chars().map(advance).sum::<f64>() - 1.0;
    let (w, h) = (width * unit, 5.0 * unit);
    let pad = 3.0 * pixel_factor;
    let (left, top) = ((cx - w / 2.0).round(), (cy - h / 2.0).round());
    ctx.set_paint(SNAP_RED);
    ctx.fill_rect(&Rect::new(left - pad, top - pad, left + w + pad, top + h + pad));
    ctx.set_paint(PAPER);
    ctx.set_stroke(kurbo::Stroke::new(1.2 * pixel_factor).with_caps(Cap::Round).with_join(Join::Round));
    let mut x = left;
    for c in text.chars() {
        for stroke in glyph(c) {
            let mut path = BezPath::new();
            for (i, (gx, gy)) in stroke.iter().enumerate() {
                let p = kurbo::Point::new(x + gx * unit, top + gy * unit);
                if i == 0 { path.move_to(p) } else { path.line_to(p) }
            }
            ctx.stroke_path(&path);
        }
        x += advance(c) * unit;
    }
}

/// Where the page sits in the window and how big it is drawn. This is the one
/// place that converts between page positions and window positions. Window
/// positions are in the window's own pixels ("logical" pixels; on a high-resolution
/// screen one of them covers several real pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Window pixels per PDF point.
    pub scale: f64,
    /// Window position of the page's top-left corner.
    pub left: f64,
    pub top: f64,
}

impl View {
    /// Fit the page into a window area of the given size, keeping its proportions.
    pub fn fit(area_width: f64, area_height: f64, page: &Page) -> Self {
        let page_w = page.width.to_pt();
        let page_h = page.height.to_pt();
        let margin = 24.0;
        let scale = ((area_width - 2.0 * margin) / page_w)
            .min((area_height - 2.0 * margin) / page_h)
            .max(0.01);
        View {
            scale,
            left: (area_width - page_w * scale) / 2.0,
            top: (area_height - page_h * scale) / 2.0,
        }
    }

    /// A page position as a window position.
    pub fn to_window(&self, x: Length, y: Length) -> (f64, f64) {
        (
            self.left + x.to_pt() * self.scale,
            self.top + y.to_pt() * self.scale,
        )
    }

    /// A window position as a page position (to the nearest length unit).
    pub fn to_page(&self, wx: f64, wy: f64) -> (Length, Length) {
        (
            Length::from_pt((wx - self.left) / self.scale),
            Length::from_pt((wy - self.top) / self.scale),
        )
    }

    /// The same view on a screen with `factor` real pixels per window pixel.
    fn in_real_pixels(&self, factor: f64) -> View {
        View {
            scale: self.scale * factor,
            left: self.left * factor,
            top: self.top * factor,
        }
    }

    fn point(&self, p: Point) -> kurbo::Point {
        let (x, y) = self.to_window(p.x, p.y);
        kurbo::Point::new(x, y)
    }
}

/// Keeps Vello's working memory between frames, so redrawing does not start from scratch.
#[derive(Default)]
pub struct Renderer {
    context: Option<RenderContext>,
    resources: Option<Resources>,
    pixmap: Option<Pixmap>,
}

impl Renderer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Draw `page` as seen through `view` into a picture of `width` x `height` real
    /// pixels, where one window pixel is `pixel_factor` real pixels. Returns the
    /// pixels row by row, 4 bytes each (red, green, blue, alpha; colors already
    /// multiplied by alpha, the form GTK calls "premultiplied").
    pub fn render(
        &mut self,
        page: &Page,
        overlay: &Overlay,
        view: View,
        pixel_factor: f64,
        width: u16,
        height: u16,
    ) -> &[u8] {
        if width == 0 || height == 0 {
            return &[];
        }
        let view = view.in_real_pixels(pixel_factor);

        // Reuse the working memory if the picture size is unchanged.
        if let Some(c) = &mut self.context {
            if c.width() == width && c.height() == height {
                c.reset();
            } else {
                self.context = None;
            }
        }
        if self.pixmap.as_ref().is_some_and(|p| p.width() != width || p.height() != height) {
            self.pixmap = None;
        }
        let context = self
            .context
            .get_or_insert_with(|| RenderContext::new_with(width, height, RenderSettings::default()));
        if overlay.slides.is_empty() {
            draw_page(context, page, &view);
        } else {
            // Draw a copy with the sliding objects shifted.
            let mut shifted = page.clone();
            shift_objects(&mut shifted.objects, &overlay.slides);
            draw_page(context, &shifted, &view);
        }
        if let Some(kind) = &overlay.preview {
            draw_kind(context, kind, &view);
        }
        draw_overlay(context, overlay, &view, pixel_factor);
        context.flush();

        let pixmap = self.pixmap.get_or_insert_with(|| Pixmap::new(width, height));
        let resources = self.resources.get_or_insert_with(Resources::new);
        context.render(&mut *pixmap, resources);
        pixmap.data_as_u8_slice()
    }
}

fn draw_page(ctx: &mut RenderContext, page: &Page, view: &View) {
    ctx.set_paint(BACKGROUND);
    ctx.fill_rect(&Rect::new(0.0, 0.0, ctx.width() as f64, ctx.height() as f64));

    let (x0, y0) = view.to_window(Length::from_units(0), Length::from_units(0));
    let (x1, y1) = view.to_window(page.width, page.height);
    ctx.set_paint(PAPER);
    ctx.fill_rect(&Rect::new(x0, y0, x1, y1));

    // Objects are not cut off at the page edge: parts outside show on the gray.
    draw_objects(ctx, &page.objects, view);
}

/// Lines about one window pixel wide whatever the zoom, placed on whole pixels
/// so they look crisp instead of pale (a line between two pixels gets split).
fn draw_overlay(ctx: &mut RenderContext, overlay: &Overlay, view: &View, pixel_factor: f64) {
    let width = pixel_factor.round().max(1.0);
    let offset = if width as i64 % 2 == 1 { 0.5 } else { 0.0 };
    let snap = |v: f64| (v - offset).round() + offset;
    let to_window = |b: &[f64; 4]| {
        let (x0, y0) = (view.left + b[0] * view.scale, view.top + b[1] * view.scale);
        let (x1, y1) = (view.left + b[2] * view.scale, view.top + b[3] * view.scale);
        Rect::new(snap(x0), snap(y0), snap(x1), snap(y1))
    };
    ctx.set_stroke(kurbo::Stroke::new(width));
    for b in &overlay.selected {
        ctx.set_paint(SELECTION_BLUE);
        ctx.stroke_rect(&to_window(b));
    }
    ctx.set_paint(SNAP_RED);
    for &(vertical, at, from, to) in &overlay.guides {
        let line = if vertical {
            let x = snap(view.left + at * view.scale);
            Rect::new(x, snap(view.top + from * view.scale), x, snap(view.top + to * view.scale))
        } else {
            let y = snap(view.top + at * view.scale);
            Rect::new(snap(view.left + from * view.scale), y, snap(view.left + to * view.scale), y)
        };
        ctx.stroke_rect(&line);
    }
    // Handles: white squares with a blue border, the same size at every zoom.
    let half = (HANDLE_PX * pixel_factor / 2.0).round();
    for [x, y] in &overlay.handles {
        let (cx, cy) = (snap(view.left + x * view.scale), snap(view.top + y * view.scale));
        let square = Rect::new(cx - half, cy - half, cx + half, cy + half);
        ctx.set_paint(PAPER);
        ctx.fill_rect(&square);
        ctx.set_paint(SELECTION_BLUE);
        ctx.stroke_rect(&square);
    }
    if let Some(b) = &overlay.hover {
        ctx.set_paint(SELECTION_BLUE);
        ctx.stroke_rect(&to_window(b));
    }
    for (x, y, text) in &overlay.labels {
        draw_label(ctx, view.left + x * view.scale, view.top + y * view.scale, text, pixel_factor);
        ctx.set_stroke(kurbo::Stroke::new(width));
    }
    if let Some(b) = &overlay.selection_box {
        let area = to_window(b);
        ctx.set_paint(SELECTION_AREA);
        ctx.fill_rect(&area);
        ctx.set_paint(SELECTION_BLUE);
        ctx.stroke_rect(&area);
    }
}

fn shift_objects(objects: &mut [Object], slides: &[(document::model::Id, f64, f64)]) {
    for o in objects {
        if let Some((_, dx, dy)) = slides.iter().find(|(id, _, _)| *id == o.id) {
            document::edit::translate_object(o, Length::from_pt(*dx), Length::from_pt(*dy));
        } else if let Some(children) = o.children_mut() {
            shift_objects(children, slides);
        }
    }
}

fn draw_objects(ctx: &mut RenderContext, objects: &[Object], view: &View) {
    for object in objects {
        draw_kind(ctx, &object.kind, view);
    }
}

fn draw_kind(ctx: &mut RenderContext, kind: &ObjectKind, view: &View) {
    match kind {
        ObjectKind::Group(g) => draw_objects(ctx, &g.children, view),
        // A frame: its box, then its contents on top.
        ObjectKind::Frame(f) => {
            let b = f.as_box();
            draw_shape(ctx, &rect_segments(&b), &b.style, view);
            draw_objects(ctx, &f.children, view);
        }
        ObjectKind::Rect(r) => draw_shape(ctx, &rect_segments(r), &r.style, view),
        ObjectKind::Ellipse(e) => draw_shape(ctx, &ellipse_segments(e), &e.style, view),
        ObjectKind::Path(p) => draw_shape(ctx, &p.segments, &p.style, view),
    }
}

/// Fill, then outline, like the PDF's "fill and stroke" (the outline is drawn on top).
fn draw_shape(ctx: &mut RenderContext, segments: &[Segment], style: &Style, view: &View) {
    let path = bez_path(segments, view);
    if let Some(fill) = style.fill {
        ctx.set_fill_rule(Fill::NonZero);
        ctx.set_paint(color(fill));
        ctx.fill_path(&path);
    }
    if let Some(stroke) = style.stroke {
        let width = stroke.width.to_pt() * view.scale;
        let join = match stroke.join {
            document::model::Join::Sharp => Join::Miter,
            document::model::Join::Round => Join::Round,
            document::model::Join::Cut => Join::Bevel,
        };
        ctx.set_stroke(
            kurbo::Stroke::new(width)
                .with_join(join)
                .with_miter_limit(PDF_MITER_LIMIT)
                .with_caps(Cap::Butt),
        );
        ctx.set_paint(color(stroke.color));
        ctx.stroke_path(&path);
    }
}

fn bez_path(segments: &[Segment], view: &View) -> BezPath {
    let mut path = BezPath::new();
    for segment in segments {
        match *segment {
            Segment::Move { to } => path.move_to(view.point(to)),
            Segment::Line { to } => path.line_to(view.point(to)),
            Segment::Curve { c1, c2, to } => {
                path.curve_to(view.point(c1), view.point(c2), view.point(to))
            }
            Segment::Close => path.close_path(),
        }
    }
    path
}

fn color(c: Color) -> AlphaColor<Srgb> {
    AlphaColor::from_rgb8(c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::model::{BoxShape, Document, PathShape, Stroke};

    const RED: Color = Color { r: 255, g: 0, b: 0 };
    const BLUE: Color = Color { r: 0, g: 0, b: 255 };

    /// A 100 x 200 pt page drawn at 1 pixel per point, 10 pixels from the corner,
    /// into a 120 x 220 pixel picture.
    fn render(objects: Vec<ObjectKind>) -> Vec<u8> {
        let mut doc = Document::new();
        let ids: Vec<_> = objects.iter().map(|_| doc.new_id()).collect();
        let page = doc.add_page(Length::from_pt(100.0), Length::from_pt(200.0));
        for (id, kind) in ids.into_iter().zip(objects) {
            page.objects.push(Object::new(id, kind));
        }
        let page = doc.pages[0].clone();
        let view = View {
            scale: 1.0,
            left: 10.0,
            top: 10.0,
        };
        Renderer::new().render(&page, &Overlay::default(), view, 1.0, 120, 220).to_vec()
    }

    fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
        let i = (y * 120 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    }

    fn rect(x: f64, y: f64, w: f64, h: f64, style: Style) -> ObjectKind {
        ObjectKind::Rect(BoxShape {
            corner: document::model::Corner::default(),
            x: Length::from_pt(x),
            y: Length::from_pt(y),
            width: Length::from_pt(w),
            height: Length::from_pt(h),
            style,
        })
    }

    const GRAY: [u8; 4] = [89, 89, 89, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const RED_PX: [u8; 4] = [255, 0, 0, 255];
    const BLUE_PX: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn page_sits_on_gray() {
        let px = render(vec![]);
        assert_eq!(pixel(&px, 5, 5), GRAY);
        assert_eq!(pixel(&px, 15, 15), WHITE);
        assert_eq!(pixel(&px, 115, 15), GRAY, "right of the page");
    }

    #[test]
    fn rectangle_lands_on_the_right_pixels() {
        // Page position (5, 10) pt, 30 x 20 pt: pixels 15..45 across, 20..40 down.
        let px = render(vec![rect(5.0, 10.0, 30.0, 20.0, Style::fill(RED))]);
        assert_eq!(pixel(&px, 15, 20), RED_PX, "first pixel inside");
        assert_eq!(pixel(&px, 44, 39), RED_PX, "last pixel inside");
        assert_eq!(pixel(&px, 14, 20), WHITE, "just left of it");
        assert_eq!(pixel(&px, 45, 39), WHITE, "just right of it");
        assert_eq!(pixel(&px, 30, 40), WHITE, "just below it");
    }

    #[test]
    fn objects_off_the_page_show_on_the_gray() {
        let px = render(vec![rect(-8.0, 50.0, 20.0, 10.0, Style::fill(RED))]);
        assert_eq!(pixel(&px, 4, 65), RED_PX, "part outside the page");
        assert_eq!(pixel(&px, 15, 65), RED_PX, "part on the page");
        assert_eq!(pixel(&px, 4, 55), GRAY, "above it");
    }

    #[test]
    fn later_objects_are_on_top() {
        let px = render(vec![
            rect(0.0, 0.0, 50.0, 50.0, Style::fill(RED)),
            rect(20.0, 20.0, 50.0, 50.0, Style::fill(BLUE)),
        ]);
        assert_eq!(pixel(&px, 15, 15), RED_PX);
        assert_eq!(pixel(&px, 40, 40), BLUE_PX);
    }

    #[test]
    fn ellipse_fills_its_middle_not_its_corners() {
        let px = render(vec![ObjectKind::Ellipse(BoxShape {
            x: Length::from_pt(0.0),
            y: Length::from_pt(0.0),
            width: Length::from_pt(80.0),
            height: Length::from_pt(40.0),
            corner: document::model::Corner::default(),
            style: Style::fill(RED),
        })]);
        assert_eq!(pixel(&px, 50, 30), RED_PX, "middle");
        assert_eq!(pixel(&px, 12, 12), WHITE, "corner of its box");
    }

    #[test]
    fn outline_only_path_draws_a_line() {
        let p = |x: f64, y: f64| Point {
            x: Length::from_pt(x),
            y: Length::from_pt(y),
        };
        let px = render(vec![ObjectKind::Path(PathShape {
            segments: vec![
                Segment::Move { to: p(0.0, 50.0) },
                Segment::Line { to: p(100.0, 50.0) },
            ],
            style: Style {
                fill: None,
                stroke: Some(Stroke {
                    color: BLUE,
                    width: Length::from_pt(4.0),
                    join: document::model::Join::Sharp,
                }),
            },
        })]);
        assert_eq!(pixel(&px, 50, 60), BLUE_PX, "on the line");
        assert_eq!(pixel(&px, 50, 50), WHITE, "away from the line");
    }

    #[test]
    fn view_converts_both_ways() {
        let view = View {
            scale: 2.0,
            left: 30.0,
            top: 40.0,
        };
        let x = Length::from_mm(20.0);
        let y = Length::from_mm(217.0);
        let (wx, wy) = view.to_window(x, y);
        assert_eq!(view.to_page(wx, wy), (x, y));
    }

    #[test]
    fn high_resolution_screens_get_more_pixels() {
        let mut doc = Document::new();
        let id = doc.new_id();
        let page = doc.add_page(Length::from_pt(100.0), Length::from_pt(100.0));
        page.objects
            .push(Object::new(id, rect(0.0, 0.0, 10.0, 10.0, Style::fill(RED))));
        let page = doc.pages[0].clone();
        let view = View {
            scale: 1.0,
            left: 0.0,
            top: 0.0,
        };
        // Twice the pixels: the 10 pt square now covers 20 real pixels.
        let px = Renderer::new().render(&page, &Overlay::default(), view, 2.0, 120, 220).to_vec();
        assert_eq!(pixel(&px, 19, 19), RED_PX);
        assert_eq!(pixel(&px, 21, 21), WHITE);
    }

    #[test]
    fn selection_marks_are_drawn_on_top() {
        let mut doc = Document::new();
        doc.add_page(Length::from_pt(100.0), Length::from_pt(200.0));
        let page = doc.pages[0].clone();
        let view = View {
            scale: 1.0,
            left: 10.0,
            top: 10.0,
        };
        let overlay = Overlay {
            selected: vec![[20.0, 20.0, 60.0, 60.0]],
            selection_box: None,
            guides: vec![(false, 100.0, 0.0, 50.0)],
            hover: None,
            preview: None,
            handles: Vec::new(),
            labels: vec![(40.0, 160.0, "12.5".to_string())],
            slides: Vec::new(),
        };
        let px = Renderer::new().render(&page, &overlay, view, 1.0, 120, 220).to_vec();
        assert_eq!(pixel(&px, 30, 50), [13, 153, 255, 255], "on the box's left edge");
        assert_eq!(pixel(&px, 50, 50), WHITE, "inside stays clear");
        assert_eq!(pixel(&px, 40, 110), [242, 72, 34, 255], "the snap line at y 100 pt");
        assert_ne!(pixel(&px, 100, 110), [242, 72, 34, 255], "it stops at x 50 pt");
        // The label: a red box around (50, 170) in pixels.
        assert_eq!(pixel(&px, 50 - 9, 170 - 6), [242, 72, 34, 255], "label box");
    }
}
