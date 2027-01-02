//! Draws a document page into pixels with Vello CPU (pure Rust).
//! No window code here: the window only shows the finished picture, so the
//! window toolkit can be replaced without touching the drawing.

mod small_text;
pub use small_text::prepare as prepare_text;
pub mod ui;
pub mod viewport;
pub use viewport::Viewport;
/// Shapes for `ui::UiItem::Shape`.
pub use vello_cpu::kurbo;

use document::geometry::{ellipse_segments, rect_segments};
use document::model::{Color, Document, Object, ObjectKind, Page, Point, Segment, StrokePlace, Style};
use document::units::Length;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{BezPath, Join, Rect};
use vello_cpu::peniko::Fill;
use std::cell::RefCell;
use std::collections::HashMap;
use vello_cpu::{Pixmap, RenderContext, RenderSettings, Resources};

/// The gray around the page.
const BACKGROUND: AlphaColor<Srgb> = AlphaColor::from_rgb8(89, 89, 89);
const PAPER: AlphaColor<Srgb> = AlphaColor::from_rgb8(255, 255, 255);
/// The thin line just outside every page edge, over all objects (screen only),
/// so the page edge shows even under an object that sticks out.
const PAGE_EDGE: AlphaColor<Srgb> = AlphaColor::from_rgb8(48, 48, 48);
/// Layout aids (screen only): margins, columns and rows magenta, bleed
/// orange, guides cyan (close to InDesign; none clash with the selection
/// blue or the red snap lines).
const MARGIN_COLOR: AlphaColor<Srgb> = AlphaColor::from_rgb8(214, 0, 214);
const BLEED_COLOR: AlphaColor<Srgb> = AlphaColor::from_rgb8(255, 140, 0);
const GUIDE_COLOR: AlphaColor<Srgb> = AlphaColor::from_rgb8(0, 190, 230);
/// PDF's default for sharp corners, so outlines look the same on screen and on paper.
/// Selection marks.
const SELECTION_BLUE: AlphaColor<Srgb> = AlphaColor::from_rgb8(13, 153, 255);
const SELECTION_AREA: AlphaColor<Srgb> = AlphaColor::from_rgba8(13, 153, 255, 30);
/// Selected text and the text cursor.
const TEXT_SELECTION: AlphaColor<Srgb> = AlphaColor::from_rgba8(13, 153, 255, 80);
const TEXT_CARET: AlphaColor<Srgb> = AlphaColor::from_rgb8(20, 20, 20);
const SNAP_RED: AlphaColor<Srgb> = AlphaColor::from_rgb8(242, 72, 34);
/// Spacing handles (the gaps between selected objects, a frame's padding).
const SPACING_PINK: AlphaColor<Srgb> = AlphaColor::from_rgb8(242, 78, 158);
const SPACING_AREA: AlphaColor<Srgb> = AlphaColor::from_rgba8(242, 78, 158, 50);

/// Editing marks drawn over the page; not part of the document and never printed.
/// Boxes are page positions in PDF points: [left, top, right, bottom].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overlay {
    /// A thin blue box around each selected object.
    pub selected: Vec<[f64; 4]>,
    /// A turned selected object's blue box: its four corners (points).
    pub turned_selected: Vec<[(f64, f64); 4]>,
    /// The hover box of a turned object (instead of `hover`).
    pub turned_hover: Option<[(f64, f64); 4]>,
    /// The selection box being dragged on empty space.
    pub selection_box: Option<[f64; 4]>,
    /// Snap lines: (vertical?, position, from, to), all in points. A vertical
    /// line at x = position runs from y = from to y = to (and the other way round).
    pub guides: Vec<(bool, f64, f64, f64)>,
    /// Equal gaps between objects: the space (points), filled light pink, and
    /// its size, shown in its middle.
    pub equal_gaps: Vec<([f64; 4], String)>,
    /// A box around what a click would select (the mouse is over it).
    pub hover: Option<[f64; 4]>,
    /// The shape being drawn, before it becomes part of the document.
    pub preview: Option<ObjectKind>,
    /// The selection's resize handles (centers, in points).
    pub handles: Vec<[f64; 2]>,
    /// The handles' angle (degrees, counter-clockwise): a turned shape's.
    pub handle_angle: f64,
    /// Moving or scaling a picture inside its shape (double-click): the
    /// shape, whose whole picture is shown faded outside it.
    pub picture_ghost: Option<ObjectKind>,
    /// Number labels (distances): center in points, and the text (Source Sans 3).
    pub labels: Vec<(f64, f64, String)>,
    /// Objects drawn shifted for a moment (a short sliding animation): the
    /// object's ID and the shift in points.
    pub slides: Vec<(document::model::Id, f64, f64)>,
    /// Something of the current page is being dragged: its objects are drawn
    /// over everything (so the dragged object stays visible over other pages).
    pub dragging: bool,
    /// Hide the parts of objects outside their page or spread (how they print).
    pub clip_content: bool,
    /// Which layout aids to show (none by default).
    pub aids: AidsShown,
    /// Rulers along the top and left (0 at the current page's top-left).
    pub rulers: bool,
    /// A guide being placed or moved: vertical?, its position in the current
    /// page's points, and whether it runs across the spread.
    pub guide_preview: Option<document::model::Guide>,
    /// A guide across the whole canvas being placed or moved (its position on
    /// the canvas), and the place in the list of the one being moved.
    pub canvas_guide_preview: Option<document::model::Guide>,
    pub moving_canvas_guide: Option<usize>,
    /// The selected guide (blue): on the canvas (its position there), or on
    /// a page (the current page's positions).
    pub marked_canvas_guide: Option<document::model::Guide>,
    pub marked_guide: Option<document::model::Guide>,
    /// Nothing is selected, not even an item: no page has the blue edge.
    pub nothing_current: bool,
    /// Where the mouse is (window pixels), marked on the rulers.
    pub pointer: Option<(f64, f64)>,
    /// Where the rulers start from the window's top (window pixels; the new
    /// window has its toolbar above them), and their colors (background,
    /// ink; None = the dark ones).
    pub ruler_top: f64,
    /// Where the left ruler starts from the window's left (a panel may be there).
    pub ruler_left: f64,
    pub ruler_colors: Option<(ui::Rgba, ui::Rgba)>,
    /// A guide being moved (page index, place in its list): not drawn at its
    /// old place (the preview shows it where it goes).
    pub moving_guide: Option<(usize, usize)>,
    /// Diagonal snap lines (red), from point to point in the current page's points.
    pub slant_marks: Vec<((f64, f64), (f64, f64))>,
    /// Typing: the marks in each text frame showing the edited text.
    pub text: Vec<TextMarks>,
    /// Text frames' link marks (Step 22): the middle, in the current page's
    /// points, and what it shows.
    pub link_marks: Vec<(f64, f64, LinkSign)>,
    /// Lines between linked frames (current page's points).
    pub link_lines: Vec<((f64, f64), (f64, f64))>,
    /// The space an object keeps free of text: a dashed line around it.
    pub wrap_outlines: Vec<Vec<(f64, f64)>>,
    /// Spacing handles in the current page's points: the gap's area, whether
    /// the mouse is on it (it is then filled), and whether the gap is
    /// measured left-right (its mark is an upright bar).
    pub spacing: Vec<([f64; 4], bool, bool)>,
    /// The window's own controls (toolbar, status line), drawn last, in
    /// window pixels.
    pub ui: Vec<ui::UiItem>,
}

/// What a text frame's link mark shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkSign {
    /// Nothing: the text ends here.
    Empty,
    /// It goes on in another frame.
    Arrow,
    /// Red: there is more text than fits.
    TooLong,
}

/// The side of a link mark, in window pixels.
pub const LINK_MARK_PX: f64 = 13.0;

/// The marks of typing in one text frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextMarks {
    /// Where its page lies, from the current page (points).
    pub offset: (f64, f64),
    /// A turned frame: its matrix (points), which turns the marks with it.
    pub turn: Option<kurbo::Affine>,
    /// The selected text's highlight boxes (left, top, right, bottom) and the
    /// cursor (x, top, bottom), in its page's points.
    pub selection: Vec<[f64; 4]>,
    pub caret: Option<(f64, f64, f64)>,
    /// Half-typed letters (input method): a line under them, (left, right,
    /// baseline y).
    pub underlines: Vec<(f64, f64, f64)>,
}

/// How strong a 1-pixel screen line is drawn so it never looks heavier than
/// 0.35 mm on the paper (`scale`: real pixels per point; `width`: the line
/// in real pixels). 1 = full strength.
fn line_strength(scale: f64, width: f64) -> f32 {
    let max = Length::from_mm(PAGE_EDGE_MAX_MM).to_pt() * scale;
    (max / width).clamp(0.0, 1.0) as f32
}

/// The rulers' thickness, in window pixels.
pub const RULER_PX: f64 = 20.0;
/// Dark rulers, like the dark canvas around the pages.
const RULER_BACK: AlphaColor<Srgb> = AlphaColor::from_rgb8(34, 34, 34);
const RULER_INK: AlphaColor<Srgb> = AlphaColor::from_rgb8(190, 190, 190);

/// The ticks of a ruler: positions in pixels from `from` to `to`, for a ruler
/// whose 0 is at pixel `origin`, with `per_unit` pixels per unit of length.
/// Big ticks (with their value) are at least `min_gap` pixels apart, on
/// 1, 2 or 5 times a power of ten units; small ticks divide them.
/// Returns (pixel, is big, value).
pub fn ruler_ticks(origin: f64, per_unit: f64, from: f64, to: f64, min_gap: f64) -> Vec<(f64, bool, f64)> {
    if per_unit <= 0.0 || !per_unit.is_finite() {
        return Vec::new();
    }
    // The smallest 1-2-5 step whose ticks are min_gap apart.
    let mut step = 10f64.powf((min_gap / per_unit).log10().floor());
    for k in [1.0, 2.0, 5.0, 10.0] {
        if step * k * per_unit >= min_gap {
            step *= k;
            break;
        }
    }
    // Small ticks: tenths, fifths or halves, at least 4 pixels apart.
    let subdivisions = [10.0, 5.0, 2.0, 1.0].into_iter().find(|n| step / n * per_unit >= 4.0).unwrap_or(1.0);
    let small = step / subdivisions;
    let first = ((from - origin) / per_unit / small).floor() as i64;
    let last = ((to - origin) / per_unit / small).ceil() as i64;
    (first..=last)
        .map(|k| {
            let value = k as f64 * small;
            let big = k.rem_euclid(subdivisions as i64) == 0;
            (origin + value * per_unit, big, value)
        })
        .collect()
}

/// Which layout aids are shown (View menu). They never print.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AidsShown {
    /// Margins with their columns and rows (magenta).
    pub margins: bool,
    /// The bleed (orange).
    pub bleed: bool,
    /// Guides (cyan).
    pub guides: bool,
}

/// Resize handles: squares of this many window pixels.
const HANDLE_PX: f64 = 7.0;
/// Number labels (distances): Source Sans 3 at this size (window pixels) and weight.
const LABEL_TEXT: (f64, u16) = (13.0, 600);
/// The rulers' numbers.
const RULER_TEXT: (f64, u16) = (11.0, 400);

