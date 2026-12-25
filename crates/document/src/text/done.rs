//! Finished paragraphs, remembered (Step 22): in a long text a typed letter
//! or an object pushed over it changes a few paragraphs, and only those are
//! worked out again; the rest is put together from here. Many new paragraphs
//! at once (a pasted book) are worked out on several processor cores.

use super::flow::Para;
use super::*;
use std::hash::{Hash, Hasher};

/// A paragraph with its lines broken, its letters counted from its own top.
pub(super) struct Done {
    pub layout: Arc<parley::Layout<Ink>>,
    pub runs: Vec<GlyphRun>,
    pub lines: Vec<([f32; 4], Color)>,
    /// Where its lines start, and the room kept free at the right.
    left: f32,
    right: f32,
    cap_top: f32,
    last_baseline: f32,
}

/// What is remembered, by look and room.
#[derive(Default)]
pub(super) struct Kept {
    paragraphs: HashMap<(u64, u64), (Arc<Done>, u64)>,
    letters: usize,
    clock: u64,
    /// The letters of the latest texts laid out: the longest of them is kept
    /// whole.
    latest: std::collections::VecDeque<usize>,
}

/// As many letters are kept in any case (some 100 bytes each).
const LETTERS: usize = 200_000;
/// So many new letters are worth starting threads for.
const MANY: usize = 20_000;

impl Kept {
    pub fn get(&mut self, key: (u64, u64)) -> Option<Arc<Done>> {
        let clock = self.clock;
        self.paragraphs.get_mut(&key).map(|e| {
            e.1 = clock;
            e.0.clone()
        })
    }

    pub fn put(&mut self, key: (u64, u64), letters: usize, done: Arc<Done>) {
        if self.paragraphs.insert(key, (done, self.clock)).is_none() {
            self.letters += letters;
        }
    }

    /// A new text begins; those not used for longest go when there is too much.
    pub fn next(&mut self, letters: usize) {
        self.clock += 1;
        self.latest.push_back(letters);
        if self.latest.len() > 8 {
            self.latest.pop_front();
        }
        let longest = self.latest.iter().max().copied().unwrap_or(0);
        let room = LETTERS.max(longest + longest / 4);
        if self.letters <= room {
            return;
        }
        for age in [3, 1] {
            let clock = self.clock;
            let mut left = 0;
            self.paragraphs.retain(|_, e| {
                let stays = e.1 + age >= clock;
                left += if stays { e.0.letters() } else { 0 };
                stays
            });
            self.letters = left;
            if left <= room {
                return;
            }
        }
        self.paragraphs.clear();
        self.letters = 0;
    }
}

impl Done {
    fn letters(&self) -> usize {
        self.layout.lines().last().map_or(0, |l| l.text_range().end)
    }

    /// Adds its letters to a layout, `y` further down.
    pub fn add_to(&self, out: &mut TextLayout, y: f32) {
        out.runs.extend(self.runs.iter().map(|r| {
            let mut r = r.clone();
            r.glyphs.iter_mut().for_each(|g| g.2 += y);
            r
        }));
        out.lines.extend(self.lines.iter().map(|(r, c)| ([r[0], r[1] + y, r[2], r[3] + y], *c)));
    }
}

