//! Text is drawn once and kept as a picture (28-30 Dec 2026). Filling the
//! outline of every letter in every frame took 60-100 ms with a book zoomed
//! out or its pages in the left panel's list.
//!
//! - Letters up to `SMALL_PX` high always come from a kept picture of the
//!   whole frame's text, made at a size of 1, 1/2, 1/4 ... pixels per point
//!   and drawn a little smaller, so zooming and scrolling use the same one.
//! - Bigger letters do so only WHILE the view moves (`Motion`): scrolling
//!   uses one made at exactly this zoom (on whole pixels, just as sharp),
//!   zooming the nearest one. At rest (once more after the last movement,
//!   `Renderer::moving`) from one made for just this place, the same to the
//!   pixel as drawn from the outlines (`draw_at_rest`). Turned text and
//!   everything exported are always drawn from their outlines.
//! - A picture belongs to what the text LOOKS like (`text::look_number`), so
//!   it stays good when a letter is typed pages before it.
//! - What is missing is made in the background (`PAINTERS`); until it is
//!   there another size of it is shown, or what the frame showed before.
//!   `prepare` makes a small one of every page ahead of time, so there is
//!   always something to show.
//! - Pictures are kept as one byte a pixel (text of one color).

use crate::View;
use document::model::Document;
use document::text::{TextFrame, TextLayout};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vello_cpu::kurbo::{Affine, Rect};
use vello_cpu::peniko::{ImageQuality, ImageSampler};
use vello_cpu::{Image, ImageSource, Pixmap, RenderContext, RenderSettings, Resources};

/// Text is small when its biggest letters are at most this high (pixels).
const SMALL_PX: f64 = 7.0;
/// Letters up to this high (pixels) come from pictures while the view moves.
const MOVING_PX: f64 = 60.0;
/// How long one picture of the window makes missing ones itself.
const BUDGET: Duration = Duration::from_millis(6);
/// The kept pictures take at most this much memory (Light mode: a quarter),
/// and those ready to draw; the longest unused go first.
const KEPT_BYTES: usize = 96 << 20;
const LIVE_BYTES: usize = 40 << 20;
/// A picture is never larger than this (a text far too long for its frame).
const MOST_SIDE: f64 = 4000.0;
/// The size made of every page ahead of time (pixels per point).
const AHEAD: f64 = 0.25;

/// What the view did since the last picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Motion {
    Still,
    Scroll,
    Zoom,
}

/// The look and the pixels per point (as bits).
type Key = (u64, u64);

/// A kept picture.
struct Kept {
    width: u16,
    height: u16,
    /// The box (points, from the frame's corner) it shows.
    area: Rect,
    /// One color: `bytes` say how much of it each pixel has; else four bytes
    /// a pixel (multiplied by alpha).
    color: Option<[u8; 3]>,
    bytes: Vec<u8>,
}

impl Kept {
    fn pixmap(&self) -> Pixmap {
        let px = match self.color {
            Some([r, g, b]) => {
                let of = |c: u8, a: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
                self.bytes.iter().flat_map(|&a| [of(r, a), of(g, a), of(b, a), a]).collect()
            }
            None => self.bytes.clone(),
        };
        let meta = vello_cpu::PixelMetadata { may_have_transparency: true, alpha_type: vello_cpu::peniko::ImageAlphaType::Alpha };
        Pixmap::from_parts(px, self.width, self.height, meta)
    }
}

#[derive(Default)]
struct Cache {
    /// None: nothing to see.
    kept: HashMap<Key, (Option<Kept>, u64)>,
    kept_bytes: usize,
    /// Ready to draw, with their boxes.
    live: HashMap<Key, (Arc<Pixmap>, Rect, u64)>,
    live_bytes: usize,
    clock: u64,
    /// The zoom of the last scrolling.
    last_exact: Option<f64>,
    /// What each frame of a flowing text showed last.
    shown: HashMap<u64, u64>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    /// Only pictures for the window use it.
    static ON: Cell<Option<Motion>> = const { Cell::new(None) };
    /// Until when this picture may make missing ones itself.
    static UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
}

