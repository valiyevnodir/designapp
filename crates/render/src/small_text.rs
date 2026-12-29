//! Small text is drawn once and kept as a picture (28 Dec 2026). Filling
//! the outline of every letter in every frame took 60-100 ms with a book
//! zoomed out or its pages in the left panel's list. Letters smaller than
//! `SMALL_PX` come from a kept picture of the whole frame's text, made at a
//! size of 1, 1/2, 1/4 ... pixels per point and drawn a little smaller, so
//! zooming and scrolling use the same one. Turned text and everything
//! exported are always drawn from their outlines.
//!
//! Bigger letters come from kept pictures only WHILE the view moves
//! (`Motion`): scrolling uses one made at exactly this zoom (on whole
//! pixels, so just as sharp), zooming the nearest one there is. The picture
//! after the last movement is drawn exactly (`Renderer::moving`).

use crate::View;
use document::text::TextLayout;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use vello_cpu::kurbo::{Affine, Rect};
use vello_cpu::peniko::{ImageQuality, ImageSampler};
use vello_cpu::{Image, ImageSource, Pixmap, RenderContext, RenderSettings, Resources};

/// Text is small when its biggest letters are at most this high (pixels).
const SMALL_PX: f64 = 7.0;
/// The kept pictures take at most this much memory; the longest unused go first.
const MOST_BYTES: usize = 48 * 1024 * 1024;
/// How long one picture prepares text it does not have yet.
const BUDGET: Duration = Duration::from_millis(9);
/// Letters up to this high (pixels) are kept while the view moves.
const MOVING_PX: f64 = 60.0;
/// A picture is never larger than this (a text far too long for its frame).
const MOST_SIDE: f64 = 4000.0;

struct Kept {
    /// Kept alive, so its address stays its own.
    layout: Arc<TextLayout>,
    /// The picture, and the box (points, from the frame's corner) it shows.
    /// None: nothing to see (or too large to keep).
    picture: Option<(Arc<Pixmap>, Rect)>,
    used: u64,
}

impl Kept {
    fn bytes(&self) -> usize {
        self.picture.as_ref().map_or(0, |(p, _)| p.width() as usize * p.height() as usize * 4)
    }
}

#[derive(Default)]
struct Cache {
    /// By the layout's address and the pixels per point (as bits).
    kept: HashMap<(usize, u64), Kept>,
    bytes: usize,
    clock: u64,
    /// The zoom of the last scrolling.
    last_exact: Option<f64>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    /// Only pictures for the window use it.
    static ON: Cell<Option<Motion>> = const { Cell::new(None) };
    /// Until when this picture may prepare text it does not have yet, and
    /// whether some had to wait.
    static UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
    static WAITING: Cell<bool> = const { Cell::new(false) };
}

/// What the view did since the last picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Motion {
    Still,
    Scroll,
    Zoom,
}

/// `f` with kept pictures of small text (for the window, not for exports).
pub(crate) fn for_the_window<T>(motion: Motion, f: impl FnOnce() -> T) -> T {
    let before = ON.replace(Some(motion));
    UNTIL.set(Some(Instant::now() + BUDGET));
    WAITING.set(false);
    let out = f();
    ON.set(before);
    out
}

/// Some text of the last picture was only shown as a gray box.
pub(crate) fn waiting() -> bool {
    WAITING.get()
}

fn no_time_left() -> bool {
    UNTIL.get().is_some_and(|t| Instant::now() > t)
}

/// Zooming out over a book brings hundreds of pages into view at once:
/// laying them all out took seconds. Small text that is not laid out yet
/// waits, shown as a gray box, when this picture has no time left. True
/// when it did.
pub(crate) fn must_wait(ctx: &mut RenderContext, doc: &document::model::Document, frame: &document::text::TextFrame, view: &View) -> bool {
    if ON.get().is_none() || *ctx.transform() != Affine::IDENTITY || !no_time_left() {
        return false;
    }
    let biggest = frame.story.runs.iter().take(50).map(|r| r.style.size.to_pt()).fold(0.0, f64::max);
    // (A linked frame's own story is empty: the text's usual size.)
    let biggest = if biggest > 0.0 { biggest } else { 12.0 };
    let still = ON.get() == Some(Motion::Still);
    if (still && biggest * view.scale > SMALL_PX) || document::text::is_laid_out(doc, frame) {
        return false;
    }
    gray(ctx, Rect::new(frame.x.to_pt(), frame.y.to_pt(), (frame.x + frame.width).to_pt(), (frame.y + frame.height).to_pt()), view);
    true
}

/// A gray box for text that waits.
fn gray(ctx: &mut RenderContext, area: Rect, view: &View) {
    WAITING.set(true);
    ctx.set_paint(vello_cpu::color::AlphaColor::<vello_cpu::color::Srgb>::from_rgba8(0, 0, 0, 38));
    ctx.fill_rect(&Rect::new(view.left + area.x0 * view.scale, view.top + area.y0 * view.scale, view.left + area.x1 * view.scale, view.top + area.y1 * view.scale));
}

/// The box around the letters and lines (points, from the frame's corner),
/// and the biggest letter size.
fn extent(layout: &TextLayout) -> Option<(Rect, f64)> {
    let mut all: Option<Rect> = None;
    let mut size = 0.0f64;
    let mut add = |r: Rect| all = Some(all.map_or(r, |a| a.union(r)));
    for run in &layout.runs {
        let s = run.size as f64;
        size = size.max(s);
        for &(_, x, y) in &run.glyphs {
            add(Rect::new(x as f64 - s, y as f64 - 1.5 * s, x as f64 + 2.0 * s, y as f64 + s));
        }
    }
    for (r, _) in &layout.lines {
        add(Rect::new(r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64));
    }
    all.map(|r| (r, size))
}