/// Does `work` for each item, on several cores when there is much to do
/// (`letters`), each with an engine of its own; the results in order.
pub(super) fn on_all_cores<T: Sync, R: Send>(engine: &mut Engine, items: &[T], letters: usize, work: impl Fn(&mut Engine, &T) -> R + Sync) -> Vec<R> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(items.len());
    if letters < MANY || cores < 2 {
        return items.iter().map(|i| work(engine, i)).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let helpers: Vec<Engine> = (0..cores).map(|_| engine.helper()).collect();
    let mut found: Vec<(usize, R)> = std::thread::scope(|s| {
        let threads: Vec<_> = helpers
            .into_iter()
            .map(|mut engine| {
                let (next, work) = (&next, &work);
                s.spawn(move || {
                    let mut out = Vec::new();
                    loop {
                        // (A few at a time: they are not equally long.)
                        let from = next.fetch_add(8, std::sync::atomic::Ordering::Relaxed);
                        if from >= items.len() {
                            return out;
                        }
                        for (i, item) in items.iter().enumerate().skip(from).take(8) {
                            out.push((i, work(&mut engine, item)));
                        }
                    }
                })
            })
            .collect();
        threads.into_iter().flat_map(|t| t.join().expect("a paragraph can be laid out")).collect()
    });
    found.sort_unstable_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

/// A paragraph broken at `width` (the frame's or column's).
fn finish(engine: &mut Engine, para: &Para, width: f32) -> Done {
    let (story, style) = (&*para.story, &para.story.paragraphs[0]);
    let marker = para.marker.as_ref().map(|m| marker_of(engine, story, 0, m));
    let (left, first, right) = indents(style, marker.as_ref().map(|m| m.1));
    let (layout, fits) = para.broken(engine, first, &|_| -left, &|l| l.break_all_lines(Some((width - left - right).max(1.0))));
    let mut out = TextLayout::default();
    emit(engine, &mut out, story, 0, &story.text, &layout, &fits, marker.as_ref().map(|m| (&m.0, style.indent_left.to_pt() as f32)), &|_| Some((left, 0.0)));
    let cap_top = layout.lines().next().map_or(0.0, |l| l.metrics().baseline - line_caps(&l));
    let last_baseline = layout.lines().last().map_or(0.0, |l| l.metrics().baseline);
    Done {
        cap_top,
        last_baseline,
        layout: Arc::new(layout),
        runs: out.runs,
        lines: out.lines,
        left,
        right,
    }
}

/// The paragraphs of `lay_out` for a text of a given width.
pub(super) fn lay_out_wide(engine: &mut Engine, story: &Story, width: f32) -> (TextLayout, Vec<ParagraphLayout>) {
    let fonts = engine.registered.len().to_string();
    let paras = flow::paragraphs(story, &fonts);
    let key = |engine: &Engine, p: &Para| (p.look_with(&engine.fields), width.to_bits() as u64);
    engine.done.next(story.text.len());
    let mut done: Vec<Option<Arc<Done>>> = Vec::with_capacity(paras.len());
    for p in &paras {
        let key = key(engine, p);
        done.push(engine.done.get(key));
    }
    let new: Vec<usize> = (0..paras.len()).filter(|i| done[*i].is_none()).collect();
    let letters = new.iter().map(|i| paras[*i].story.text.len()).sum();
    let made = on_all_cores(engine, &new, letters, |engine, i| Arc::new(finish(engine, &paras[*i], width)));
    for (i, d) in new.into_iter().zip(made) {
        let key = key(engine, &paras[i]);
        engine.done.put(key, paras[i].story.text.len(), d.clone());
        done[i] = Some(d);
    }
    let mut out = TextLayout::default();
    let mut kept = Vec::with_capacity(paras.len());
    let mut y = 0.0f32;
    let count = paras.len();
    for (i, (p, d)) in paras.iter().zip(done.into_iter().flatten()).enumerate() {
        let style = &p.story.paragraphs[0];
        if i > 0 {
            y += style.space_before.to_pt() as f32;
        } else {
            out.cap_top = y + d.cap_top;
        }
        out.last_baseline = y + d.last_baseline;
        out.width = out.width.max(d.left + d.layout.width() + d.right);
        d.add_to(&mut out, y);
        kept.push(ParagraphLayout { start: p.start, len: p.story.text.len(), top: y, left: d.left, layout: d.layout.clone(), lines: None });
        y += d.layout.height();
        if i + 1 < count {
            y += style.space_after.to_pt() as f32;
        }
    }
    out.height = y;
    (out, kept)
}

/// A flowing paragraph in the lines it was placed with: `made` works it out
/// (counted from its first line's top) unless the same is remembered.
/// `places`: what its lines' places are, wherever it stands.
pub(super) fn placed(engine: &mut Engine, look: u64, places: &impl Hash, letters: usize, made: impl FnOnce(&mut Engine) -> (parley::Layout<Ink>, TextLayout)) -> Arc<Done> {
    let mut h = std::hash::DefaultHasher::new();
    (places, engine.registered.len()).hash(&mut h);
    // (Never the same as a width's.)
    let key = (look, h.finish() | 1 << 63);
    if let Some(found) = engine.done.get(key) {
        return found;
    }
    let (layout, out) = made(engine);
    let done = Arc::new(Done { layout: Arc::new(layout), runs: out.runs, lines: out.lines, left: 0.0, right: 0.0, cap_top: 0.0, last_baseline: 0.0 });
    engine.done.put(key, letters, done.clone());
    done
}