// --- In the background -------------------------------------------------------

struct Job {
    key: Key,
    frame: TextFrame,
    fonts: Arc<Document>,
    scale: f64,
}

#[derive(Default)]
struct Painters {
    /// Wanted now first, ahead of time last.
    jobs: VecDeque<Job>,
    /// In `jobs` or being made.
    asked: HashSet<Key>,
    done: Vec<(Key, Option<Kept>)>,
    working: usize,
}

static PAINTERS: Mutex<Option<Painters>> = Mutex::new(None);

fn painters<T>(f: impl FnOnce(&mut Painters) -> T) -> T {
    let mut p = PAINTERS.lock().unwrap_or_else(|e| e.into_inner());
    f(p.get_or_insert_with(Painters::default))
}

/// Ask for a picture. Threads start when there is work and end when there is
/// none (with all the memory they used).
fn ask(job: Job, now: bool) {
    let most = if crate::one_copy() { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4) };
    let start = painters(|p| {
        if !p.asked.insert(job.key) {
            // Asked for ahead of time, and wanted now: it goes first.
            if let (true, Some(i)) = (now, p.jobs.iter().position(|j| j.key == job.key)) {
                if let Some(j) = p.jobs.remove(i) {
                    p.jobs.push_front(j);
                }
            }
            return false;
        }
        if now { p.jobs.push_front(job) } else { p.jobs.push_back(job) }
        let start = p.working < most;
        p.working += start as usize;
        start
    });
    if start && std::thread::Builder::new().name("text".into()).spawn(paint_on).is_err() {
        painters(|p| p.working -= 1);
    }
}

fn paint_on() {
    loop {
        let job = painters(|p| {
            let job = p.jobs.pop_front();
            p.working -= job.is_none() as usize;
            job
        });
        let Some(job) = job else { break };
        // (Whatever happens in one text, the others go on.)
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let layout = document::text::layout(&job.fonts, &job.frame);
            make(&layout, &job.fonts, job.scale)
        }));
        let last = painters(|p| {
            p.asked.remove(&job.key);
            p.done.push((job.key, made.ok().flatten()));
            // (The window is told now and then, not for every page.)
            p.jobs.is_empty() || p.done.len() >= 8 || p.done.len() == 1
        });
        if last {
            crate::tell_ready();
        }
    }
    crate::give_back_memory();
}

/// The fonts of a document, for the background (the same one again while
/// they do not change).
fn fonts_of(doc: &Document) -> Arc<Document> {
    thread_local! {
        static LAST: RefCell<Option<Arc<Document>>> = const { RefCell::new(None) };
    }
    LAST.with(|l| {
        let mut l = l.borrow_mut();
        match &*l {
            Some(d) if d.font_data.len() == doc.font_data.len() && d.font_data.keys().eq(doc.font_data.keys()) => d.clone(),
            _ => {
                let mut fonts = Document::new();
                fonts.font_data = doc.font_data.clone();
                l.insert(Arc::new(fonts)).clone()
            }
        }
    })
}

/// Makes small pictures of pages that have none yet, a few at a time (call
/// it when nothing else is going on; `on_pictures_ready` tells when they are
/// done). True: there may be more.
pub fn prepare(doc: &Document) -> bool {
    take_done();
    if painters(|p| !p.jobs.is_empty()) {
        return true;
    }
    thread_local! {
        /// When nothing was missing: not looked again right away.
        static COMPLETE: Cell<Option<Instant>> = const { Cell::new(None) };
    }
    if COMPLETE.get().is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
        return false;
    }
    let mut asked = 0;
    let lists = doc.items().flat_map(|(_, pages, _)| pages).map(|p| &p.objects);
    for list in lists {
        for o in list {
            let document::model::ObjectKind::Text(t) = &o.kind else { continue };
            // (Long texts only: a short one is made in no time.)
            if o.hidden || t.flow.placed().is_none() || document::text::depends_on_page(t) {
                continue;
            }
            let look = document::text::look_number(doc, t);
            let key = (look, AHEAD.to_bits());
            if !CACHE.with(|c| c.borrow().kept.contains_key(&key)) {
                ask(Job { key, frame: t.clone(), fonts: fonts_of(doc), scale: AHEAD }, false);
                asked += 1;
                if asked >= 64 {
                    return true;
                }
            }
        }
    }
    COMPLETE.set((asked == 0).then(Instant::now));
    asked > 0
}