/// A colored box with the text in white, centered on (cx, cy) in real pixels.
fn draw_label(ctx: &mut RenderContext, cx: f64, cy: f64, text: &str, color: AlphaColor<Srgb>, pixel_factor: f64) {
    let path = ui::number_path(text, LABEL_TEXT.0, LABEL_TEXT.1, pixel_factor);
    let ink = kurbo::Shape::bounding_box(&path);
    let pad = 3.0 * pixel_factor;
    // Moved by whole pixels, so the letters stay as sharp as they were made.
    let by = kurbo::Vec2::new((cx - ink.center().x).round(), (cy - ink.center().y).round());
    let area = (ink + by).inflate(pad, pad);
    ctx.set_paint(color);
    ctx.fill_rect(&Rect::new(area.x0.round(), area.y0.round(), area.x1.round(), area.y1.round()));
    ctx.set_paint(PAPER);
    ui::fill_text(ctx, &(kurbo::Affine::translate(by) * path), pixel_factor);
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

    /// Fit a box (in points: left, top, right, bottom) into a window area of
    /// the given size, keeping its proportions.
    pub fn fit_box(area_width: f64, area_height: f64, b: [f64; 4]) -> Self {
        let (w, h) = ((b[2] - b[0]).max(1e-9), (b[3] - b[1]).max(1e-9));
        let margin = 24.0;
        let scale = ((area_width - 2.0 * margin) / w)
            .min((area_height - 2.0 * margin) / h)
            .max(0.01);
        View {
            scale,
            left: (area_width - w * scale) / 2.0 - b[0] * scale,
            top: (area_height - h * scale) / 2.0 - b[1] * scale,
        }
    }

    /// The view of something whose origin sits at (x, y) points in this view's
    /// positions (for example one page on the canvas).
    pub fn shifted(&self, x: f64, y: f64) -> View {
        View {
            scale: self.scale,
            left: self.left + x * self.scale,
            top: self.top + y * self.scale,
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
    /// The view of the window's last picture, and whether it had moved.
    last_view: Option<View>,
    moving: bool,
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
        let mut doc = Document::new();
        doc.page_size = page.size();
        doc.pages.push(page.clone());
        // On the canvas the page sits left of the middle; put it back at the view's origin.
        let (x, y) = document::pages::canvas_positions(&doc)[0];
        let view = view.shifted(-x.to_pt(), -y.to_pt());
        self.render_document(&doc, 0, overlay, view, pixel_factor, width, height)
    }

    /// Draw all pages of `doc` in their places on the canvas
    /// (`document::pages::canvas_positions`), as seen through `view` (canvas
    /// positions in points). The overlay belongs to page `current` (its
    /// positions are that page's). Returns the pixels like `render`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_document(
        &mut self,
        doc: &Document,
        current: usize,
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
        self.start(width, height);
        let context = self.context.as_mut().expect("just started");
        fill_background(context);
        draw_active_item(context, doc, current, overlay, &view, pixel_factor);
        draw_over(context, doc, current, overlay, &view, pixel_factor);
        self.finish()
    }

    /// `render_document` with every item of the file (`document::items`): the
    /// others below the active one, loose objects over all pages. (Each is
    /// made active for a moment; the document is the same afterwards.)
    #[allow(clippy::too_many_arguments)]
    pub fn render_project(&mut self, doc: &mut Document, current: usize, overlay: &Overlay, view: View, pixel_factor: f64, width: u16, height: u16) -> &[u8] {
        let motion = match self.last_view {
            Some(v) if v.scale != view.scale => small_text::Motion::Zoom,
            Some(v) if v != view => small_text::Motion::Scroll,
            _ => small_text::Motion::Still,
        };
        self.last_view = Some(view);
        small_text::for_the_window(motion, || self.draw_project(doc, current, overlay, view, pixel_factor, width, height));
        self.moving = motion != small_text::Motion::Still;
        self.pixmap.as_ref().filter(|_| width > 0 && height > 0).map_or(&[], |p| p.data_as_u8_slice())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_project(&mut self, doc: &mut Document, current: usize, overlay: &Overlay, view: View, pixel_factor: f64, width: u16, height: u16) {
        if width == 0 || height == 0 || doc.item_count() == 1 || doc.editing.is_some() {
            self.render_document(doc, current, overlay, view, pixel_factor, width, height);
            return;
        }
        let view = view.in_real_pixels(pixel_factor);
        self.start(width, height);
        let context = self.context.as_mut().expect("just started");
        fill_background(context);
        let home = doc.place;
        let plain = Overlay { aids: overlay.aids, clip_content: overlay.clip_content, ..Overlay::default() };
        let loose = document::items::loose_index(doc).filter(|&i| i != home);
        for item in (0..doc.item_count()).filter(|&i| i != home && Some(i) != loose) {
            doc.activate(item);
            draw_active_item(context, doc, usize::MAX, &plain, &view, pixel_factor);
        }
        doc.activate(home);
        draw_active_item(context, doc, current, overlay, &view, pixel_factor);
        if let Some(item) = loose {
            doc.activate(item);
            draw_active_item(context, doc, usize::MAX, &plain, &view, pixel_factor);
            doc.activate(home);
        }
        draw_over(context, doc, current, overlay, &view, pixel_factor);
        self.finish();
    }

    /// The last picture was drawn quickly because the view was moving: draw
    /// it once more when it has come to rest.
    pub fn moving(&self) -> bool {
        self.moving
    }

    /// Ready for a picture of this size (working memory is reused).
    fn start(&mut self, width: u16, height: u16) {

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
        self.context.get_or_insert_with(|| RenderContext::new_with(width, height, RenderSettings::default()));
    }

    /// The pixels of what was drawn.
    fn finish(&mut self) -> &[u8] {
        let context = self.context.as_mut().expect("started");
        context.flush();
        let (width, height) = (context.width(), context.height());
        let pixmap = self.pixmap.get_or_insert_with(|| Pixmap::new(width, height));
        let resources = self.resources.get_or_insert_with(Resources::new);
        context.render(&mut *pixmap, resources);
        pixmap.data_as_u8_slice()
    }
}

fn fill_background(ctx: &mut RenderContext) {
    ctx.set_paint(BACKGROUND);
    ctx.fill_rect(&Rect::new(0.0, 0.0, ctx.width() as f64, ctx.height() as f64));
}

/// The active item's pages with their edges and layout aids (loose objects:
/// just the objects, and not at all while only what prints is shown).
fn draw_active_item(ctx: &mut RenderContext, doc: &Document, current: usize, overlay: &Overlay, view: &View, pixel_factor: f64) {
    if doc.item.loose && overlay.clip_content {
        return;
    }
    draw_pages(ctx, doc, current, overlay, view);
    if !doc.item.loose {
        draw_page_edges(ctx, doc, if overlay.nothing_current { usize::MAX } else { current }, view, pixel_factor);
        draw_aids(ctx, doc, overlay.aids, overlay.moving_guide, view, pixel_factor);
    }
}

/// Everything over the pages: previews, marks, rulers, the window's controls.
fn draw_over(context: &mut RenderContext, doc: &Document, current: usize, overlay: &Overlay, view: &View, pixel_factor: f64) {
        let (view, width, height) = (*view, context.width(), context.height());
        let positions = document::pages::canvas_positions(doc);
        // Guides across the whole canvas.
        let on_canvas = doc.canvas_guides.iter().enumerate().filter(|(i, _)| overlay.aids.guides && Some(*i) != overlay.moving_canvas_guide).map(|(_, g)| g);
        let across = pixel_factor.round().max(1.0);
        context.set_paint(GUIDE_COLOR);
        for g in on_canvas.chain(&overlay.canvas_guide_preview).chain(&overlay.marked_canvas_guide) {
            if Some(g) == overlay.marked_canvas_guide.as_ref() {
                context.set_paint(SELECTION_BLUE);
            }
            let r = if g.vertical {
                let x = (view.left + g.at.to_pt() * view.scale).round();
                Rect::new(x, 0.0, x + across, height as f64)
            } else {
                let y = (view.top + g.at.to_pt() * view.scale).round();
                Rect::new(0.0, y, width as f64, y + across)
            };
            context.fill_rect(&r);
        }
        let page_view = positions
            .get(current)
            .map_or(view, |(x, y)| view.shifted(x.to_pt(), y.to_pt()));
        if let Some(kind) = &overlay.preview {
            draw_kind(context, doc, kind, &page_view);
        }
        if let Some(kind) = &overlay.picture_ghost {
            draw_picture_ghost(context, doc, kind, &page_view, (width as f64, height as f64));
        }
        if let Some(guide) = overlay.guide_preview {
            draw_guide_preview(context, doc, current, &guide, &page_view, GUIDE_COLOR, pixel_factor);
        }
        if let Some(guide) = overlay.marked_guide {
            draw_guide_preview(context, doc, current, &guide, &page_view, SELECTION_BLUE, pixel_factor);
        }
        draw_overlay(context, overlay, &page_view, pixel_factor);
        if overlay.rulers {
            let (back, ink) = overlay.ruler_colors.map_or((RULER_BACK, RULER_INK), |(b, i)| (b.paint(), i.paint()));
            draw_rulers(context, doc, &page_view, overlay.pointer, (overlay.ruler_left * pixel_factor, overlay.ruler_top * pixel_factor), (back, ink), pixel_factor);
        }
        ui::draw(context, doc, &overlay.ui, pixel_factor);
}

/// Objects on their own (no paper, no aids), for the clipboard picture:
/// the box `b` (points from the page's top-left: left, top, right, bottom)
/// drawn at `scale` pixels per point, see-through around them. Returns the
/// width, height and pixels (red, green, blue, alpha; NOT multiplied by
/// alpha, ready for PNG). The document gives the fonts.
pub fn render_objects(doc: &Document, objects: &[Object], b: [f64; 4], scale: f64) -> (u32, u32, Vec<u8>) {
    let w = ((b[2] - b[0]) * scale).ceil().clamp(1.0, 8000.0) as u16;
    let h = ((b[3] - b[1]) * scale).ceil().clamp(1.0, 8000.0) as u16;
    let mut ctx = RenderContext::new_with(w, h, RenderSettings::default());
    let view = View { scale, left: -b[0] * scale, top: -b[1] * scale };
    // Pictures complete (read now, not in the background).
    PICTURES_NOW.with(|n| n.set(true));
    draw_objects(&mut ctx, doc, objects, &view);
    PICTURES_NOW.with(|n| n.set(false));
    ctx.flush();
    let mut pixmap = Pixmap::new(w, h);
    ctx.render(&mut pixmap, &mut Resources::new());
    let mut data = pixmap.data_as_u8_slice().to_vec();
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    (w as u32, h as u32, data)
}

/// The largest picture side `render_page` makes (pixels).
pub const MAX_EXPORT_SIDE: u32 = 16000;

/// A page as a picture (Step 18a): `scale` pixels per point, white paper
/// (or see-through), its objects cut at the page edges; with facing pages
/// the other page's objects that reach onto it too (as in the PDF). Returns
/// the size and the pixels (red, green, blue, alpha; see-through not
/// multiplied in). None when it would be bigger than `MAX_EXPORT_SIDE`.
pub fn render_page(doc: &Document, index: usize, scale: f64, see_through: bool) -> Option<(u32, u32, Vec<u8>)> {
    let page = doc.pages.get(index)?;
    let (w, h) = export_size(page.width.to_pt(), page.height.to_pt(), scale)?;
    let mut ctx = RenderContext::new_with(w as u16, h as u16, RenderSettings::default());
    if !see_through {
        ctx.set_paint(PAPER);
        ctx.fill_rect(&kurbo::Rect::new(0.0, 0.0, w as f64, h as f64));
    }
    PICTURES_NOW.with(|n| n.set(true));
    let own = View { scale, left: 0.0, top: 0.0 };
    let partner = document::pages::partner(doc, index);
    let left_page = document::pages::side(doc, index) == document::pages::Side::Left;
    // Master objects first (Step 21), the spread's left page's below.
    if let (Some((other, dx)), false) = (partner, left_page) {
        document::text::on_page_at(doc, other, || draw_objects(&mut ctx, doc, &doc.master_objects(other), &View { scale, left: dx.to_pt() * scale, top: 0.0 }));
    }
    document::text::on_page_at(doc, index, || draw_objects(&mut ctx, doc, &doc.master_objects(index), &own));
    if let (Some((other, dx)), true) = (partner, left_page) {
        document::text::on_page_at(doc, other, || draw_objects(&mut ctx, doc, &doc.master_objects(other), &View { scale, left: dx.to_pt() * scale, top: 0.0 }));
    }
    if let (Some((other, _)), false) = (partner, left_page) {
        let dx = partner.map_or(0.0, |p| p.1.to_pt());
        document::text::on_page_at(doc, other, || draw_objects(&mut ctx, doc, &doc.pages[other].objects, &View { scale, left: dx * scale, top: 0.0 }));
    }
    document::text::on_page_at(doc, index, || draw_objects(&mut ctx, doc, &page.objects, &own));
    if let (Some((other, dx)), true) = (partner, left_page) {
        document::text::on_page_at(doc, other, || draw_objects(&mut ctx, doc, &doc.pages[other].objects, &View { scale, left: dx.to_pt() * scale, top: 0.0 }));
    }
    PICTURES_NOW.with(|n| n.set(false));
    Some((w, h, finish_export(ctx, w, h)))
}

/// Objects alone as a picture (Step 18a): the box `b` (points: left, top,
/// right, bottom) at `scale` pixels per point, on white paper or
/// see-through. None when bigger than `MAX_EXPORT_SIDE`.
pub fn render_selection(doc: &Document, objects: &[Object], b: [f64; 4], scale: f64, see_through: bool) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h) = export_size(b[2] - b[0], b[3] - b[1], scale)?;
    let mut ctx = RenderContext::new_with(w as u16, h as u16, RenderSettings::default());
    if !see_through {
        ctx.set_paint(PAPER);
        ctx.fill_rect(&kurbo::Rect::new(0.0, 0.0, w as f64, h as f64));
    }
    PICTURES_NOW.with(|n| n.set(true));
    draw_objects(&mut ctx, doc, objects, &View { scale, left: -b[0] * scale, top: -b[1] * scale });
    PICTURES_NOW.with(|n| n.set(false));
    Some((w, h, finish_export(ctx, w, h)))
}

/// The pixel size of an area (points) at `scale` pixels per point: whole
/// pixels, rounded (an A4 page at 300 ppi = 2480 x 3508); None when too big.
pub fn export_size(width: f64, height: f64, scale: f64) -> Option<(u32, u32)> {
    let px = |v: f64| (v * scale).round().max(1.0);
    let (w, h) = (px(width), px(height));
    (w <= MAX_EXPORT_SIDE as f64 && h <= MAX_EXPORT_SIDE as f64).then_some((w as u32, h as u32))
}

fn finish_export(mut ctx: RenderContext, w: u32, h: u32) -> Vec<u8> {
    ctx.flush();
    let mut pixmap = Pixmap::new(w as u16, h as u16);
    ctx.render(&mut pixmap, &mut Resources::new());
    let mut data = pixmap.data_as_u8_slice().to_vec();
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    data
}

/// The mouse pointer for turning (Step 16b): a curved double arrow round
/// the corner, black with a white edge. `corner` 0 top-left, 1 top-right,
/// 2 bottom-right, 3 bottom-left (where the arrow sits round the shape);
/// `scale` = real pixels per window pixel. Returns the size (square) and the
/// pixels (red, green, blue, alpha, not multiplied by alpha); the hot spot is
/// the middle.
pub fn rotate_cursor(corner: u8, scale: f64) -> (u16, Vec<u8>) {
    let size = (24.0 * scale).round().clamp(16.0, 96.0) as u16;
    let s = size as f64 / 24.0;
    // Drawn for the top-left corner on a 24 x 24 grid, then turned.
    let mut arrow = BezPath::new();
    let arc = kurbo::Arc::new((16.0, 16.0), (8.0, 8.0), std::f64::consts::PI, std::f64::consts::FRAC_PI_2, 0.0);
    arrow.extend(kurbo::Shape::path_elements(&arc, 0.05));
    let mut heads = BezPath::new();
    // Arrowheads at both ends, pointing along the arc.
    heads.move_to((8.0, 21.0));
    heads.line_to((4.5, 16.0));
    heads.line_to((11.5, 16.0));
    heads.close_path();
    heads.move_to((21.0, 8.0));
    heads.line_to((16.0, 4.5));
    heads.line_to((16.0, 11.5));
    heads.close_path();
    let turn = kurbo::Affine::translate((12.0, 12.0)) * kurbo::Affine::rotate(std::f64::consts::FRAC_PI_2 * corner as f64) * kurbo::Affine::translate((-12.0, -12.0));
    let place = kurbo::Affine::scale(s) * turn;
    let mut ctx = RenderContext::new_with(size, size, RenderSettings::default());
    let white = AlphaColor::from_rgb8(255, 255, 255);
    let black = AlphaColor::from_rgb8(0, 0, 0);
    ctx.set_paint(white);
    ctx.set_stroke(kurbo::Stroke::new(4.0 * s).with_join(Join::Round));
    ctx.stroke_path(&(place * arrow.clone()));
    ctx.stroke_path(&(place * heads.clone()));
    ctx.set_paint(black);
    ctx.set_stroke(kurbo::Stroke::new(1.8 * s));
    ctx.stroke_path(&(place * arrow));
    ctx.set_fill_rule(Fill::NonZero);
    ctx.fill_path(&(place * heads));
    ctx.flush();
    let mut pixmap = Pixmap::new(size, size);
    ctx.render(&mut pixmap, &mut Resources::new());
    let mut data = pixmap.data_as_u8_slice().to_vec();
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    (size, data)
}

/// A box in points as a window rectangle.
fn window_rect(view: &View, b: [f64; 4]) -> Rect {
    Rect::new(
        view.left + b[0] * view.scale,
        view.top + b[1] * view.scale,
        view.left + b[2] * view.scale,
        view.top + b[3] * view.scale,
    )
}

