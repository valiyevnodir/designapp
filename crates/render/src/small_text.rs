//! Small text is drawn once and kept as a picture (28 Dec 2026). Filling
//! the outline of every letter in every frame took 60-100 ms with a book
//! zoomed out or its pages in the left panel's list. Letters smaller than
//! `SMALL_PX` come from a kept picture of the whole frame's text, made at a
//! size of 1, 1/2, 1/4 ... pixels per point and drawn a little smaller, so
//! zooming and scrolling use the same one. Bigger letters, turned text and
//! everything exported are always drawn from their outlines.

use crate::View;
use document::text::TextLayout;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use vello_cpu::kurbo::{Affine, Rect};
use vello_cpu::peniko::{ImageQuality, ImageSampler};
use vello_cpu::{Image, ImageSource, Pixmap, RenderContext, RenderSettings, Resources};

/// Text is small when its biggest letters are at most this high (pixels).
const SMALL_PX: f64 = 7.0;
/// The kept pictures take at most this much memory; the longest unused go first.
const MOST_BYTES: usize = 48 * 1024 * 1024;
/// A picture is never larger than this (a text far too long for its frame).
const MOST_SIDE: f64 = 2000.0;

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
    kept: HashMap<(usize, i32), Kept>,
    bytes: usize,
    clock: u64,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    /// Only pictures for the window use it.
    static ON: Cell<bool> = const { Cell::new(false) };
}

/// `f` with kept pictures of small text (for the window, not for exports).
pub(crate) fn for_the_window<T>(f: impl FnOnce() -> T) -> T {
    let before = ON.replace(true);
    let out = f();
    ON.set(before);
    out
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
    if !ON.get() || *ctx.transform() != Affine::IDENTITY || layout.runs.is_empty() {
        return false;
    }
    // (Quick for big letters: only the sizes are looked at.)
    let biggest = layout.runs.iter().map(|r| r.size as f64).fold(0.0, f64::max);
    if biggest * view.scale > SMALL_PX || view.scale <= 0.0 {
        return false;
    }
    let level = view.scale.log2().ceil().clamp(-12.0, 4.0) as i32;
    let scale = 2f64.powi(level);
    let key = (Arc::as_ptr(layout) as usize, level);
    let found = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.clock += 1;
        let now = c.clock;
        c.kept.get_mut(&key).map(|k| {
            k.used = now;
            k.picture.clone()
        })
    });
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
    let r = Rect::new(left, top, left + area.width() * view.scale, top + area.height() * view.scale);
    let shrink = view.scale / scale;
    ctx.set_paint_transform(Affine::new([shrink, 0.0, 0.0, shrink, left, top]));
    ctx.set_paint(Image { image: ImageSource::Pixmap(pixmap), sampler: ImageSampler { quality: ImageQuality::Medium, ..Default::default() } });
    ctx.fill_rect(&r);
    ctx.reset_paint_transform();
    true
}

fn keep(key: (usize, i32), mut new: Kept) {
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