/// Takes over what the background made.
fn take_done() {
    for (key, kept) in painters(|p| std::mem::take(&mut p.done)) {
        keep(key, kept);
    }
}

// --- Drawing -------------------------------------------------------------------

/// `f` with kept pictures of text (for the window, not for exports).
pub(crate) fn for_the_window<T>(motion: Motion, f: impl FnOnce() -> T) -> T {
    take_done();
    let before = ON.replace(Some(motion));
    UNTIL.set(Some(Instant::now() + BUDGET));
    let out = f();
    ON.set(before);
    out
}

/// The box around the letters and lines (points, from the frame's corner).
fn extent(layout: &TextLayout) -> Option<Rect> {
    let mut all: Option<Rect> = None;
    let mut add = |r: Rect| all = Some(all.map_or(r, |a| a.union(r)));
    for run in &layout.runs {
        let s = run.size as f64;
        for &(_, x, y) in &run.glyphs {
            add(Rect::new(x as f64 - s, y as f64 - 1.5 * s, x as f64 + 2.0 * s, y as f64 + s));
        }
    }
    for (r, _) in &layout.lines {
        add(Rect::new(r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64));
    }
    all
}

/// The picture of a text (None: nothing to see, or too large to keep).
fn make(layout: &TextLayout, doc: &Document, scale: f64) -> Option<Kept> {
    let area = extent(layout)?;
    let (w, h) = ((area.width() * scale).ceil() + 1.0, (area.height() * scale).ceil() + 1.0);
    if w > MOST_SIDE || h > MOST_SIDE {
        return None;
    }
    let shown = Rect::new(area.x0, area.y0, area.x0 + w / scale, area.y0 + h / scale);
    let mut kept = make_in(layout, doc, Rect::new(0.0, 0.0, w, h), &View { scale, left: -area.x0 * scale, top: -area.y0 * scale })?;
    kept.area = shown;
    Some(kept)
}

/// A picture as large as `area` (pixels, kept as its box) through `view`.
fn make_in(layout: &TextLayout, doc: &Document, area: Rect, view: &View) -> Option<Kept> {
    let (width, height) = (area.width().max(1.0) as u16, area.height().max(1.0) as u16);
    let settings = RenderSettings { num_threads: 0, ..RenderSettings::default() };
    let mut own = RenderContext::new_with(width, height, settings);
    crate::draw_letters(&mut own, doc, layout, (0.0, 0.0), view);
    own.flush();
    let mut pixmap = Pixmap::new(width, height);
    own.render(&mut pixmap, &mut Resources::new());
    let mut colors = layout.runs.iter().map(|r| r.color).chain(layout.lines.iter().map(|l| l.1));
    let first = colors.next()?;
    let color = colors.all(|c| c == first).then_some([first.r, first.g, first.b]);
    let px = pixmap.data_as_u8_slice();
    let bytes = if color.is_some() { px.as_chunks::<4>().0.iter().map(|p| p[3]).collect() } else { px.to_vec() };
    Some(Kept { width, height, area, color, bytes })
}