/// The gray, then spread by spread: the paper of its pages, then their
/// objects (the left page's below the right page's). Parts of objects that
/// stick out of their spread show on the gray but hide behind other pages
/// (only the spread's own pages print them).
fn draw_pages(ctx: &mut RenderContext, doc: &Document, current: usize, overlay: &Overlay, view: &View) {
    let screen = Rect::new(0.0, 0.0, ctx.width() as f64, ctx.height() as f64);
    let positions = document::pages::canvas_positions(doc);
    let page_box = |i: usize| {
        let (x, y) = positions[i];
        let page = &doc.pages[i];
        [x.to_pt(), y.to_pt(), (x + page.width).to_pt(), (y + page.height).to_pt()]
    };
    let union = |a: [f64; 4], b: [f64; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
    let overlaps = |r: &Rect| r.x0 < screen.x1 && r.x1 > screen.x0 && r.y0 < screen.y1 && r.y1 > screen.y0;
    let visible_pages: Vec<usize> = (0..doc.pages.len())
        .filter(|&i| overlaps(&window_rect(view, page_box(i))))
        .collect();

    for spread in document::pages::spreads(doc) {
        let paper = spread.iter().map(|&i| page_box(i)).reduce(union).expect("a spread has pages");
        // Everything the spread's objects paint, in canvas points.
        let mut extent = paper;
        for &i in &spread {
            let (x, y) = positions[i];
            if let Some(b) = document::bounds::bounds_of_all(doc.pages[i].objects.iter()) {
                extent = union(extent, [
                    (x + b.left).to_pt() - 1.0,
                    (y + b.top).to_pt() - 1.0,
                    (x + b.right).to_pt() + 1.0,
                    (y + b.bottom).to_pt() + 1.0,
                ]);
            }
        }
        // Text too long for its frame hangs out below it, also when the page
        // is out of view (only looked at for the page in use: asking every
        // text of a big document would take too long).
        if spread.contains(&current) && !overlaps(&window_rect(view, extent)) {
            let y = positions[current].1.to_pt();
            document::model::for_each_object(&doc.pages[current].objects, &mut |o| {
                if let ObjectKind::Text(t) = &o.kind {
                    let height = document::text::on_page_at(doc, current, || document::text::layout(doc, t)).height as f64;
                    extent[3] = extent[3].max(y + t.y.to_pt() + height);
                }
            });
        }
        if !overlaps(&window_rect(view, extent)) {
            continue;
        }
        // The spread's paper as ONE shape: two separate fills would let a
        // little gray show through where the pages meet inside a pixel.
        let mut paper_path = BezPath::new();
        for &i in &spread {
            add_rect(&mut paper_path, window_rect(view, page_box(i)), false);
        }
        if !doc.item.loose {
            ctx.set_fill_rule(Fill::NonZero);
            ctx.set_paint(PAPER);
            ctx.set_aliasing_threshold(WHOLE_PIXEL_RULE);
            ctx.fill_path(&paper_path);
            ctx.set_aliasing_threshold(None);
        }
        draw_spread_masters(ctx, doc, &spread, &positions, view, &paper_path);
        let sticks_out = extent != paper;
        for &i in &spread {
            let page_view = view.shifted(positions[i].0.to_pt(), positions[i].1.to_pt());
            // Hide behind the other visible pages: clip to the screen minus them.
            let others: Vec<usize> = visible_pages.iter().copied().filter(|j| !spread.contains(j)).collect();
            if overlay.dragging && i == current {
                continue; // drawn last, over everything
            }
            if overlay.clip_content {
                // Only the spread's own pages show the objects, as they print.
                let mut path = BezPath::new();
                for &j in &spread {
                    let r = window_rect(view, page_box(j));
                    path.move_to((r.x0, r.y0));
                    path.line_to((r.x1, r.y0));
                    path.line_to((r.x1, r.y1));
                    path.line_to((r.x0, r.y1));
                    path.close_path();
                }
                ctx.set_fill_rule(Fill::NonZero);
                ctx.set_aliasing_threshold(WHOLE_PIXEL_RULE);
                ctx.push_clip_layer(&path);
                ctx.set_aliasing_threshold(None);
                draw_page_objects(ctx, doc, i, current, overlay, &page_view);
                ctx.pop_layer();
                continue;
            }
            let clip = sticks_out && !others.is_empty();
            if clip {
                // The screen one way round, the pages the other way: their
                // insides add up to zero, so they are holes.
                let mut path = BezPath::new();
                let mut add = |r: Rect, reverse: bool| {
                    let mut corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)];
                    if reverse {
                        corners.reverse();
                    }
                    path.move_to(corners[0]);
                    for c in &corners[1..] {
                        path.line_to(*c);
                    }
                    path.close_path();
                };
                add(screen, false);
                for j in others {
                    add(window_rect(view, page_box(j)), true);
                }
                ctx.set_fill_rule(Fill::NonZero);
                ctx.set_aliasing_threshold(WHOLE_PIXEL_RULE);
                ctx.push_clip_layer(&path);
                ctx.set_aliasing_threshold(None);
            }
            draw_page_objects(ctx, doc, i, current, overlay, &page_view);
            if clip {
                ctx.pop_layer();
            }
        }
    }
    if overlay.dragging && current < doc.pages.len() {
        let (x, y) = positions[current];
        draw_page_objects(ctx, doc, current, current, overlay, &view.shifted(x.to_pt(), y.to_pt()));
    }
}

/// A rectangle added to a path; `reverse` winds it the other way (a hole).
fn add_rect(path: &mut BezPath, r: Rect, reverse: bool) {
    let mut corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)];
    if reverse {
        corners.reverse();
    }
    path.move_to(corners[0]);
    for c in &corners[1..] {
        path.line_to(*c);
    }
    path.close_path();
}

/// The page edge line is at most this thick on the paper (at low zoom one
/// pixel would be more).
const PAGE_EDGE_MAX_MM: f64 = 0.35;

/// A line around each spread (or single page), from the page edge outwards:
/// never over the page, no gap, and not between the two pages of a spread.
/// Always one window pixel wide, by the same whole-pixel rule as the paper
/// (crisp, touching the paper). Where one pixel is more than 0.35 mm on the
/// paper (low zoom), the line is made lighter in proportion, so it never
/// looks heavier than 0.35 mm.
/// The current page (or its spread) gets the line in the selection blue, at
/// full strength, like the selection box.
fn draw_page_edges(ctx: &mut RenderContext, doc: &Document, current: usize, view: &View, pixel_factor: f64) {
    let width = pixel_factor;
    let strength = line_strength(view.scale, width);
    let screen = Rect::new(0.0, 0.0, ctx.width() as f64, ctx.height() as f64);
    let positions = document::pages::canvas_positions(doc);
    for spread in document::pages::spreads(doc) {
        let pages: Vec<Rect> = spread
            .iter()
            .map(|&i| {
                let (x, y) = positions[i];
                let page = &doc.pages[i];
                window_rect(view, [x.to_pt(), y.to_pt(), (x + page.width).to_pt(), (y + page.height).to_pt()])
            })
            .collect();
        let visible = pages.iter().any(|r| {
            r.x1 + width > screen.x0 && r.x0 - width < screen.x1 && r.y1 + width > screen.y0 && r.y0 - width < screen.y1
        });
        if !visible {
            continue;
        }
        // Clip: the screen with the spread's pages cut out (one path, so the
        // spine leaves no trace).
        let mut clip = BezPath::new();
        add_rect(&mut clip, screen.inflate(width, width), false);
        for r in &pages {
            add_rect(&mut clip, *r, true);
        }
        ctx.set_fill_rule(Fill::NonZero);
        ctx.set_aliasing_threshold(WHOLE_PIXEL_RULE);
        ctx.push_clip_layer(&clip);
        let mut band = BezPath::new();
        for r in &pages {
            add_rect(&mut band, r.inflate(width, width), false);
        }
        if spread.contains(&current) {
            ctx.set_paint(SELECTION_BLUE);
        } else {
            ctx.set_paint(PAGE_EDGE.multiply_alpha(strength));
        }
        ctx.fill_path(&band);
        ctx.set_aliasing_threshold(None);
        ctx.pop_layer();
    }
}

/// Margins (with columns and rows), bleed and guides of every visible page,
/// as crisp lines one window pixel wide, over the objects (screen only).
/// Like the page edge, a line is one crisp pixel but made lighter when a pixel
/// is more than 0.35 mm on the paper. `moving`: a guide being moved (hidden).
fn draw_aids(ctx: &mut RenderContext, doc: &Document, shown: AidsShown, moving: Option<(usize, usize)>, view: &View, pixel_factor: f64) {
    if shown == AidsShown::default() {
        return;
    }
    let width = pixel_factor.round().max(1.0);
    let strength = line_strength(view.scale, width);
    let offset = if width as i64 % 2 == 1 { 0.5 } else { 0.0 };
    let snap = |v: f64| (v - offset).round() + offset;
    let (w, h) = (ctx.width() as f64, ctx.height() as f64);
    ctx.set_stroke(kurbo::Stroke::new(width));
    let positions = document::pages::canvas_positions(doc);
    // A line between two page points (x0, y0) - (x1, y1) of the page at (px, py).
    let line = |ctx: &mut RenderContext, px: f64, py: f64, a: (Length, Length), b: (Length, Length)| {
        let to = |p: (Length, Length)| {
            (snap(view.left + (px + p.0.to_pt()) * view.scale), snap(view.top + (py + p.1.to_pt()) * view.scale))
        };
        let (a, b) = (to(a), to(b));
        let mut path = BezPath::new();
        path.move_to(a);
        path.line_to(b);
        ctx.stroke_path(&path);
    };
    for (i, (x, y)) in positions.iter().enumerate() {
        let page = &doc.pages[i];
        let (px, py) = (x.to_pt(), y.to_pt());
        // Skip pages far off screen (with room for the bleed).
        let r = window_rect(view, [px - 30.0, py - 30.0, px + page.width.to_pt() + 30.0, py + page.height.to_pt() + 30.0]);
        if r.x1 < 0.0 || r.y1 < 0.0 || r.x0 > w || r.y0 > h {
            continue;
        }
        if shown.bleed {
            ctx.set_paint(BLEED_COLOR.multiply_alpha(strength));
            let b = document::aids::bleed_box(doc, i);
            let sides = document::aids::bleed_sides(doc, i);
            line(ctx, px, py, (b.left, b.top), (b.right, b.top));
            line(ctx, px, py, (b.left, b.bottom), (b.right, b.bottom));
            // No line at the spine (no bleed there).
            if sides.left.units() > 0 {
                line(ctx, px, py, (b.left, b.top), (b.left, b.bottom));
            }
            if sides.right.units() > 0 {
                line(ctx, px, py, (b.right, b.top), (b.right, b.bottom));
            }
        }
        if shown.margins {
            ctx.set_paint(MARGIN_COLOR.multiply_alpha(strength));
            let m = document::aids::margin_box(doc, i);
            for (a, b) in document::aids::columns(doc, i) {
                for at in [a, b] {
                    line(ctx, px, py, (at, m.top), (at, m.bottom));
                }
            }
            for (a, b) in document::aids::rows(doc, i) {
                for at in [a, b] {
                    line(ctx, px, py, (m.left, at), (m.right, at));
                }
            }
        }
        if shown.guides {
            ctx.set_paint(GUIDE_COLOR.multiply_alpha(strength));
            let zero = Length::from_units(0);
            // The guide grid's lines (worked out for the page now).
            for g in document::aids::grid_guides(doc, i) {
                if g.vertical {
                    line(ctx, px, py, (g.at, zero), (g.at, page.height));
                } else {
                    line(ctx, px, py, (zero, g.at), (page.width, g.at));
                }
            }
            let page_view = view.shifted(px, py);
            // The master's own guides (Step 21b): shown, not draggable here.
            for g in document::aids::master_guides(doc, i) {
                if let Some(seg) = document::aids::guide_segment(doc, i, g) {
                    stroke_guide(ctx, &page_view, seg, pixel_factor);
                }
            }
            for (k, g) in page.guides.iter().enumerate() {
                if moving == Some((i, k)) {
                    continue;
                }
                if let Some(seg) = document::aids::guide_segment(doc, i, g) {
                    stroke_guide(ctx, &page_view, seg, pixel_factor);
                }
            }
        }
    }
}

/// A guide line between two page points (in `view`'s page): straight
/// ones on whole pixels (crisp), diagonal ones smooth.
fn stroke_guide(ctx: &mut RenderContext, view: &View, seg: ((f64, f64), (f64, f64)), pixel_factor: f64) {
    let width = pixel_factor.round().max(1.0);
    let offset = if width as i64 % 2 == 1 { 0.5 } else { 0.0 };
    let crisp = |v: f64| (v - offset).round() + offset;
    let to = |p: (f64, f64)| (view.left + p.0 * view.scale, view.top + p.1 * view.scale);
    let (mut a, mut b) = (to(seg.0), to(seg.1));
    if (a.0 - b.0).abs() < 1e-6 {
        a.0 = crisp(a.0);
        b.0 = a.0;
    } else if (a.1 - b.1).abs() < 1e-6 {
        a.1 = crisp(a.1);
        b.1 = a.1;
    }
    ctx.set_stroke(kurbo::Stroke::new(width));
    let mut path = BezPath::new();
    path.move_to(a);
    path.line_to(b);
    ctx.stroke_path(&path);
}

/// A guide being placed or moved (`guide` in the current page's positions):
/// cyan, across the page or spread, like the guides.
fn draw_guide_preview(ctx: &mut RenderContext, doc: &Document, current: usize, guide: &document::model::Guide, view: &View, color: AlphaColor<Srgb>, pixel_factor: f64) {
    let Some(seg) = document::aids::guide_segment(doc, current, guide) else { return };
    let width = pixel_factor.round().max(1.0);
    ctx.set_paint(color.multiply_alpha(line_strength(view.scale, width)));
    stroke_guide(ctx, view, seg, pixel_factor);
}

/// A ruler's number with its top-left corner at (x, y); `upright` turns it to
/// read from bottom to top.
fn draw_ruler_number(ctx: &mut RenderContext, x: f64, y: f64, text: &str, upright: bool, pixel_factor: f64) {
    let path = ui::number_path(text, RULER_TEXT.0, RULER_TEXT.1, pixel_factor);
    let ink = kurbo::Shape::bounding_box(&path);
    let turn = if upright { kurbo::Affine::new([0.0, -1.0, 1.0, 0.0, 0.0, 0.0]) } else { kurbo::Affine::IDENTITY };
    let at = kurbo::Affine::translate((x.round(), y.round()));
    ui::fill_text(ctx, &(at * turn * kurbo::Affine::translate((-ink.x0.round(), -ink.y0.round())) * path), pixel_factor);
}

/// Rulers along the top and left, in the document's unit, with 0 at the
/// current page's top-left (`view` is the current page's view), and the
/// mouse's place marked on both.
#[allow(clippy::too_many_arguments)]
fn draw_rulers(
    ctx: &mut RenderContext,
    doc: &Document,
    view: &View,
    pointer: Option<(f64, f64)>,
    (left, top): (f64, f64),
    (back, ink): (AlphaColor<Srgb>, AlphaColor<Srgb>),
    pixel_factor: f64,
) {
    let (w, h) = (ctx.width() as f64, ctx.height() as f64);
    let size = RULER_PX * pixel_factor;
    ctx.set_paint(back);
    ctx.fill_rect(&Rect::new(left, top, w, top + size));
    ctx.fill_rect(&Rect::new(left, top, left + size, h));
    let unit = doc.unit();
    let per_unit = unit.length(1.0).to_pt() * view.scale;
    let line_w = pixel_factor.round().max(1.0);
    let crisp = |v: f64| v.round() + if line_w as i64 % 2 == 1 { 0.5 } else { 0.0 };
    let label = |v: f64| {
        let t = format!("{:.3}", v);
        let t = t.trim_end_matches('0').trim_end_matches('.').to_string();
        if t == "-0" { "0".to_string() } else { t }
    };
    ctx.set_paint(ink);
    for (x, big, value) in ruler_ticks(view.left, per_unit, left + size, w, 60.0 * pixel_factor) {
        let x = crisp(x);
        ctx.set_stroke(kurbo::Stroke::new(line_w));
        let len = if big { size } else { size * 0.3 };
        let mut path = BezPath::new();
        path.move_to((x, top + size - len));
        path.line_to((x, top + size));
        ctx.stroke_path(&path);
        if big {
            draw_ruler_number(ctx, x + 3.0 * pixel_factor, top + 3.0 * pixel_factor, &label(value), false, pixel_factor);
        }
    }
    for (y, big, value) in ruler_ticks(view.top, per_unit, top + size, h, 60.0 * pixel_factor) {
        let y = crisp(y);
        ctx.set_stroke(kurbo::Stroke::new(line_w));
        let len = if big { size } else { size * 0.3 };
        let mut path = BezPath::new();
        path.move_to((left + size - len, y));
        path.line_to((left + size, y));
        ctx.stroke_path(&path);
        if big {
            draw_ruler_number(ctx, left + 3.0 * pixel_factor, y - 3.0 * pixel_factor, &label(value), true, pixel_factor);
        }
    }
    // The corner, and the rulers' inner edges.
    ctx.set_paint(back);
    ctx.fill_rect(&Rect::new(left, top, left + size, top + size));
    ctx.set_paint(ink);
    ctx.set_stroke(kurbo::Stroke::new(line_w));
    let mut edges = BezPath::new();
    edges.move_to((crisp(left + size), crisp(top + size)));
    edges.line_to((w, crisp(top + size)));
    edges.move_to((crisp(left + size), crisp(top + size)));
    edges.line_to((crisp(left + size), h));
    ctx.stroke_path(&edges);
    // The mouse's place.
    if let Some((px, py)) = pointer {
        ctx.set_paint(SELECTION_BLUE);
        let (px, py) = (crisp(px * pixel_factor), crisp(py * pixel_factor));
        let mut marks = BezPath::new();
        if px > left + size {
            marks.move_to((px, top));
            marks.line_to((px, top + size));
        }
        if py > top + size {
            marks.move_to((left, py));
            marks.line_to((left + size, py));
        }
        ctx.stroke_path(&marks);
    }
}