/// Draws the text from its kept picture, if it is small. `draw` fills the
/// letters into a picture with a view (the frame's corner at 0, 0). False:
/// it has to be drawn the usual way.
pub(crate) fn draw(ctx: &mut RenderContext, layout: &Arc<TextLayout>, at: (f64, f64), view: &View, draw: impl FnOnce(&mut RenderContext, &View)) -> bool {
    let Some(motion) = ON.get() else { return false };
    if *ctx.transform() != Affine::IDENTITY || layout.runs.is_empty() || view.scale <= 0.0 {
        return false;
    }
    // (Quick for big letters: only the sizes are looked at.)
    let biggest = layout.runs.iter().map(|r| r.size as f64).fold(0.0, f64::max) * view.scale;
    let small = biggest <= SMALL_PX;
    if !small && (motion == Motion::Still || biggest > MOVING_PX) {
        return false;
    }
    let address = Arc::as_ptr(layout) as usize;
    let level = 2f64.powi(view.scale.log2().ceil().clamp(-12.0, 6.0) as i32);
    let find = |scale: f64| {
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            c.clock += 1;
            let now = c.clock;
            c.kept.get_mut(&(address, scale.to_bits())).map(|k| {
                k.used = now;
                k.picture.clone()
            })
        })
    };
    // Scrolling: at exactly this zoom. Else a size that serves many zooms
    // (or, zooming, the one last scrolled with, while that is near enough).
    let exact = !small && motion == Motion::Scroll;
    let scale = if exact { view.scale } else { level };
    let mut made_at = scale;
    let mut found = find(scale);
    if found.is_none() && motion == Motion::Zoom {
        let near = CACHE.with(|c| c.borrow().last_exact).filter(|s| (0.5..2.0).contains(&(s / view.scale)));
        if let Some(p) = near.and_then(|s| Some((s, find(s)?))) {
            (made_at, found) = (p.0, Some(p.1));
        }
    }
    // No time to make one: another size will do for now, else a gray box.
    if found.is_none() && no_time_left() {
        let other = [0.5, 2.0, 0.25, 4.0, 8.0].iter().find_map(|f| Some((level * f, find(level * f)??)));
        match other {
            Some((s, p)) => {
                WAITING.set(true);
                (made_at, found) = (s, Some(Some(p)));
            }
            None => {
                if let Some((area, _)) = extent(layout) {
                    gray(ctx, area + vello_cpu::kurbo::Vec2::new(at.0, at.1), view);
                }
                return true;
            }
        }
    }
    let scale = made_at;
    let exact = exact && scale == view.scale;
    let key = (address, scale.to_bits());
    let picture = match found {
        Some(p) => p,
        None => {
            let made = extent(layout).and_then(|(area, _)| {
                let (w, h) = ((area.width() * scale).ceil() + 1.0, (area.height() * scale).ceil() + 1.0);
                if w > MOST_SIDE || h > MOST_SIDE {
                    return None;
                }
                let settings = RenderSettings { num_threads: 0, ..RenderSettings::default() };
                let mut own = RenderContext::new_with(w as u16, h as u16, settings);
                draw(&mut own, &View { scale, left: -area.x0 * scale, top: -area.y0 * scale });
                own.flush();
                let mut pixmap = Pixmap::new(w as u16, h as u16);
                own.render(&mut pixmap, &mut Resources::new());
                Some((Arc::new(pixmap), Rect::new(area.x0, area.y0, area.x0 + w / scale, area.y0 + h / scale)))
            });
            keep(key, Kept { layout: layout.clone(), picture: made.clone(), used: 0 });
            made
        }
    };
    let Some((pixmap, area)) = picture else { return false };
    let (left, top) = (view.left + (at.0 + area.x0) * view.scale, view.top + (at.1 + area.y0) * view.scale);
    // (At its own size: on whole pixels, exactly as sharp as it was made.)
    let (left, top) = if exact { (left.round(), top.round()) } else { (left, top) };
    if exact {
        CACHE.with(|c| c.borrow_mut().last_exact = Some(view.scale));
    }
    let r = Rect::new(left, top, left + area.width() * view.scale, top + area.height() * view.scale);
    let shrink = view.scale / scale;
    ctx.set_paint_transform(Affine::new([shrink, 0.0, 0.0, shrink, left, top]));
    ctx.set_paint(Image { image: ImageSource::Pixmap(pixmap), sampler: ImageSampler { quality: if exact { ImageQuality::Low } else { ImageQuality::Medium }, ..Default::default() } });
    ctx.fill_rect(&r);
    ctx.reset_paint_transform();
    true
}

fn keep(key: (usize, u64), mut new: Kept) {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        new.used = c.clock;
        c.bytes += new.bytes();
        c.kept.insert(key, new);
        // Texts the document no longer shows (only this cache holds them),
        // then the longest unused.
        if c.bytes > MOST_BYTES || c.kept.len() > 20_000 {
            let mut order: Vec<_> = c.kept.iter().map(|(k, v)| (Arc::strong_count(&v.layout) > 1, v.used, *k)).collect();
            order.sort();
            for (_, _, k) in order {
                if c.bytes <= MOST_BYTES * 3 / 4 && c.kept.len() <= 15_000 {
                    break;
                }
                if let Some(gone) = c.kept.remove(&k) {
                    c.bytes -= gone.bytes();
                }
            }
        }
    });
}