/// The picture with this key, ready to draw: Some(None) = nothing to see.
fn find(key: Key) -> Option<Option<(Arc<Pixmap>, Rect)>> {
    CACHE.with(|c| {
        let c = &mut *c.borrow_mut();
        c.clock += 1;
        if let Some((p, area, used)) = c.live.get_mut(&key) {
            *used = c.clock;
            return Some(Some((p.clone(), *area)));
        }
        let (kept, used) = c.kept.get_mut(&key)?;
        *used = c.clock;
        let Some(kept) = kept else { return Some(None) };
        let (pixmap, area) = (Arc::new(kept.pixmap()), kept.area);
        c.live_bytes += kept.width as usize * kept.height as usize * 4;
        c.live.insert(key, (pixmap.clone(), area, c.clock));
        let most = LIVE_BYTES >> (2 * crate::one_copy() as usize);
        if c.live_bytes > most {
            let mut order: Vec<_> = c.live.iter().map(|(k, v)| (v.2, *k)).collect();
            order.sort();
            for (_, k) in order {
                if c.live_bytes <= most * 3 / 4 || k == key {
                    break;
                }
                if let Some((p, ..)) = c.live.remove(&k) {
                    c.live_bytes -= p.width() as usize * p.height() as usize * 4;
                }
            }
        }
        Some(Some((pixmap, area)))
    })
}

fn keep(key: Key, kept: Option<Kept>) {
    CACHE.with(|c| {
        let c = &mut *c.borrow_mut();
        c.clock += 1;
        c.kept_bytes += kept.as_ref().map_or(0, |k| k.bytes.len());
        if let Some((Some(old), _)) = c.kept.insert(key, (kept, c.clock)) {
            c.kept_bytes -= old.bytes.len();
        }
        let most = KEPT_BYTES >> (2 * crate::one_copy() as usize);
        if c.kept_bytes > most || c.kept.len() > 40_000 {
            // The big ones first: the small one of every page stays longest.
            let mut order: Vec<_> = c.kept.iter().map(|(k, v)| (k.1 == AHEAD.to_bits(), v.1, *k)).collect();
            order.sort();
            for (_, _, k) in order {
                if c.kept_bytes <= most * 3 / 4 && c.kept.len() <= 30_000 {
                    break;
                }
                if let Some((Some(gone), _)) = c.kept.remove(&k) {
                    c.kept_bytes -= gone.bytes.len();
                }
            }
        }
    });
}

/// The view rests: big letters exactly as if drawn from their outlines, at
/// the same part of a pixel, from a picture of just this zoom and place. So
/// only text that changed is drawn anew, not all there is at every mouse
/// movement or typed letter.
fn draw_at_rest(ctx: &mut RenderContext, doc: &Document, frame: &TextFrame, view: &View, look: u64) -> bool {
    // (A page much larger than the window: only its lines in view are drawn.)
    let most = 1.5 * ctx.width().max(ctx.height()) as f64;
    if frame.width.to_pt() * view.scale > most || frame.height.to_pt() * view.scale > most {
        return false;
    }
    let corner = (view.left + frame.x.to_pt() * view.scale, view.top + frame.y.to_pt() * view.scale);
    let whole = (corner.0.floor(), corner.1.floor());
    let part = (((corner.0 - whole.0) * 256.0).round(), ((corner.1 - whole.1) * 256.0).round());
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        ("rest", view.scale.to_bits(), part.0 as i64, part.1 as i64).hash(&mut h);
        (look, h.finish())
    };
    let found = find(key).or_else(|| {
        let layout = document::text::layout(doc, frame);
        let Some(area) = extent(&layout) else {
            keep(key, None);
            return Some(None);
        };
        // Its box in whole pixels from the frame's corner.
        let part = (part.0 / 256.0, part.1 / 256.0);
        let (x0, y0) = ((area.x0 * view.scale + part.0).floor(), (area.y0 * view.scale + part.1).floor());
        let (x1, y1) = ((area.x1 * view.scale + part.0).ceil(), (area.y1 * view.scale + part.1).ceil());
        if x1 - x0 > 2.0 * most || y1 - y0 > 2.0 * most {
            return None;
        }
        keep(key, make_in(&layout, doc, Rect::new(x0, y0, x1, y1), &View { scale: view.scale, left: part.0 - x0, top: part.1 - y0 }));
        find(key)
    });
    let Some(picture) = found else { return false };
    if let Some(n) = document::text::frame_number(frame) {
        CACHE.with(|c| c.borrow_mut().shown.insert(n, look));
    }
    let Some((pixmap, area)) = picture else { return true };
    let (left, top) = (whole.0 + area.x0, whole.1 + area.y0);
    ctx.set_paint_transform(Affine::translate((left, top)));
    let r = Rect::new(left, top, left + pixmap.width() as f64, top + pixmap.height() as f64);
    ctx.set_paint(Image { image: ImageSource::Pixmap(pixmap), sampler: ImageSampler { quality: ImageQuality::Low, ..Default::default() } });
    ctx.fill_rect(&r);
    ctx.reset_paint_transform();
    true
}