/// The master objects of a spread's pages (Step 21), below all the pages'
/// own objects, left page's first, cut to the spread's paper (`paper`, in
/// window pixels): as they print.
fn draw_spread_masters(ctx: &mut RenderContext, doc: &Document, spread: &[usize], positions: &[(Length, Length)], view: &View, paper: &BezPath) {
    if spread.iter().all(|&i| doc.master_objects(i).is_empty()) {
        return;
    }
    ctx.set_fill_rule(Fill::NonZero);
    ctx.set_aliasing_threshold(WHOLE_PIXEL_RULE);
    ctx.push_clip_layer(paper);
    ctx.set_aliasing_threshold(None);
    for &i in spread {
        let page_view = view.shifted(positions[i].0.to_pt(), positions[i].1.to_pt());
        document::text::on_page_at(doc, i, || draw_objects(ctx, doc, &doc.master_objects(i), &page_view));
    }
    ctx.pop_layer();
}

/// The objects of page `i` (the current page's sliding items shifted).
fn draw_page_objects(ctx: &mut RenderContext, doc: &Document, i: usize, current: usize, overlay: &Overlay, view: &View) {
    // Page numbers in the text show this page's number.
    document::text::on_page_at(doc, i, || draw_page_objects_numbered(ctx, doc, i, current, overlay, view));
}