/// Draws the text from a kept picture. False: it has to be drawn the usual
/// way, from its outlines.
pub(crate) fn draw(ctx: &mut RenderContext, doc: &Document, frame: &TextFrame, view: &View) -> bool {
    let Some(motion) = ON.get() else { return false };
    if *ctx.transform() != Affine::IDENTITY || view.scale <= 0.0 {
        return false;
    }
    let biggest = document::text::biggest_letters(frame) * view.scale;
    let small = biggest <= SMALL_PX;
    if !small && biggest > MOVING_PX {
        return false;
    }
    let look = document::text::look_number(doc, frame);
    if !small && motion == Motion::Still {
        return draw_at_rest(ctx, doc, frame, view, look);
    }
    let level = 2f64.powi(view.scale.log2().ceil().clamp(-12.0, 6.0) as i32);
    // Scrolling: at exactly this zoom. Else a size that serves many zooms
    // (or, zooming, the one last scrolled with, while that is near enough).
    let exact = !small && motion == Motion::Scroll;
    let wanted = if exact { view.scale } else { level };
    let at = |look: u64, scale: f64| find((look, scale.to_bits())).map(|p| (scale, p));
    let near = || {
        let last = CACHE.with(|c| c.borrow().last_exact);
        last.filter(|s| motion == Motion::Zoom && (0.5..2.0).contains(&(s / view.scale))).and_then(|s| at(look, s))
    };
    let mut found = at(look, wanted).or_else(near);
    if found.is_none() {
        let time = UNTIL.get().is_some_and(|t| Instant::now() < t);
        if time || document::text::depends_on_page(frame) || frame.flow.placed().is_none() {
            let layout = document::text::layout(doc, frame);
            keep((look, wanted.to_bits()), make(&layout, doc, wanted));
            found = at(look, wanted);
        } else {
            ask(Job { key: (look, wanted.to_bits()), frame: frame.clone(), fonts: fonts_of(doc), scale: wanted }, true);
            // For now another size of it, or what this frame showed before.
            let any = |look: u64| [level, level * 0.5, level * 2.0, AHEAD, level * 0.25, level * 4.0].into_iter().find_map(|s| at(look, s).filter(|(_, p)| p.is_some()));
            let before = document::text::frame_number(frame).and_then(|n| CACHE.with(|c| c.borrow().shown.get(&n).copied()));
            found = any(look).or_else(|| before.and_then(any));
            if found.is_none() {
                // Nothing yet (the first moments after opening): it comes.
                return true;
            }
        }
    }
    let Some((scale, picture)) = found else { return false };
    if let Some(n) = document::text::frame_number(frame) {
        CACHE.with(|c| c.borrow_mut().shown.insert(n, look));
    }
    let Some((pixmap, area)) = picture else { return false };
    let exact = exact && scale == view.scale;
    let (fx, fy) = (frame.x.to_pt(), frame.y.to_pt());
    let (left, top) = (view.left + (fx + area.x0) * view.scale, view.top + (fy + area.y0) * view.scale);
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