fn draw_page_objects_numbered(ctx: &mut RenderContext, doc: &Document, i: usize, current: usize, overlay: &Overlay, view: &View) {
    if i == current && !overlay.slides.is_empty() {
        // Draw a copy with the sliding objects shifted.
        let mut shifted = doc.pages[i].objects.clone();
        shift_objects(&mut shifted, &overlay.slides);
        draw_objects(ctx, doc, &shifted, view);
    } else {
        draw_objects(ctx, doc, &doc.pages[i].objects, view);
    }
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
    let turned_box = |ctx: &mut RenderContext, corners: &[(f64, f64); 4]| {
        let mut path = BezPath::new();
        for (i, (x, y)) in corners.iter().enumerate() {
            let p = (view.left + x * view.scale, view.top + y * view.scale);
            if i == 0 { path.move_to(p) } else { path.line_to(p) }
        }
        path.close_path();
        ctx.set_paint(SELECTION_BLUE);
        ctx.stroke_path(&path);
    };
    for corners in &overlay.turned_selected {
        turned_box(ctx, corners);
    }
    if let Some(corners) = &overlay.turned_hover {
        turned_box(ctx, corners);
    }
    for marks in &overlay.text {
        draw_text_marks(ctx, marks, &view.shifted(marks.offset.0, marks.offset.1), width);
    }
    // Spacing handles: a short pink bar in the middle of each gap; the gap
    // under the mouse is filled light pink.
    for &(r, hot, upright) in &overlay.spacing {
        let (x0, y0) = (view.left + r[0] * view.scale, view.top + r[1] * view.scale);
        let (x1, y1) = (view.left + r[2] * view.scale, view.top + r[3] * view.scale);
        if hot {
            ctx.set_paint(SPACING_AREA);
            ctx.fill_rect(&Rect::new(x0, y0, x1, y1));
        }
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let half = 7.0 * width;
        let thick = if hot { 2.0 * width } else { width.max(2.0) };
        ctx.set_paint(SPACING_PINK);
        let bar = if upright {
            let h = half.min((y1 - y0) / 2.0);
            Rect::new(cx - thick / 2.0, cy - h, cx + thick / 2.0, cy + h)
        } else {
            let w = half.min((x1 - x0) / 2.0);
            Rect::new(cx - w, cy - thick / 2.0, cx + w, cy + thick / 2.0)
        };
        ctx.fill_rect(&bar);
    }
    ctx.set_paint(SPACING_AREA);
    for (gap, _) in &overlay.equal_gaps {
        let (x0, y0) = (view.left + gap[0] * view.scale, view.top + gap[1] * view.scale);
        ctx.fill_rect(&Rect::new(x0, y0, view.left + gap[2] * view.scale, view.top + gap[3] * view.scale));
    }
    ctx.set_paint(SNAP_RED);
    for &seg in &overlay.slant_marks {
        stroke_guide(ctx, view, seg, pixel_factor);
    }
    ctx.set_stroke(kurbo::Stroke::new(width));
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
        // A turned shape's handles turn with it.
        if overlay.handle_angle != 0.0 {
            let (cx, cy) = (view.left + x * view.scale, view.top + y * view.scale);
            let turn = kurbo::Affine::translate((cx, cy)) * kurbo::Affine::rotate(-overlay.handle_angle.to_radians());
            let square = turn * kurbo::Shape::to_path(&Rect::new(-half, -half, half, half), 0.1);
            ctx.set_paint(PAPER);
            ctx.fill_path(&square);
            ctx.set_paint(SELECTION_BLUE);
            ctx.stroke_path(&square);
            continue;
        }
        let (cx, cy) = (snap(view.left + x * view.scale), snap(view.top + y * view.scale));
        let square = Rect::new(cx - half, cy - half, cx + half, cy + half);
        ctx.set_paint(PAPER);
        ctx.fill_rect(&square);
        ctx.set_paint(SELECTION_BLUE);
        ctx.stroke_rect(&square);
    }
    draw_flow_marks(ctx, overlay, view, pixel_factor, width);
    if let Some(b) = &overlay.hover {
        ctx.set_paint(SELECTION_BLUE);
        ctx.stroke_rect(&to_window(b));
    }
    for (gap, size) in &overlay.equal_gaps {
        let (x, y) = ((gap[0] + gap[2]) / 2.0, (gap[1] + gap[3]) / 2.0);
        draw_label(ctx, view.left + x * view.scale, view.top + y * view.scale, size, SPACING_PINK, pixel_factor);
        ctx.set_stroke(kurbo::Stroke::new(width));
    }
    for (x, y, text) in &overlay.labels {
        draw_label(ctx, view.left + x * view.scale, view.top + y * view.scale, text, SNAP_RED, pixel_factor);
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

/// The marks of typing in one frame (`view`: its page's).
fn draw_text_marks(ctx: &mut RenderContext, marks: &TextMarks, view: &View, width: f64) {
    // A turned text frame: the marks turn with the text.
    if let Some(m) = marks.turn {
        let w = kurbo::Affine::translate((view.left, view.top)) * kurbo::Affine::scale(view.scale);
        ctx.set_transform(w * m * w.inverse());
    }
    // Selected text: light blue over the letters (not pixel-snapped: it
    // follows the letters exactly).
    ctx.set_paint(TEXT_SELECTION);
    for b in &marks.selection {
        let (x0, y0) = (view.left + b[0] * view.scale, view.top + b[1] * view.scale);
        let (x1, y1) = (view.left + b[2] * view.scale, view.top + b[3] * view.scale);
        ctx.fill_rect(&Rect::new(x0, y0, x1, y1));
    }
    // Half-typed letters: underlined, one window pixel thick.
    ctx.set_paint(TEXT_CARET);
    for &(left, right, y) in &marks.underlines {
        let y = (view.top + y * view.scale).round();
        ctx.fill_rect(&Rect::new(view.left + left * view.scale, y, view.left + right * view.scale, y + width));
    }
    // The text cursor: a dark line of whole pixels.
    if let Some((x, top, bottom)) = marks.caret {
        let x = (view.left + x * view.scale).round();
        ctx.set_paint(TEXT_CARET);
        ctx.fill_rect(&Rect::new(x - (width / 2.0).floor(), (view.top + top * view.scale).round(), x - (width / 2.0).floor() + width, (view.top + bottom * view.scale).round()));
    }
    ctx.reset_transform();
}

/// Linked text and text wrap (Step 22): the space round objects (dashed),
/// lines between frames, and the frames' marks.
fn draw_flow_marks(ctx: &mut RenderContext, overlay: &Overlay, view: &View, pixel_factor: f64, width: f64) {
    let at = |p: (f64, f64)| kurbo::Point::new(view.left + p.0 * view.scale, view.top + p.1 * view.scale);
    ctx.set_paint(SELECTION_BLUE);
    let dash = 4.0 * pixel_factor;
    ctx.set_stroke(kurbo::Stroke::new(width).with_dashes(0.0, [dash, dash]));
    for outline in &overlay.wrap_outlines {
        let mut path = BezPath::new();
        for (i, p) in outline.iter().enumerate() {
            if i == 0 { path.move_to(at(*p)) } else { path.line_to(at(*p)) }
        }
        if !path.elements().is_empty() {
            path.close_path();
            ctx.stroke_path(&path);
        }
    }
    ctx.set_stroke(kurbo::Stroke::new(width));
    for &(a, b) in &overlay.link_lines {
        let mut path = BezPath::new();
        path.move_to(at(a));
        path.line_to(at(b));
        ctx.stroke_path(&path);
    }
    let half = (LINK_MARK_PX * pixel_factor / 2.0).round();
    let arm = half * 0.55;
    for &(x, y, sign) in &overlay.link_marks {
        let c = at((x, y));
        let c = kurbo::Point::new(c.x.round() + 0.5, c.y.round() + 0.5);
        let square = Rect::new(c.x - half, c.y - half, c.x + half, c.y + half);
        ctx.set_paint(PAPER);
        ctx.fill_rect(&square);
        ctx.set_paint(if sign == LinkSign::TooLong { SNAP_RED } else { SELECTION_BLUE });
        ctx.stroke_rect(&square);
        let mut path = BezPath::new();
        match sign {
            LinkSign::Empty => {}
            LinkSign::Arrow => {
                path.move_to((c.x - arm, c.y - arm));
                path.line_to((c.x + arm, c.y));
                path.line_to((c.x - arm, c.y + arm));
                path.close_path();
                ctx.fill_path(&path);
            }
            LinkSign::TooLong => {
                path.move_to((c.x - arm, c.y));
                path.line_to((c.x + arm, c.y));
                path.move_to((c.x, c.y - arm));
                path.line_to((c.x, c.y + arm));
                ctx.set_stroke(kurbo::Stroke::new(width * 2.0));
                ctx.stroke_path(&path);
                ctx.set_stroke(kurbo::Stroke::new(width));
            }
        }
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

fn draw_objects(ctx: &mut RenderContext, doc: &Document, objects: &[Object], view: &View) {
    for object in objects.iter().filter(|o| !o.hidden) {
        // A see-through object fades as one piece (Step 17a): drawn into a
        // layer that is then laid on the picture at its opacity.
        if object.faded() {
            ctx.push_opacity_layer(object.alpha());
            draw_kind(ctx, doc, &object.kind, view);
            ctx.pop_layer();
        } else {
            draw_kind(ctx, doc, &object.kind, view);
        }
    }
}

fn draw_kind(ctx: &mut RenderContext, doc: &Document, kind: &ObjectKind, view: &View) {
    // A turned or mirrored shape is drawn upright through a matrix that
    // turns it on the window (text and pictures turn with it).
    if let Some(m) = document::turn::matrix_pt(kind) {
        let w = kurbo::Affine::translate((view.left, view.top)) * kurbo::Affine::scale(view.scale);
        ctx.set_transform(w * m * w.inverse());
        draw_upright(ctx, doc, kind, view);
        ctx.reset_transform();
        return;
    }
    draw_upright(ctx, doc, kind, view);
}

/// A shape drawn from its own upright geometry.
fn draw_upright(ctx: &mut RenderContext, doc: &Document, kind: &ObjectKind, view: &View) {
    match kind {
        ObjectKind::Group(g) => draw_objects(ctx, doc, &g.children, view),
        // A frame: its box, then its contents on top.
        // The box like a rectangle (turned with the frame); the contents
        // carry their own turns.
        ObjectKind::Frame(f) => {
            draw_kind(ctx, doc, &ObjectKind::Rect(f.as_box()), view);
            draw_objects(ctx, doc, &f.children, view);
        }
        ObjectKind::Rect(r) => draw_shape(ctx, doc, kind, &rect_segments(r), &r.style, view),
        ObjectKind::Ellipse(e) => draw_shape(ctx, doc, kind, &ellipse_segments(e), &e.style, view),
        ObjectKind::Path(p) => draw_shape(ctx, doc, kind, &p.segments, &p.style, view),
        ObjectKind::Text(t) => draw_text(ctx, doc, t, view),
    }
}

use document::text::font_bytes;

/// Glyph outlines already read, in points with the baseline at y = 0 (y down):
/// (font key, face, variable settings, glyph, size bits) -> outline.
type OutlineKey = (String, u32, Vec<i16>, u32, u32);

thread_local! {
    static OUTLINES: RefCell<HashMap<OutlineKey, Option<BezPath>>> = RefCell::new(HashMap::new());
}

/// A glyph's outline in points (baseline at y = 0, y down), from the font's
/// true outline: no hinting, so the screen matches the print exactly.
fn glyph_outline(bytes: &[u8], run: &document::text::GlyphRun, glyph: u32) -> Option<BezPath> {
    let key: OutlineKey = (run.font_key.clone(), run.font_index, run.coords.clone(), glyph, run.size.to_bits());
    OUTLINES.with(|cache| {
        if let Some(found) = cache.borrow().get(&key) {
            return found.clone();
        }
        let path = document::text::glyph_outline(bytes, run, glyph);
        let mut cache = cache.borrow_mut();
        if cache.len() > 50_000 {
            cache.clear();
        }
        cache.insert(key, path.clone());
        path
    })
}

/// A text frame: every glyph of its laid-out story, filled from its outline.
fn draw_text(ctx: &mut RenderContext, doc: &Document, frame: &document::text::TextFrame, view: &View) {
    if small_text::draw(ctx, doc, frame, view) {
        return;
    }
    let layout = document::text::layout(doc, frame);
    draw_letters(ctx, doc, &layout, (frame.x.to_pt(), frame.y.to_pt()), view);
}

/// The letters and lines of a text laid out, its frame's corner at (fx, fy)
/// points.
fn draw_letters(ctx: &mut RenderContext, doc: &Document, layout: &document::text::TextLayout, (fx, fy): (f64, f64), view: &View) {
    // Lines above or below the picture are left out: a very long text can
    // spill far out of its frame. (A turned one is drawn whole.)
    let (upright, picture) = (*ctx.transform() == kurbo::Affine::IDENTITY, ctx.height() as f64);
    for run in &layout.runs {
        let room = run.size as f64 * 4.0 * view.scale + 4.0;
        let seen = |g: &(_, f32, f32)| {
            let y = view.top + (fy + g.2 as f64) * view.scale;
            y > -room && y < picture + room
        };
        if upright && !run.glyphs.iter().any(seen) {
            continue;
        }
        let Some(bytes) = font_bytes(doc, &run.font_key) else { continue };
        let mut path = BezPath::new();
        for &(glyph, gx, gy) in &run.glyphs {
            let Some(outline) = glyph_outline(&bytes, run, glyph) else { continue };
            let place = kurbo::Affine::translate((view.left, view.top))
                * kurbo::Affine::scale(view.scale)
                * kurbo::Affine::translate((fx + gx as f64, fy + gy as f64));
            path.extend(place * outline);
        }
        ctx.set_fill_rule(Fill::NonZero);
        ctx.set_paint(color(run.color));
        ctx.fill_path(&path);
    }
    // Underlines and strike-through lines.
    for (r, c) in &layout.lines {
        let place = |x: f32, y: f32| (view.left + (fx + x as f64) * view.scale, view.top + (fy + y as f64) * view.scale);
        let (x0, y0) = place(r[0], r[1]);
        let (x1, y1) = place(r[2], r[3]);
        ctx.set_paint(color(*c));
        ctx.fill_rect(&Rect::new(x0, y0, x1, y1));
    }
}

/// A pixel belongs to a straight-edged area when MORE than half of it is
/// covered (on a 0-255 scale). Two areas that meet inside a pixel then never
/// leave a lighter seam between them: one of them takes the whole pixel.
const WHOLE_PIXEL_RULE: Option<u8> = Some(127);

/// Only straight horizontal and vertical edges (rectangles, frames, pages)?
/// Those are drawn by the whole-pixel rule; curves and slanted edges stay
/// smooth (blended), or they would look like stairs.
fn upright_edges(segments: &[Segment]) -> bool {
    let mut at: Option<Point> = None;
    let mut start: Option<Point> = None;
    for segment in segments {
        match *segment {
            Segment::Move { to } => {
                at = Some(to);
                start = Some(to);
            }
            Segment::Line { to } => {
                let Some(from) = at else { return false };
                if from.x != to.x && from.y != to.y {
                    return false;
                }
                at = Some(to);
            }
            Segment::Curve { .. } => return false,
            Segment::Close => {
                if let (Some(a), Some(b)) = (at, start) {
                    if a.x != b.x && a.y != b.y {
                        return false;
                    }
                }
                at = start;
            }
        }
    }
    true
}

/// Fill, then outline, like the PDF's "fill and stroke" (the outline is drawn on top).
fn draw_shape(ctx: &mut RenderContext, doc: &Document, kind: &ObjectKind, segments: &[Segment], style: &Style, view: &View) {
    let path = bez_path(segments, view);
    if let Some(fill) = style.fill {
        ctx.set_fill_rule(Fill::NonZero);
        ctx.set_paint(color(fill));
        if upright_edges(segments) && document::turn::turn_of(kind).is_upright() {
            ctx.set_aliasing_threshold(WHOLE_PIXEL_RULE);
            ctx.fill_path(&path);
            ctx.set_aliasing_threshold(None);
        } else {
            ctx.fill_path(&path);
        }
    }
    if let Some(fill) = &style.image {
        draw_image(ctx, doc, kind, fill, &path, view);
    }
    if let Some(stroke) = style.stroke {
        match (stroke.sides, document::model::box_corner(kind)) {
            (Some(_), Some(corner)) => draw_sides(ctx, &stroke, corner, segments, &path, view.scale),
            _ => draw_outline(ctx, &stroke, segments, &path, view.scale),
        }
    }
}

/// An outline along the shape (`path` in window pixels, `scale` pixels per
/// point).
fn draw_outline(ctx: &mut RenderContext, stroke: &document::model::Stroke, segments: &[Segment], path: &kurbo::BezPath, scale: f64) {
    let stroke = *stroke;
    ctx.set_stroke(document::geometry::kurbo_stroke(&stroke, segments, scale));
    ctx.set_paint(color(stroke.color));
    // Arrowheads (Step 17c): the line stops under them; each head filled.
    if let Some(arrows) = document::geometry::arrows(&stroke, path, scale) {
        if !arrows.line.elements().is_empty() {
            let line = document::geometry::dash_pieces(&stroke, &arrows.line, scale).unwrap_or(arrows.line);
            ctx.stroke_path(&line);
        }
        ctx.set_fill_rule(Fill::NonZero);
        for head in &arrows.heads {
            ctx.fill_path(head);
        }
        return;
    }
    // Inside / outside (Step 17b): drawn twice as wide and cut by the
    // shape's edge, so exactly the width lies on the chosen side.
    let place = stroke.place_on(segments);
    if place != StrokePlace::Centre && !stroke.dash_pattern().is_empty() {
        // Dashes on an outline lying inside / outside: a line of the
        // normal width along the edge moved by half the width (as the PDF).
        let centred = document::model::Stroke { place: StrokePlace::Centre, ..stroke };
        ctx.set_stroke(document::geometry::kurbo_stroke(&centred, segments, scale));
        let half = stroke.width.to_pt() * scale / 2.0;
        let outward = if place == StrokePlace::Outside { half } else { -half };
        let moved = document::geometry::offset_closed(path, outward, stroke.join);
        ctx.stroke_path(&document::geometry::dash_pieces(&stroke, &moved, scale).unwrap_or(moved));
        return;
    }
    match place {
        // Dashes fitted to the corners are drawn as separate pieces.
        StrokePlace::Centre => match document::geometry::dash_pieces(&stroke, path, scale) {
            Some(pieces) => ctx.stroke_path(&pieces),
            None => ctx.stroke_path(path),
        },
        StrokePlace::Inside => {
            ctx.set_fill_rule(Fill::NonZero);
            ctx.push_clip_layer(path);
            ctx.stroke_path(path);
            ctx.pop_layer();
        }
        StrokePlace::Outside => {
            // Everything but the shape: a huge box with the shape cut out.
            let mut outside = kurbo::Shape::to_path(&kurbo::Rect::new(-1e7, -1e7, 1e7, 1e7), 0.1);
            outside.extend(path.iter());
            ctx.set_fill_rule(Fill::EvenOdd);
            ctx.push_clip_layer(&outside);
            ctx.stroke_path(path);
            ctx.pop_layer();
            ctx.set_fill_rule(Fill::NonZero);
        }
    }
}

/// Outlines on chosen sides of a rectangle or frame (Step 17b): square
/// corners = one band per side (dashed: dashes along each band's middle);
/// rounded or cut corners = the outline at each side's width, cut to that
/// side's wedge.
fn draw_sides(ctx: &mut RenderContext, stroke: &document::model::Stroke, corner: document::model::Corner, segments: &[Segment], path: &kurbo::BezPath, scale: f64) {
    use document::geometry::{side_bands, side_lines, side_wedge};
    use document::model::Stroke;
    let b = kurbo::Shape::bounding_box(path);
    let widths = stroke.side_widths().map(|w| w.map(|w| w.to_pt() * scale));
    let place = stroke.place_on(segments);
    ctx.set_paint(color(stroke.color));
    if corner.is_square() {
        if stroke.dash_pattern().is_empty() {
            ctx.set_fill_rule(Fill::NonZero);
            ctx.fill_path(&side_bands(b, widths, place));
        } else {
            for (line, w) in side_lines(b, widths, place) {
                let one = Stroke { width: Length::from_pt(w / scale), place: StrokePlace::Centre, sides: None, ..*stroke };
                ctx.set_stroke(document::geometry::kurbo_stroke(&one, &[], scale));
                ctx.stroke_path(&document::geometry::dash_pieces(&one, &line, scale).unwrap_or(line));
            }
        }
        return;
    }
    for (i, w) in stroke.side_widths().into_iter().enumerate() {
        let Some(w) = w else { continue };
        let one = Stroke { width: w, sides: None, ..*stroke };
        if let Some(pieces) = document::geometry::side_dash_pieces(&one, path, place, scale, b, i) {
            let centred = Stroke { place: StrokePlace::Centre, ..one };
            ctx.set_stroke(document::geometry::kurbo_stroke(&centred, &[], scale));
            ctx.stroke_path(&pieces);
            continue;
        }
        ctx.set_fill_rule(Fill::NonZero);
        ctx.push_clip_layer(&side_wedge(b, i));
        draw_outline(ctx, &Stroke { width: w, sides: None, ..*stroke }, segments, path, scale);
        ctx.pop_layer();
    }
}

/// Pictures ready for drawing. Each picture is read ONCE (in the
/// background, by `PICTURE_WORKERS` threads) into halved copies: level n is
/// the stored picture halved n times, down to about 64 pixels. The full-size
/// copy (level 0) is kept only while it is needed (zoomed in to the
/// picture's real pixels), because it is by far the biggest. Until a copy is
/// ready, the nearest ready one (or a light gray) is drawn; when it is
/// ready, `on_pictures_ready` asks the window to draw again.
struct Pictures {
    /// key -> copies by level (None = not made).
    ready: HashMap<String, Vec<Option<std::sync::Arc<Pixmap>>>>,
    /// Pictures being read: key -> whether the full-size copy is wanted.
    loading: HashMap<String, bool>,
    /// Pictures that could not be read, and when (tried again after
    /// `RETRY_FAILED`: a drive may come back).
    failed: HashMap<String, std::time::Instant>,
    /// Bytes of all copies kept.
    bytes: usize,
    /// Least recently drawn last: (key) in the order they were drawn.
    used: Vec<String>,
    /// Pictures (and the copy levels) drawn since the last `end_frame`
    /// (Light drops the others).
    seen: std::collections::HashSet<(String, usize)>,
    /// Pictures drawn in the latest finished frame: never dropped to make
    /// room (when the budget is too small for what is on screen, it is
    /// exceeded instead; dropping them made pictures load again endlessly).
    shown: std::collections::HashSet<String>,
}

/// A picture to read: key, picture, its background to take out (with the
/// photo's own key), full-size copy wanted, only this level (Light).
type PictureJob = (String, std::sync::Arc<document::image::ImageData>, Clear, bool, Option<usize>);
type Clear = Option<(String, document::clear::ClearColor)>;

struct PictureQueue {
    jobs: std::sync::Mutex<std::collections::VecDeque<PictureJob>>,
    wake: std::sync::Condvar,
}

static PICTURES: std::sync::Mutex<Option<Pictures>> = std::sync::Mutex::new(None);
static PICTURE_QUEUE: std::sync::OnceLock<PictureQueue> = std::sync::OnceLock::new();
static ON_READY: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

thread_local! {
    /// Read pictures right away instead of in the background (pictures made
    /// for the clipboard and other outputs must be complete).
    static PICTURES_NOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Most bytes of picture copies kept for drawing; beyond it the least
/// recently drawn pictures are dropped (and read again when needed). Set by
/// the window from the memory mode (`set_picture_memory`).
static PICTURE_BUDGET: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1536 << 20);
/// How soon a picture that could not be read is tried again.
const RETRY_FAILED: std::time::Duration = std::time::Duration::from_secs(5);

/// Light memory mode: only the one copy being drawn is kept per picture.
static ONE_COPY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How much memory picture copies may use, and whether each picture keeps
/// only the copy it is drawn with (memory modes, Step 15d-2).
pub fn set_picture_memory(budget: usize, one_copy: bool) {
    PICTURE_BUDGET.store(budget, std::sync::atomic::Ordering::Relaxed);
    ONE_COPY.store(one_copy, std::sync::atomic::Ordering::Relaxed);
    // A smaller budget takes effect at once.
    with_pictures(|p| {
        if one_copy {
            for levels in p.ready.values_mut() {
                let keep = levels.iter().rposition(|l| l.is_some());
                for (i, l) in levels.iter_mut().enumerate() {
                    if Some(i) != keep {
                        *l = None;
                    }
                }
            }
            p.bytes = p.ready.values().flatten().flatten().map(|m| m.width() as usize * m.height() as usize * 4).sum();
        }
        evict(p, None);
    });
}

/// A window picture is finished: in Light memory mode the copies of
/// pictures that were not drawn in it (scrolled away) are dropped.
pub fn end_frame() {
    with_pictures(|p| {
        p.shown = p.seen.iter().map(|(k, _)| k.clone()).collect();
        if one_copy() && !p.seen.is_empty() {
            let seen = std::mem::take(&mut p.seen);
            let mut freed = 0;
            p.ready.retain(|key, levels| {
                for (i, l) in levels.iter_mut().enumerate() {
                    if l.is_some() && !seen.contains(&(key.clone(), i)) {
                        freed += l.as_ref().map_or(0, |m| m.width() as usize * m.height() as usize * 4);
                        *l = None;
                    }
                }
                levels.iter().any(|l| l.is_some())
            });
            p.bytes -= freed;
        }
        p.seen.clear();
    });
}

/// Bytes of picture copies kept now.
pub fn picture_bytes() -> usize {
    with_pictures(|p| p.bytes)
}

fn one_copy() -> bool {
    ONE_COPY.load(std::sync::atomic::Ordering::Relaxed)
}

/// The window asks to be told when a picture is ready (to draw again).
pub fn on_pictures_ready(f: impl Fn() + Send + Sync + 'static) {
    let _ = ON_READY.set(Box::new(f));
}

/// Tells the window that something it waits for is ready.
fn tell_ready() {
    if let Some(f) = ON_READY.get() {
        f();
    }
}

fn with_pictures<T>(f: impl FnOnce(&mut Pictures) -> T) -> T {
    let mut guard = PICTURES.lock().unwrap_or_else(|e| e.into_inner());
    let p = guard.get_or_insert_with(|| Pictures { ready: HashMap::new(), loading: HashMap::new(), failed: Default::default(), bytes: 0, used: Vec::new(), seen: Default::default(), shown: Default::default() });
    f(p)
}

/// Halves straight RGBA pixels (each new pixel = the average of 2 x 2; an
/// odd last row or column is averaged with itself).
pub(crate) fn halve(w: u32, h: u32, px: &[u8]) -> (u32, u32, Vec<u8>) {
    let (w, h) = (w as usize, h as usize);
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        let r0 = &px[(2 * y).min(h - 1) * w * 4..][..w * 4];
        let r1 = &px[(2 * y + 1).min(h - 1) * w * 4..][..w * 4];
        let o = &mut out[y * nw * 4..][..nw * 4];
        for x in 0..nw {
            let (a, b) = ((2 * x).min(w - 1) * 4, (2 * x + 1).min(w - 1) * 4);
            for c in 0..4 {
                let sum = r0[a + c] as u32 + r0[b + c] as u32 + r1[a + c] as u32 + r1[b + c] as u32;
                o[x * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    (nw as u32, nh as u32, out)
}

/// Reads a picture and makes its copies (level 0 only when `full`; with
/// `only`, just that level: Light memory mode).
fn make_copies(photo: &str, data: &document::image::ImageData, clear: &Clear, full: bool, only: Option<usize>) -> Option<Vec<Option<std::sync::Arc<Pixmap>>>> {
    if let Some((photo, clear)) = clear {
        return make_copies("", &document::clear::cleared(photo, data, clear)?, &None, full, only);
    }
    if let Some(level) = only {
        return reduced_copy(photo, data, level);
    }
    let (mut w, mut h, mut px) = data.rgba()?;
    if !photo.is_empty() {
        document::wrap::remember_small(photo, w, h, 4, &px, None);
    }
    let meta = vello_cpu::PixelMetadata { may_have_transparency: data.has_alpha(), alpha_type: vello_cpu::peniko::ImageAlphaType::Alpha };
    let mut levels = Vec::new();
    loop {
        let first = levels.is_empty();
        let fits = w <= u16::MAX as u32 && h <= u16::MAX as u32;
        let next = (w > 64 || h > 64).then(|| halve(w, h, &px));
        let keep = fits
            && match only {
                Some(level) => levels.len() == level || (next.is_none() && levels.len() < level),
                None => full || !first || next.is_none(),
            };
        levels.push(keep.then(|| std::sync::Arc::new(Pixmap::from_parts(std::mem::take(&mut px), w as u16, h as u16, meta))));
        match next {
            Some((nw, nh, npx)) => (w, h, px) = (nw, nh, npx),
            None => break,
        }
    }
    Some(levels)
}

/// Light memory use: only the copy at `level` (the picture halved `level`
/// times, or as small as the halving goes), each of its pixels the average
/// of the block of stored pixels it covers, made straight from the stored
/// pixels (no full-size copy in between).
fn reduced_copy(photo: &str, data: &document::image::ImageData, level: usize) -> Option<Vec<Option<std::sync::Arc<Pixmap>>>> {
    let data = data.in_memory()?;
    let (w, h) = data.raw_size();
    // As far as halving goes (down to about 64 pixels), like `make_copies`.
    let (mut lw, mut lh, mut steps) = (w, h, 0usize);
    while steps < level && (lw > 64 || lh > 64) {
        lw = (lw / 2).max(1);
        lh = (lh / 2).max(1);
        steps += 1;
    }
    let block = 1usize << steps;
    let (ww, hh) = (w as usize, h as usize);
    let mut out = vec![0u8; lw as usize * lh as usize * 4];
    let (channels, pixels, alpha) = data.pixels()?;
    let channels = channels as usize;
    if !photo.is_empty() {
        document::wrap::remember_small(photo, w, h, channels, &pixels, alpha.as_deref());
    }
    for oy in 0..lh as usize {
        for ox in 0..lw as usize {
            let (x0, y0) = (ox * block, oy * block);
            let (x1, y1) = ((x0 + block).min(ww), (y0 + block).min(hh));
            let mut sum = [0u32; 4];
            let mut n = 0u32;
            for y in y0..y1.max(y0 + 1).min(hh) {
                for x in x0..x1.max(x0 + 1).min(ww) {
                    let i = y * ww + x;
                    let a = alpha.as_ref().map_or(255, |a| a[i]) as u32;
                    if channels == 1 {
                        let g = pixels[i] as u32;
                        sum[0] += g;
                        sum[1] += g;
                        sum[2] += g;
                    } else {
                        sum[0] += pixels[i * 3] as u32;
                        sum[1] += pixels[i * 3 + 1] as u32;
                        sum[2] += pixels[i * 3 + 2] as u32;
                    }
                    sum[3] += a;
                    n += 1;
                }
            }
            let o = &mut out[(oy * lw as usize + ox) * 4..][..4];
            for c in 0..4 {
                o[c] = ((sum[c] + n / 2) / n.max(1)) as u8;
            }
        }
    }
    if lw > u16::MAX as u32 || lh > u16::MAX as u32 {
        return None;
    }
    let meta = vello_cpu::PixelMetadata { may_have_transparency: data.has_alpha(), alpha_type: vello_cpu::peniko::ImageAlphaType::Alpha };
    let mut levels: Vec<Option<std::sync::Arc<Pixmap>>> = vec![None; steps + 1];
    levels[steps] = Some(std::sync::Arc::new(Pixmap::from_parts(out, lw as u16, lh as u16, meta)));
    Some(levels)
}

fn store_copies(key: &str, made: Option<Vec<Option<std::sync::Arc<Pixmap>>>>) {
    with_pictures(|p| {
        p.loading.remove(key);
        let Some(made) = made else {
            p.failed.insert(key.to_string(), std::time::Instant::now());
            return;
        };
        let size = |l: &Option<std::sync::Arc<Pixmap>>| l.as_ref().map_or(0, |m| m.width() as usize * m.height() as usize * 4);
        let entry = p.ready.entry(key.to_string()).or_default();
        if entry.len() < made.len() {
            entry.resize(made.len(), None);
        }
        for (i, m) in made.into_iter().enumerate() {
            if entry[i].is_none() && m.is_some() {
                p.bytes += size(&m);
                entry[i] = m;
            }
        }
        evict(p, Some(key));
    });
}

/// Too much kept: drop the least recently drawn pictures' full-size copies
/// first, then whole pictures (never `keep`, the one just made).
fn evict(p: &mut Pictures, keep: Option<&str>) {
    let size = |l: &Option<std::sync::Arc<Pixmap>>| l.as_ref().map_or(0, |m| m.width() as usize * m.height() as usize * 4);
    let budget = PICTURE_BUDGET.load(std::sync::atomic::Ordering::Relaxed);
    let mut k = 0;
    while p.bytes > budget && k < p.used.len() * 2 {
        let victim = p.used[k % p.used.len()].clone();
        if Some(victim.as_str()) != keep && !p.shown.contains(&victim) {
            if let Some(levels) = p.ready.get_mut(&victim) {
                let drop_all = k >= p.used.len();
                for (i, l) in levels.iter_mut().enumerate() {
                    if i == 0 || drop_all {
                        p.bytes -= size(l);
                        *l = None;
                    }
                }
            }
        }
        k += 1;
    }
}

fn picture_workers() -> &'static PictureQueue {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let queue = PICTURE_QUEUE.get_or_init(|| PictureQueue { jobs: Default::default(), wake: std::sync::Condvar::new() });
    STARTED.call_once(|| {
        // Light memory use: one reader (each one needs big buffers for a moment).
        let count = if one_copy() { 1 } else { std::thread::available_parallelism().map_or(2, |n| n.get()).saturating_sub(1).clamp(1, 4) };
        for _ in 0..count {
            std::thread::spawn(move || loop {
                let job = {
                    let mut jobs = queue.jobs.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if let Some(job) = jobs.pop_front() {
                            break job;
                        }
                        jobs = queue.wake.wait(jobs).unwrap_or_else(|e| e.into_inner());
                    }
                };
                let (key, data, clear, full, only) = job;
                if std::env::var_os("DESIGNAPP_PICTURES").is_some() {
                    eprintln!("reading picture {key} (level {only:?}, full size {full})");
                }
                store_copies(&key, make_copies(&key, &data, &clear, full, only));
                drop(data);
                give_back_memory();
                if let Some(f) = ON_READY.get() {
                    f();
                }
            });
        }
    });
    queue
}

/// Reading a picture needs big buffers for a moment; the C library of most
/// Linux systems (glibc) keeps freed memory for the thread that used it
/// instead of giving it back, so it is handed back explicitly.
pub fn give_back_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim only releases memory nobody uses.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// The copy of picture `key` nearest to `level` that is ready (finer ones
/// first); asks for the wanted copy to be made when it is missing.
/// Of a photo with a see-through background: with it gone (`clear`).
fn picture(photo: &str, data: &std::sync::Arc<document::image::ImageData>, clear: Option<document::clear::ClearColor>, level: u32) -> Option<std::sync::Arc<Pixmap>> {
    let level = level as usize;
    let named = clear.map(|c| c.key(photo));
    let key = named.as_deref().unwrap_or(photo);
    let (found, wanted) = with_pictures(|p| {
        if let Some(i) = p.used.iter().position(|k| k == key) {
            p.used.remove(i);
        }
        p.used.push(key.to_string());
        let levels = p.ready.get(key);
        let have = |i: usize| levels.and_then(|l| l.get(i).cloned().flatten());
        let mut used_level = level;
        let exact = have(level).or_else(|| {
            // Nothing at this level: the last level stands for all smaller ones.
            let l = levels.filter(|l| level >= l.len())?;
            let (i, m) = l.iter().enumerate().rev().find_map(|(i, m)| m.clone().map(|m| (i, m)))?;
            used_level = i;
            Some(m)
        });
        if exact.is_some() {
            p.seen.insert((key.to_string(), used_level));
        }
        if clear.is_some() {
            // The photo as it is stays at hand (Light drops what was not
            // drawn): the next setting is made from its copy.
            if let Some(i) = p.ready.get(photo).and_then(|l| (0..l.len()).find(|&i| i >= level.min(l.len() - 1) && l[i].is_some())) {
                p.seen.insert((photo.to_string(), i));
            }
        }
        if p.failed.get(key).is_some_and(|t| t.elapsed() >= RETRY_FAILED) {
            p.failed.remove(key);
        }
        if exact.is_some() || p.failed.contains_key(key) {
            return (exact, None);
        }
        let near_level = (0..level).rev().chain(level + 1..level + 16).find(|&i| have(i).is_some());
        let near = near_level.and_then(have);
        if let Some(i) = near_level {
            // Kept while it stands in (Light).
            p.seen.insert((key.to_string(), i));
        }
        let full = level == 0;
        let asked = if one_copy() {
            // Light: one reading at a time per picture.
            p.loading.contains_key(key)
        } else {
            p.loading.get(key).is_some_and(|f| *f || !full)
        };
        (near, (!asked).then_some(full))
    });
    if let Some(full) = wanted {
        let only = one_copy().then_some(level);
        let job = clear.map(|c| (photo.to_string(), c));
        if PICTURES_NOW.with(|n| n.get()) {
            store_copies(key, make_copies(key, data, &job, full, only));
            return picture(photo, data, clear, level as u32);
        }
        // Of a photo whose background is being set only one is made at a
        // time (when it is ready, the setting of that moment is asked for):
        // a slider passes dozens, and none would ever be finished.
        let busy = clear.is_some() && with_pictures(|p| p.loading.keys().any(|k| k.strip_prefix(photo).is_some_and(|r| r.starts_with('|'))));
        if !busy {
            with_pictures(|p| p.loading.insert(key.to_string(), full));
            let queue = picture_workers();
            queue.jobs.lock().unwrap_or_else(|e| e.into_inner()).push_back((key.to_string(), data.clone(), job, full, only));
            queue.wake.notify_one();
        }
    }
    if found.is_some() {
        return found;
    }
    quickly_cleared(photo, key, data, clear?, level)
}

/// At most this many pixels are cleared at once while drawing.
const QUICK_PIXELS: usize = 3_000_000;

/// The photo with its background taken out of the copy the screen has
/// anyway: some milliseconds, so it follows a slider. It stands in until the
/// exact one (made from every pixel of the photo) is ready.
fn quickly_cleared(photo: &str, key: &str, data: &std::sync::Arc<document::image::ImageData>, clear: document::clear::ClearColor, level: usize) -> Option<std::sync::Arc<Pixmap>> {
    /// The last ones made: key, and the copy each was made from.
    #[allow(clippy::type_complexity)]
    static MADE: std::sync::Mutex<Vec<(String, std::sync::Weak<Pixmap>, std::sync::Arc<Pixmap>)>> = std::sync::Mutex::new(Vec::new());
    let made = || MADE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(whole) = picture(photo, data, None, level as u32) else {
        // The photo itself is still being read: as it was shown last.
        return made().iter().rev().find(|m| m.0.strip_prefix(photo).is_some_and(|r| r.starts_with('|'))).map(|m| m.2.clone());
    };
    let from = std::sync::Arc::downgrade(&whole);
    if let Some(found) = made().iter().find(|m| m.0 == key && m.1.ptr_eq(&from)) {
        return Some(found.2.clone());
    }
    let (mut w, mut h) = (whole.width() as u32, whole.height() as u32);
    let mut px = whole.data_as_u8_slice().to_vec();
    while w as usize * h as usize > QUICK_PIXELS {
        (w, h, px) = halve(w, h, &px);
    }
    let alpha: Vec<u8> = px.iter().skip(3).step_by(4).copied().collect();
    let solid = document::clear::solid_of(w as usize, h as usize, 4, &px, Some(&alpha), &clear);
    for (p, s) in px.iter_mut().skip(3).step_by(4).zip(solid) {
        *p = (*p as u32 * s as u32 / 255) as u8;
    }
    let meta = vello_cpu::PixelMetadata { may_have_transparency: true, alpha_type: vello_cpu::peniko::ImageAlphaType::Alpha };
    let new = std::sync::Arc::new(Pixmap::from_parts(px, w as u16, h as u16, meta));
    let mut all = made();
    all.push((key.to_string(), from, new.clone()));
    // (The page, its small picture in the page list, and one before.)
    if all.len() > 4 {
        all.remove(0);
    }
    Some(new)
}

/// The whole picture of a shape, faded, where the shape cuts it off (while
/// it is moved or scaled inside the shape).
fn draw_picture_ghost(ctx: &mut RenderContext, doc: &Document, kind: &ObjectKind, view: &View, size: (f64, f64)) {
    let Some(style) = document::model::style_of(kind) else { return };
    let Some(fill) = &style.image else { return };
    let Some(data) = doc.image_data.get(&fill.image) else { return };
    let Some(b) = document::turn::own_box(kind) else { return };
    let segments = match kind {
        ObjectKind::Rect(r) => rect_segments(r).to_vec(),
        ObjectKind::Ellipse(e) => ellipse_segments(e).to_vec(),
        ObjectKind::Frame(f) => rect_segments(&f.as_box()).to_vec(),
        ObjectKind::Path(p) => p.segments.clone(),
        _ => return,
    };
    let b = [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
    let r = document::image::placement(fill, data.shown_size(), b);
    let rect = [view.left + r[0] * view.scale, view.top + r[1] * view.scale, view.left + r[2] * view.scale, view.top + r[3] * view.scale];
    let shown_w = data.shown_size().0.max(1) as f64;
    let on_screen = (rect[2] - rect[0]).abs().max(1.0);
    let mut level = 0;
    while level < 12 && shown_w / 2f64.powi(level as i32 + 1) >= on_screen {
        level += 1;
    }
    let Some(pixmap) = picture(&fill.image, data, fill.clear, level) else { return };
    // Everything but the shape: the whole window with the shape cut out.
    let mut outside = bez_path(&segments, view);
    add_rect(&mut outside, Rect::new(0.0, 0.0, size.0, size.1), false);
    ctx.set_fill_rule(Fill::EvenOdd);
    ctx.push_clip_layer(&outside);
    let (pw, ph) = (pixmap.width() as f64, pixmap.height() as f64);
    let m = document::image::raw_matrix(data.orientation(), rect);
    ctx.set_paint_transform(kurbo::Affine::new([m[0] / pw, m[1] / pw, m[2] / ph, m[3] / ph, m[4], m[5]]));
    ctx.set_paint(vello_cpu::Image {
        image: vello_cpu::ImageSource::Pixmap(pixmap),
        sampler: vello_cpu::peniko::ImageSampler { alpha: 0.35, ..Default::default() },
    });
    ctx.set_fill_rule(Fill::NonZero);
    ctx.fill_rect(&Rect::new(rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])));
    ctx.reset_paint_transform();
    ctx.pop_layer();
}

/// A shape's picture, inside the shape (`path` is the clip).
fn draw_image(ctx: &mut RenderContext, doc: &Document, kind: &ObjectKind, fill: &document::model::ImageFill, path: &BezPath, view: &View) {
    let Some(b) = document::turn::own_box(kind) else { return };
    // Where the shape lies on the page (turned: the box around it).
    let Some(on_page) = document::bounds::geometry_bounds(kind) else { return };
    let b = [b.left.to_pt(), b.top.to_pt(), b.right.to_pt(), b.bottom.to_pt()];
    let win = |r: [f64; 4]| [view.left + r[0] * view.scale, view.top + r[1] * view.scale, view.left + r[2] * view.scale, view.top + r[3] * view.scale];
    ctx.set_fill_rule(Fill::NonZero);
    let Some(data) = doc.image_data.get(&fill.image) else {
        // The picture is missing: a light gray stands in.
        ctx.set_paint(AlphaColor::from_rgb8(0xdd, 0xdd, 0xdd));
        ctx.fill_path(path);
        return;
    };
    // Off screen (scrolled or zoomed away): nothing to draw, and the picture
    // is not read at all.
    let shape = win([on_page.left.to_pt(), on_page.top.to_pt(), on_page.right.to_pt(), on_page.bottom.to_pt()]);
    let (sw, sh) = (ctx.width() as f64, ctx.height() as f64);
    if shape[0].max(shape[2]) < 0.0 || shape[0].min(shape[2]) > sw || shape[1].max(shape[3]) < 0.0 || shape[1].min(shape[3]) > sh {
        return;
    }
    let rect = win(document::image::placement(fill, data.shown_size(), b));
    // The smallest copy that still has at least one picture pixel per screen pixel.
    let shown_w = data.shown_size().0.max(1) as f64;
    let on_screen = (rect[2] - rect[0]).abs().max(1.0);
    let mut level = 0;
    while level < 12 && shown_w / 2f64.powi(level as i32 + 1) >= on_screen {
        level += 1;
    }
    let Some(pixmap) = picture(&fill.image, data, fill.clear, level) else {
        // Still being read (or unreadable): a light gray stands in.
        ctx.set_paint(AlphaColor::from_rgb8(0xe4, 0xe4, 0xe4));
        ctx.fill_path(path);
        return;
    };
    let (pw, ph) = (pixmap.width() as f64, pixmap.height() as f64);
    let m = document::image::raw_matrix(data.orientation(), rect);
    let tile = fill.mode == document::model::ImageMode::Tile;
    let extend = if tile { vello_cpu::peniko::Extend::Repeat } else { vello_cpu::peniko::Extend::Pad };
    ctx.push_clip_layer(path);
    ctx.set_paint_transform(kurbo::Affine::new([m[0] / pw, m[1] / pw, m[2] / ph, m[3] / ph, m[4], m[5]]));
    ctx.set_paint(vello_cpu::Image {
        image: vello_cpu::ImageSource::Pixmap(pixmap),
        sampler: vello_cpu::peniko::ImageSampler { x_extend: extend, y_extend: extend, quality: vello_cpu::peniko::ImageQuality::Medium, alpha: 1.0 },
    });
    let area = if tile { win(b) } else { rect };
    ctx.fill_rect(&Rect::new(area[0].min(area[2]), area[1].min(area[3]), area[0].max(area[2]), area[1].max(area[3])));
    ctx.reset_paint_transform();
    ctx.pop_layer();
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

    #[test]
    fn a_page_picture_has_the_pages_size_and_paper() {
        // Step 18a: A4 at 300 ppi = 2480 x 3508 pixels, white paper; the
        // sample's blue rectangle (20 mm in, 217 mm down) is there.
        let doc = Document::sample();
        let (w, h, px) = render_page(&doc, 0, 300.0 / 72.0, false).unwrap();
        assert_eq!((w, h), (2480, 3508));
        let at = |x: f64, y: f64| {
            let i = (((y / 25.4 * 300.0) as usize) * w as usize + (x / 25.4 * 300.0) as usize) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(at(5.0, 5.0), [255, 255, 255, 255], "paper");
        assert_eq!(at(30.0, 230.0), [40, 90, 200, 255], "the rectangle");
        let (_, _, clear) = render_page(&doc, 0, 0.5, true).unwrap();
        assert_eq!(clear[3], 0, "see-through background");
        assert!(render_page(&doc, 0, 100.0, false).is_none(), "too big");
    }

    #[test]
    fn a_photos_background_goes_in_the_very_next_picture() {
        // 27 Dec 2026: while the slider moved nothing changed, or it went
        // blank: the big photo was read anew for every position.
        use document::image::{ImageData, Look};
        use document::model::{ImageFill, ImageMode, Style};
        use document::units::Length;
        let mm = Length::from_mm;
        let mut doc = Document::new();
        doc.add_page(mm(100.0), mm(100.0));
        // Light gray, a dark box in the middle.
        let n = 1600usize;
        let inside = |i: usize| (n / 4..n * 3 / 4).contains(&(i % n)) && (n / 4..n * 3 / 4).contains(&(i / n));
        let data: Vec<u8> = (0..n * n).flat_map(|i| [if inside(i) { 20 } else { 230 }; 3]).collect();
        let image = doc.add_image(ImageData::Pixels { width: n as u32, height: n as u32, look: Look::plain(3), data, alpha: None });
        let shape = |style| ObjectKind::Rect(BoxShape { x: mm(0.0), y: mm(0.0), width: mm(100.0), height: mm(100.0), corner: Default::default(), style, turn: Default::default() });
        let (below, above) = (doc.new_id(), doc.new_id());
        doc.pages[0].objects.push(Object::new(below, shape(Style { fill: Some(BLUE), stroke: None, image: None })));
        let fill = ImageFill { image, mode: ImageMode::Fill, crop: None, tile_width: None, clear: None };
        doc.pages[0].objects.push(Object::new(above, shape(Style { fill: None, stroke: None, image: Some(fill.clone()) })));
        let x = document::pages::canvas_positions(&doc)[0].0.to_pt();
        let view = View { scale: 1.0, left: -x, top: 0.0 };
        let mut renderer = Renderer::new();
        // The photo is on screen.
        let shown = |renderer: &mut Renderer, doc: &Document| {
            let px = renderer.render_document(doc, 0, &Overlay::default(), view, 1.0, 280, 280).to_vec();
            let at = |x: usize, y: usize| px[(y * 280 + x) * 4];
            (at(20, 20), at(140, 140))
        };
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while shown(&mut renderer, &doc) != (230, 20) {
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for near in [2, 10, 20, 30] {
            let clear = document::clear::ClearColor { color: Color { r: 230, g: 230, b: 230 }, near, everywhere: false };
            let ObjectKind::Rect(b) = &mut doc.pages[0].objects[1].kind else { unreachable!() };
            b.style.image = Some(ImageFill { clear: Some(clear), ..fill.clone() });
            assert_eq!(shown(&mut renderer, &doc), (0, 20), "blue shows, the box stays, {near} %");
        }
    }

    #[test]
    fn text_hanging_out_below_its_page_shows_when_the_page_is_out_of_view() {
        use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
        use document::units::Length;
        let mm = Length::from_mm;
        let mut doc = Document::new();
        doc.add_page(mm(100.0), mm(100.0));
        let id = doc.new_id();
        let story = Story::plain(&"words here\n".repeat(300), CharStyle::standard(), ParagraphStyle::standard());
        let frame = TextFrame { x: mm(10.0), y: mm(10.0), width: mm(60.0), height: mm(20.0), sizing: TextSizing::Fixed, valign: Default::default(), trim: Default::default(), story, flow: Default::default(), turn: Default::default() };
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Text(frame)));
        // Only what lies 1000 to 1300 points down the page.
        let x = document::pages::canvas_positions(&doc)[0].0.to_pt();
        let view = View { scale: 1.0, left: -x, top: -1000.0 };
        let px = Renderer::new().render_document(&doc, 0, &Overlay::default(), view, 1.0, 200, 300).to_vec();
        let dark = px.chunks(4).filter(|p| p[0] < 40).count();
        assert!(dark > 500, "only {dark} dark pixels");
    }

    #[test]
    fn a_photos_background_lets_what_is_below_show_when_it_is_taken_out() {
        use document::model::{ImageFill, ImageMode, Style};
        use document::units::Length;
        // A white 4 x 4 PNG over a blue box.
        const WHITE: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8, 2, 0, 0, 0, 38, 147, 9, 41, 0, 0, 0, 20, 73, 68, 65, 84, 120, 156, 99, 252, 255, 255, 63, 3, 12, 48, 49, 32, 1, 220, 28, 0, 150, 110, 3, 5, 242, 37, 190, 249, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130];
        let mm = Length::from_mm;
        for gone in [false, true] {
            let mut doc = Document::new();
            doc.add_page(mm(100.0), mm(100.0));
            let image = doc.add_image(document::image::import(WHITE).unwrap().data);
            let shape = |style| ObjectKind::Rect(BoxShape { x: mm(10.0), y: mm(10.0), width: mm(50.0), height: mm(50.0), corner: Default::default(), style, turn: Default::default() });
            let (below, above) = (doc.new_id(), doc.new_id());
            doc.pages[0].objects.push(Object::new(below, shape(Style { fill: Some(BLUE), stroke: None, image: None })));
            let clear = gone.then_some(document::clear::ClearColor { color: Color { r: 250, g: 250, b: 250 }, near: 10, everywhere: false });
            let photo = Object::new(above, shape(Style { fill: None, stroke: None, image: Some(ImageFill { image, mode: ImageMode::Fill, crop: None, tile_width: None, clear }) }));
            doc.pages[0].objects.push(photo);
            let (w, _, px) = render_page(&doc, 0, 1.0, false).unwrap();
            let i = (100 * w as usize + 100) * 4;
            assert_eq!(px[i..i + 3], if gone { [0, 0, 255] } else { [255, 255, 255] });
            let pdf = document::pdf::to_pdf_bytes(&doc).unwrap();
            assert_eq!(pdf.windows(10).any(|b| b == b"Luminosity"), gone, "the PDF does the same");
        }
    }

    #[test]
    fn a_master_page_number_shows_each_pages_own_number() {
        use document::text::{CharStyle, ParagraphStyle, Story, TextFrame, TextSizing};
        let mut doc = Document::new();
        let size = doc.page_size;
        for _ in 0..3 {
            doc.add_page(size.width, size.height);
        }
        let (id, text, left, right) = (doc.new_id(), doc.new_id(), doc.new_id(), doc.new_id());
        let style = CharStyle { size: document::units::Length::from_pt(48.0), ..CharStyle::standard() };
        let frame = TextFrame {
            flow: Default::default(), turn: Default::default(),
            x: document::units::Length::from_mm(20.0),
            y: document::units::Length::from_mm(20.0),
            width: document::units::Length::from_mm(50.0),
            height: document::units::Length::from_mm(10.0),
            sizing: TextSizing::AutoWidth,
            valign: Default::default(),
            trim: Default::default(),
            story: Story::plain(&format!("Page {}", document::text::PAGE_NUMBER), style, ParagraphStyle::standard()),
        };
        doc.masters.push(document::model::Master {
            id,
            name: "A-Master".into(),
            left: document::model::Page::blank(left, size, Vec::new()),
            right: document::model::Page::blank(right, size, vec![Object::new(text, ObjectKind::Text(frame))]),
            one_page: true,
            shows_left: false,
        });
        for p in &mut doc.pages {
            p.master = Some(id);
        }
        document::layout::relayout(&mut doc);
        let pictures: Vec<(u32, u32, Vec<u8>)> = (0..3).map(|i| render_page(&doc, i, 1.0, false).unwrap()).collect();
        assert_ne!(pictures[0].2, pictures[1].2);
        assert_ne!(pictures[1].2, pictures[2].2);
        if let Ok(dir) = std::env::var("DESIGNAPP_TEST_OUT") {
            for (i, (w, h, px)) in pictures.iter().enumerate() {
                let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
                for c in px.chunks(4) {
                    ppm.extend_from_slice(&c[..3]);
                }
                std::fs::write(format!("{dir}/page{}.ppm", i + 1), ppm).unwrap();
            }
        }
    }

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
        pixel_in(pixels, 120, x, y)
    }

    fn pixel_in(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
        let i = (y * width + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    }

    fn rect(x: f64, y: f64, w: f64, h: f64, style: Style) -> ObjectKind {
        ObjectKind::Rect(BoxShape { turn: Default::default(),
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
        let px = render(vec![ObjectKind::Ellipse(BoxShape { turn: Default::default(),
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
        let px = render(vec![ObjectKind::Path(PathShape { turn: Default::default(),
            segments: vec![
                Segment::Move { to: p(0.0, 50.0) },
                Segment::Line { to: p(100.0, 50.0) },
            ],
            style: Style {
                fill: None,
                stroke: Some(Stroke {
                    color: BLUE,
                    width: Length::from_pt(4.0),
                    join: document::model::Join::Sharp, ..Default::default()
                }),
                image: None,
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
    fn small_text_from_its_kept_picture_looks_the_same() {
        let mut doc = Document::new();
        doc.add_page(Length::from_mm(210.0), Length::from_mm(297.0));
        let story = document::text::Story::plain(&"Some words in a long paragraph. ".repeat(120), document::text::CharStyle::standard(), document::text::ParagraphStyle::standard());
        let mm = Length::from_mm;
        let frame = document::text::TextFrame { flow: Default::default(), turn: Default::default(), x: mm(20.0), y: mm(20.0), width: mm(170.0), height: mm(250.0), sizing: document::text::TextSizing::Fixed, valign: Default::default(), trim: Default::default(), story };
        let id = doc.new_id();
        doc.pages[0].objects.push(Object::new(id, ObjectKind::Text(frame)));
        // Big letters at rest: the same to the pixel.
        let view = View { scale: 1.3, left: 60.37, top: -140.62 };
        let exact = Renderer::new().render_document(&doc, 0, &Overlay::default(), view, 1.0, 400, 440).to_vec();
        let mut r = Renderer::new();
        for _ in 0..2 {
            let kept = r.render_project(&mut doc, 0, &Overlay::default(), view, 1.0, 400, 440).to_vec();
            let worst = exact.iter().zip(&kept).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(worst <= 2, "{worst}");
        }
        for scale in [0.5, 0.3, 0.11] {
            let view = View { scale, left: 200.0, top: 10.3 };
            let exact = Renderer::new().render_document(&doc, 0, &Overlay::default(), view, 1.0, 400, 440).to_vec();
            // (The second time from the kept picture.)
            let mut r = Renderer::new();
            r.render_project(&mut doc, 0, &Overlay::default(), view, 1.0, 400, 440);
            let kept = r.render_project(&mut doc, 0, &Overlay::default(), view, 1.0, 400, 440).to_vec();
            // As dark in every 8 x 8 field (a letter may be softer, never elsewhere).
            let dark = |px: &[u8], bx: usize, by: usize| -> i32 { (0..64).map(|i| 255 - px[((by * 8 + i / 8) * 400 + bx * 8 + i % 8) * 4] as i32).sum::<i32>() / 64 };
            let worst = (0..50 * 55).map(|k| (dark(&exact, k % 50, k / 50) - dark(&kept, k % 50, k / 50)).abs()).max().unwrap();
            assert!(worst <= 14, "{worst} at {scale}");
        }
    }

    #[test]
    fn every_item_and_loose_objects_are_drawn_in_their_places() {
        use document::edit::{Command, Parent};
        let mut doc = two_pages(10.0, false);
        doc.pages.truncate(1);
        doc.pages[0].objects.clear();
        let (c, _) = document::items::new_item(&mut doc);
        c.apply(&mut doc).unwrap();
        // The second item stands right of the first, with a gap of 50 mm.
        let left = doc.waiting[0].area().unwrap().left.to_pt();
        let id = doc.new_id();
        let shape = BoxShape { turn: Default::default(), x: Length::from_pt(120.0), y: Length::from_pt(10.0), width: Length::from_pt(20.0), height: Length::from_pt(20.0), corner: Default::default(), style: Style::fill(RED) };
        let parent = Parent::Page(doc.pages[0].id);
        Command::Insert { parent, index: 0, object: Object::new(id, ObjectKind::Rect(shape)) }.apply(&mut doc).unwrap();
        let (c, ..) = document::items::rehome(&mut doc, 0, &[id]).unwrap();
        c.apply(&mut doc).unwrap();
        let before = doc.clone();
        let view = View { scale: 1.0, left: 60.0, top: 10.0 };
        let px = Renderer::new().render_project(&mut doc, 0, &Overlay::default(), view, 1.0, 400, 130).to_vec();
        let at = |x: f64, y: usize| { let i = (y * 400 + x as usize) * 4; [px[i], px[i + 1], px[i + 2]] };
        assert_eq!(at(60.0, 60), [255; 3], "the first page");
        assert_eq!(at(60.0 + left + 50.0, 60), [255; 3], "the second item's page");
        assert_ne!(at(60.0 + left - 20.0, 100), [255; 3], "canvas between them");
        assert_eq!(at(60.0 - 50.0 + 130.0, 30), [RED.r, RED.g, RED.b], "the loose object");
        assert_eq!(doc, before);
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
            equal_gaps: vec![([10.0, 180.0, 90.0, 196.0], "7".to_string())],
            hover: None,
            preview: None,
            handles: Vec::new(),
            picture_ghost: None,
            labels: vec![(40.0, 160.0, "12.5".to_string())],
            slides: Vec::new(),
            dragging: false,
            clip_content: false,
            aids: AidsShown::default(),
            rulers: false,
            guide_preview: None,
            pointer: None,
            moving_guide: None,
            ruler_top: 0.0,
            ruler_left: 0.0,
            ruler_colors: None,
            spacing: Vec::new(),
            slant_marks: Vec::new(),
            ui: Vec::new(),
            ..Overlay::default()
        };
        let px = Renderer::new().render(&page, &overlay, view, 1.0, 120, 220).to_vec();
        assert_eq!(pixel(&px, 30, 50), [13, 153, 255, 255], "on the box's left edge");
        assert_eq!(pixel(&px, 50, 50), WHITE, "inside stays clear");
        assert_eq!(pixel(&px, 40, 110), [242, 72, 34, 255], "the snap line at y 100 pt");
        assert_ne!(pixel(&px, 100, 110), [242, 72, 34, 255], "it stops at x 50 pt");
        // The label: a red box around (50, 170) in pixels.
        assert_eq!(pixel(&px, 50 - 9, 170 - 6), [242, 72, 34, 255], "label box");
        // An equal gap: light pink over the white page, its size on pink.
        let [r, g, b, _] = pixel(&px, 25, 198);
        assert!(r > 245 && g < 235 && b > g, "light pink: {r} {g} {b}");
        assert_eq!(pixel(&px, 60 - 4, 198 - 6), [242, 78, 158, 255], "its size");
    }

    /// Two pages 100 x 100 pt, and on the first one a red rectangle 20 pt wide
    /// at x, from y 50 to 250 pt (into the gap and beyond).
    fn two_pages(x: f64, facing: bool) -> Document {
        let mut doc = Document::new();
        doc.page_size = document::model::Size {
            width: Length::from_pt(100.0),
            height: Length::from_pt(100.0),
        };
        doc.add_page(Length::from_pt(100.0), Length::from_pt(100.0));
        doc.add_page(Length::from_pt(100.0), Length::from_pt(100.0));
        doc.facing_pages = facing;
        let first = if facing { 1 } else { 0 };
        if facing {
            doc.add_page(Length::from_pt(100.0), Length::from_pt(100.0));
        }
        let id = doc.new_id();
        doc.pages[first].objects.push(Object::new(
            id,
            ObjectKind::Rect(BoxShape { turn: Default::default(),
                x: Length::from_pt(x),
                y: Length::from_pt(50.0),
                width: Length::from_pt(20.0),
                height: Length::from_pt(200.0),
                corner: document::model::Corner::default(),
                style: Style::fill(RED),
            }),
        ));
        doc
    }

    #[test]
    fn objects_hide_behind_other_pages_but_show_on_the_gray() {
        let doc = two_pages(40.0, false);
        // Canvas: pages at x -50..50; page 2 starts at y 100 pt + 50 mm = 241.73 pt
        // (window y 251.73); the rectangle ends at window y 260.
        let view = View { scale: 1.0, left: 60.0, top: 10.0 };
        let px = Renderer::new()
            .render_document(&doc, 0, &Overlay::default(), view, 1.0, 120, 400)
            .to_vec();
        let red = [255, 0, 0, 255];
        assert_eq!(pixel(&px, 60, 70), red, "on its own page");
        assert_eq!(pixel(&px, 60, 200), red, "on the gray between the pages");
        assert_eq!(pixel(&px, 60, 256), WHITE, "hidden behind page 2");
        // While dragging, it stays visible.
        let dragging = Overlay { dragging: true, ..Overlay::default() };
        let px = Renderer::new().render_document(&doc, 0, &dragging, view, 1.0, 120, 400).to_vec();
        assert_eq!(pixel(&px, 60, 256), red);
    }

    #[test]
    fn in_a_spread_objects_show_on_both_pages() {
        // Page 2 (left, x -100..0) and page 3 (right, 0..100), at y 241.73 pt.
        let doc = two_pages(90.0, true); // 10 pt on each side of the spine
        let view = View { scale: 1.0, left: 110.0, top: -230.0 };
        let px = Renderer::new()
            .render_document(&doc, 1, &Overlay::default(), view, 1.0, 220, 120)
            .to_vec();
        let red = [255, 0, 0, 255];
        assert_eq!(pixel_in(&px, 220, 105, 80), red, "on page 2");
        assert_eq!(pixel_in(&px, 220, 115, 80), red, "across the spine on page 3");
    }

    #[test]
    fn the_page_edge_shows_over_objects_that_stick_out() {
        // The red rectangle hangs over page 1's bottom edge (window y 110).
        let doc = two_pages(40.0, false);
        let view = View { scale: 1.0, left: 60.0, top: 10.0 };
        let px = Renderer::new()
            .render_document(&doc, 0, &Overlay::default(), view, 1.0, 120, 400)
            .to_vec();
        assert!(pixel(&px, 60, 110)[0] <= 52, "the edge line, just below the page");
        assert_eq!(pixel(&px, 60, 109), [255, 0, 0, 255], "inside the page: the object");
        assert_eq!(pixel(&px, 60, 111), [255, 0, 0, 255], "below the line: the object again");
    }

    #[test]
    fn clip_content_hides_everything_outside_the_page() {
        let doc = two_pages(40.0, false);
        let view = View { scale: 1.0, left: 60.0, top: 10.0 };
        let clipped = Overlay { clip_content: true, ..Overlay::default() };
        let px = Renderer::new().render_document(&doc, 0, &clipped, view, 1.0, 120, 400).to_vec();
        assert_eq!(pixel(&px, 60, 70), [255, 0, 0, 255], "on its page");
        assert_eq!(pixel(&px, 60, 200), GRAY, "the gray between the pages stays gray");
        // In a spread it still shows on both pages.
        let doc = two_pages(90.0, true);
        let view = View { scale: 1.0, left: 110.0, top: -230.0 };
        let px = Renderer::new().render_document(&doc, 1, &clipped, view, 1.0, 220, 120).to_vec();
        assert_eq!(pixel_in(&px, 220, 115, 80), [255, 0, 0, 255], "across the spine");
    }

    #[test]
    fn the_spread_edge_is_outside_and_not_at_the_spine() {
        // Spread 2-3 spans window x 10..210 (spine at 110), y 11.73..111.73.
        let mut doc = two_pages(0.0, true);
        doc.pages[1].objects.clear();
        let view = View { scale: 1.0, left: 110.0, top: -230.0 };
        // Another page is the current one (99: none of these).
        let px = Renderer::new()
            .render_document(&doc, 99, &Overlay::default(), view, 1.0, 220, 120)
            .to_vec();
        // At this zoom 0.35 mm is 0.99 pixel: the line is a hair lighter than 48.
        let is_edge = |p: [u8; 4]| p[0] <= 52 && p[0] == p[1] && p[1] == p[2];
        assert_eq!(pixel_in(&px, 220, 109, 60), WHITE, "left of the spine: no seam");
        assert_eq!(pixel_in(&px, 220, 110, 60), WHITE, "right of the spine: no seam");
        assert_eq!(pixel_in(&px, 220, 10, 60), WHITE, "the left page's first column");
        assert!(is_edge(pixel_in(&px, 220, 9, 60)), "the line just outside it");
        assert_eq!(pixel_in(&px, 220, 8, 60), GRAY, "one pixel wide");
        // The top edge at y 11.73: row 11 is only 27 % paper, so it is not
        // paper; it is 73 % line, so it is line. Crisp, no gap.
        let row = |y| pixel_in(&px, 220, 60, y);
        assert_eq!(row(12), WHITE);
        assert!(is_edge(row(11)));
        assert_eq!(row(10), GRAY);
    }


    #[test]
    fn rectangles_side_by_side_leave_no_seam() {
        // Two rectangles meeting at x = 50.4 pt, inside a pixel.
        let px = render(vec![
            rect(10.0, 10.0, 40.4, 50.0, Style::fill(RED)),
            rect(50.4, 10.0, 40.0, 50.0, Style::fill(BLUE)),
        ]);
        // Window x = 10 + 50.4: pixel 60 is 40 % red, 60 % blue: blue takes it.
        assert_eq!(pixel(&px, 59, 40), RED_PX);
        assert_eq!(pixel(&px, 60, 40), BLUE_PX);
        assert_eq!(pixel(&px, 61, 40), BLUE_PX);
    }

    #[test]
    fn only_upright_edges_use_whole_pixels() {
        let p = |x, y| Point::mm(x, y);
        let square = [
            Segment::Move { to: p(0.0, 0.0) },
            Segment::Line { to: p(5.0, 0.0) },
            Segment::Line { to: p(5.0, 5.0) },
            Segment::Line { to: p(0.0, 5.0) },
            Segment::Close,
        ];
        assert!(upright_edges(&square));
        let triangle = [
            Segment::Move { to: p(0.0, 0.0) },
            Segment::Line { to: p(5.0, 0.0) },
            Segment::Line { to: p(5.0, 5.0) },
            Segment::Close,
        ];
        assert!(!upright_edges(&triangle));
    }

    #[test]
    fn the_page_edge_is_at_most_0_35_mm_at_low_zoom() {
        // At 0.5 pixels per point, 0.35 mm is 0.5 pixel: a half-strength line.
        let mut doc = Document::new();
        doc.add_page(Length::from_pt(100.0), Length::from_pt(100.0));
        let view = View { scale: 0.5, left: 35.0, top: 10.0 };
        let px = Renderer::new().render_document(&doc, 99, &Overlay::default(), view, 1.0, 120, 220).to_vec();
        let p = pixel(&px, 9, 30);
        assert!(p[0] > 60 && p[0] < 80, "a lighter line: {p:?}");
        assert_eq!(pixel(&px, 8, 30), GRAY, "still one pixel wide");
    }

    #[test]
    fn the_current_spread_is_outlined_in_blue() {
        // Spread 2-3 is current (page index 2); the line goes round both pages.
        let mut doc = two_pages(0.0, true);
        doc.pages[1].objects.clear();
        let view = View { scale: 1.0, left: 110.0, top: -230.0 };
        let px = Renderer::new()
            .render_document(&doc, 2, &Overlay::default(), view, 1.0, 220, 120)
            .to_vec();
        let blue = [13, 153, 255, 255];
        assert_eq!(pixel_in(&px, 220, 9, 60), blue, "left side of the spread");
        assert_eq!(pixel_in(&px, 220, 210, 60), blue, "right side of the spread");
        assert_eq!(pixel_in(&px, 220, 110, 60), WHITE, "nothing at the spine");
    }

    #[test]
    fn margins_bleed_and_guides_are_drawn_when_shown() {
        let mut doc = Document::new();
        doc.page_size = document::model::Size { width: Length::from_pt(100.0), height: Length::from_pt(100.0) };
        doc.add_page(Length::from_pt(100.0), Length::from_pt(100.0));
        doc.margins = document::model::Margins::all(Length::from_pt(10.0));
        doc.bleed = document::model::Margins::all(Length::from_pt(5.0));
        doc.pages[0].guides = vec![document::model::Guide { vertical: true, at: Length::from_pt(30.0), spread: false, slant: None }];
        // Page at window (10, 10) to (110, 110).
        let view = View { scale: 1.0, left: 60.0, top: 10.0 };
        let shown = Overlay { aids: AidsShown { margins: true, bleed: true, guides: true }, ..Overlay::default() };
        let px = Renderer::new().render_document(&doc, 99, &shown, view, 1.0, 120, 120).to_vec();
        // At this zoom 0.35 mm is 0.99 pixel: the lines are a hair lighter.
        let near = |p: [u8; 4], q: [u8; 4]| p.iter().zip(q).all(|(a, b)| (*a as i32 - b as i32).abs() <= 4);
        assert!(near(pixel(&px, 20, 60), [214, 0, 214, 255]), "left margin at x 20");
        assert!(near(pixel(&px, 5, 60), [255, 140, 0, 255]), "bleed at x 5");
        assert!(near(pixel(&px, 40, 60), [0, 190, 230, 255]), "guide at x 40");
        let hidden = Renderer::new().render_document(&doc, 99, &Overlay::default(), view, 1.0, 120, 120).to_vec();
        assert_eq!(pixel(&hidden, 40, 60), WHITE, "nothing when hidden");
    }

    #[test]
    fn ruler_ticks_use_round_steps_for_the_zoom() {
        // 2 pixels per mm, big ticks at least 60 px apart: every 50 mm, with
        // small ticks every 5 mm (10 px).
        let ticks = ruler_ticks(100.0, 2.0, 0.0, 400.0, 60.0);
        let big: Vec<f64> = ticks.iter().filter(|t| t.1).map(|t| t.2).collect();
        assert_eq!(big, vec![-50.0, 0.0, 50.0, 100.0, 150.0]);
        let first_small = ticks.iter().find(|t| !t.1 && t.2 > 0.0).unwrap();
        assert_eq!(first_small.2, 5.0);
        assert_eq!(first_small.0, 110.0);
        // Zoomed in (20 px per mm): every 5 mm.
        let big: Vec<f64> = ruler_ticks(0.0, 20.0, 0.0, 300.0, 60.0).iter().filter(|t| t.1).map(|t| t.2).collect();
        assert_eq!(big, vec![0.0, 5.0, 10.0, 15.0]);
    }
}
