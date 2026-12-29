//! Text that flows (Step 22): through the columns of a frame, from frame to
//! frame, and round objects (`wrap`). First every line gets its place
//! (`place_story`, a measuring step: nothing is drawn); each frame then
//! keeps the paragraphs it shows with the places of their lines (`Piece`),
//! and is laid out from them alone (`lay_out_piece`), for the screen, the
//! PDF and the cursor.
//!
//! parley breaks the lines, one at a time, at the width free at their
//! height; two lines beside each other (left and right of an object) are two
//! lines to it. Its own up-down positions are left as they are (one below
//! the other) and each line is moved to its real place afterwards, so its
//! cursor and selection tools work as always (`Shown`).

use super::*;
use crate::flow::{Piece, PieceParagraph, Spot, StartsIn};
use crate::wrap::{Area, WrapSide};
use std::hash::{Hash, Hasher};

/// A column text can go into.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Slot {
    /// The frame it is in (counted along the linked frames) and its page.
    pub frame: usize,
    pub page: usize,
    /// Left edge in the frame, width and height (points; infinite: the
    /// frame grows with its text).
    pub x: f32,
    pub width: f32,
    pub height: f32,
    /// What page numbers and counts show there.
    pub fields: (String, String),
    pub blocks: Arc<Vec<Block>>,
}

/// An object pushing the text, in the frame's own positions.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Block {
    pub area: Area,
    /// The area's box (asked for every line of a text: not measured anew).
    bounds: [f64; 4],
    pub side: WrapSide,
    pub jump: bool,
}

impl Block {
    pub fn new(area: Area, side: WrapSide, jump: bool) -> Block {
        Block { bounds: area.bounds(), area, side, jump }
    }

    pub fn bounds(&self) -> [f64; 4] {
        self.bounds
    }
}

/// A line's place shown in one frame: how far it moves from where parley put
/// it, its real top and height, and its column's edges.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shown {
    pub here: bool,
    pub down: f32,
    pub top: f32,
    pub height: f32,
    pub left: f32,
    pub right: f32,
    pub column: u32,
}

impl Slot {
    /// The free stretches between two heights, from `left` to `right`,
    /// leaving out cut-off ones narrower than `least`.
    fn free(&self, y0: f32, y1: f32, left: f32, right: f32, least: f32) -> Vec<(f32, f32)> {
        let mut free = vec![(left as f64, right as f64)];
        for block in self.blocks.iter() {
            if block.bounds[1] >= y1 as f64 || block.bounds[3] <= y0 as f64 {
                continue;
            }
            let Some((a, b)) = block.area.across(y0 as f64, y1 as f64) else { continue };
            if b <= left as f64 || a >= right as f64 {
                continue;
            }
            if block.jump {
                return Vec::new();
            }
            let (a, b) = match block.side {
                WrapSide::Both => (a, b),
                WrapSide::Left => (a, f64::MAX),
                WrapSide::Right => (f64::MIN, b),
                WrapSide::Wider => {
                    let whole = block.bounds;
                    if whole[0] - left as f64 >= right as f64 - whole[2] { (a, f64::MAX) } else { (f64::MIN, b) }
                }
            };
            free = free
                .into_iter()
                .flat_map(|(l, r)| if b <= l || a >= r { vec![(l, r)] } else { vec![(l, a.min(r)), (b.max(l), r)] })
                .collect();
        }
        let whole = |f: &(f64, f64)| f.0 == left as f64 && f.1 == right as f64;
        free.retain(|f| whole(f) || f.1 - f.0 >= least as f64);
        free.into_iter().map(|(l, r)| (l as f32, r as f32)).collect()
    }

    /// Does anything push text between two heights of this column?
    fn pushed(&self, y0: f32, y1: f32) -> bool {
        self.blocks.iter().any(|b| {
            let r = b.bounds;
            r[1] < y1 as f64 && r[3] > y0 as f64 && r[2] > self.x as f64 && r[0] < (self.x + self.width) as f64
        })
    }
}

/// Where the next line goes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    slot: usize,
    y: f32,
    /// Nothing stands in this column above it.
    top: bool,
}

/// One paragraph of a text, on its own.
pub(super) struct Para {
    pub start: usize,
    pub story: Arc<Story>,
    pub marker: Option<String>,
    has_fields: bool,
    look: u64,
}

/// A placed paragraph.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlacedPara {
    pub start: usize,
    pub story: Arc<Story>,
    pub marker: Option<String>,
    pub fields: (String, String),
    pub look: u64,
    pub spots: Arc<Vec<Spot>>,
    /// It must start in the next column (or frame, page): there is none.
    pub wants_next: bool,
}

/// The columns, asked for one after the other; more can be made (pages
/// added for the text).
pub(crate) struct Slots<'a> {
    pub ready: Vec<Slot>,
    pub more: &'a mut dyn FnMut(usize) -> Vec<Slot>,
}

impl Slots<'_> {
    fn has(&mut self, i: usize) -> bool {
        while self.ready.len() <= i {
            let frame = self.ready.last().map_or(0, |s| s.frame + 1);
            let new = (self.more)(frame);
            if new.is_empty() {
                return false;
            }
            self.ready.extend(new);
        }
        true
    }
}

/// A paragraph's lines at a width with nothing in the way: heights and ends.
struct Measured {
    width: f32,
    /// (height, end in bytes)
    lines: Vec<(f32, u32)>,
    caps: f32,
    last_baseline: f32,
}

thread_local! {
    /// (paragraph look, width) -> its lines.
    static MEASURED: RefCell<HashMap<(u64, u32), Arc<Measured>>> = RefCell::new(HashMap::new());
}
const MEASURED_KEPT: usize = 60_000;

thread_local! {
    /// The long texts split last, and what they were split into.
    #[allow(clippy::type_complexity)]
    static SPLIT: RefCell<Vec<(Story, String, Arc<Vec<Para>>)>> = const { RefCell::new(Vec::new()) };
}

/// `paragraphs`, remembered for long texts: while an object is dragged over
/// a book the text itself stays the same.
fn paragraphs_again(story: &Story, fonts: &str) -> Arc<Vec<Para>> {
    if story.text.len() < 20_000 {
        return Arc::new(paragraphs(story, fonts));
    }
    SPLIT.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(found) = s.iter().find(|e| e.0 == *story && e.1 == fonts) {
            return found.2.clone();
        }
        // After a typed letter nearly all of them are the same as before.
        let before = s.iter().rev().find(|e| e.1 == fonts).map(|e| e.2.clone());
        let made = Arc::new(paragraphs_like(story, fonts, before.as_deref().map_or(&[], |b| &b[..])));
        if s.len() >= 2 {
            s.remove(0);
        }
        s.push((story.clone(), fonts.to_string(), made.clone()));
        made
    })
}

/// The paragraphs of a story, each as a story of its own.
pub(super) fn paragraphs(story: &Story, fonts: &str) -> Vec<Para> {
    paragraphs_like(story, fonts, &[])
}

/// `paragraphs`, taking over those of `before` (an earlier version of the
/// text) that did not change: counted from the start, or from the end.
fn paragraphs_like(story: &Story, fonts: &str, before: &[Para]) -> Vec<Para> {
    let mut out: Vec<Para> = Vec::new();
    let numbers = list_numbers(&story.paragraphs);
    // (Neighbours mostly look the same: written out only when they differ.)
    let mut looks: Vec<u64> = Vec::with_capacity(story.runs.len());
    for (i, r) in story.runs.iter().enumerate() {
        looks.push(if i > 0 && story.runs[i - 1].style == r.style { looks[i - 1] } else { hash_of(&format!("{:?}", r.style)) });
    }
    let mut last_style: Option<(ParagraphStyle, String)> = None;
    let count = story.text.split('\n').count();
    let (mut run, mut run_start) = (0usize, 0usize);
    let mut start = 0;
    for (i, text) in story.text.split('\n').enumerate() {
        let end = start + text.len();
        let style = story.paragraphs.get(i).cloned().unwrap_or_else(ParagraphStyle::standard);
        // The runs from the one holding the paragraph's start.
        while run + 1 < story.runs.len() && run_start + story.runs[run].len <= start {
            run_start += story.runs[run].len;
            run += 1;
        }
        let mut runs = Vec::new();
        let (mut k, mut at) = (run, run_start);
        while k < story.runs.len() && (at < end || (runs.is_empty() && text.is_empty())) {
            let r = &story.runs[k];
            let len = (at + r.len).min(end).saturating_sub(at.max(start));
            if len > 0 || text.is_empty() {
                runs.push((len, k));
            }
            at += r.len;
            k += 1;
        }
        let marker = (!style.list.is_none()).then(|| list_marker(style.list, numbers[i]));
        let same = |old: &&Para| {
            let s = &old.story;
            s.text == text
                && old.marker == marker
                && s.paragraphs[0] == style
                && s.runs.len() == runs.len()
                && s.runs.iter().zip(&runs).all(|(a, (len, k))| a.len == *len && a.style == story.runs[*k].style)
        };
        let from_end = (before.len() + i).checked_sub(count).and_then(|k| before.get(k));
        if let Some(old) = before.get(i).filter(same).or(from_end.filter(same)) {
            out.push(Para { start, has_fields: old.has_fields, story: old.story.clone(), marker, look: old.look });
            start = end + 1;
            continue;
        }
        if last_style.as_ref().is_none_or(|(s, _)| *s != style) {
            last_style = Some((style.clone(), format!("{style:?}")));
        }
        let mut h = std::hash::DefaultHasher::new();
        (text, last_style.as_ref().map(|(_, t)| t.as_str()), fonts).hash(&mut h);
        for (len, k) in &runs {
            (len, looks[*k]).hash(&mut h);
        }
        marker.hash(&mut h);
        let runs = runs.into_iter().map(|(len, k)| Run { len, style: story.runs[k].style.clone() }).collect();
        out.push(Para {
            start,
            has_fields: has_fields(text),
            story: Arc::new(Story { text: text.to_string(), runs, paragraphs: vec![style] }),
            marker,
            look: h.finish(),
        });
        start = end + 1;
    }
    out
}

thread_local! {
    /// Paragraph look -> the font files its letters come from.
    static FONTS: RefCell<HashMap<u64, Arc<Vec<String>>>> = RefCell::new(HashMap::new());
}

fn remember_fonts(look: u64, keys: Arc<Vec<String>>) {
    FONTS.with(|f| {
        let mut f = f.borrow_mut();
        if f.len() >= MEASURED_KEPT {
            f.clear();
        }
        f.insert(look, keys);
    });
}

/// The font files a piece's letters come from (some more than once).
/// Remembered paragraph by paragraph: after a typed letter only one is new.
pub(super) fn for_fonts_of(doc: &Document, piece: &Piece, add: &mut dyn FnMut(&String)) {
    for p in &piece.paragraphs {
        let known = FONTS.with(|f| f.borrow().get(&p.look).cloned());
        let keys = known.unwrap_or_else(|| {
            let laid = ENGINE.with(|cell| {
                let mut slot = cell.borrow_mut();
                let engine = slot.get_or_insert_with(Engine::new);
                for (k, bytes) in &doc.font_data {
                    engine.register(k, bytes.clone());
                }
                engine.fields = p.fields.clone();
                lay_out(engine, &p.story, None).0
            });
            let mut keys: Vec<String> = Vec::new();
            for r in &laid.runs {
                if !keys.contains(&r.font_key) {
                    keys.push(r.font_key.clone());
                }
            }
            let keys = Arc::new(keys);
            remember_fonts(p.look, keys.clone());
            keys
        });
        keys.iter().for_each(&mut *add);
    }
}

fn hash_of(v: &impl Hash) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// The paragraphs' letters before the lines are broken, kept while a width is
/// being dragged (`keep_shaped`): only the lines are broken anew then. (Not
/// kept otherwise: some 100 bytes a letter.)
#[allow(clippy::type_complexity)]
static SHAPED: std::sync::Mutex<Option<HashMap<u64, Arc<parley::Layout<Ink>>>>> = std::sync::Mutex::new(None);

pub fn keep_shaped(on: bool) {
    let mut kept = SHAPED.lock().unwrap_or_else(|e| e.into_inner());
    if on != kept.is_some() {
        *kept = on.then(HashMap::new);
    }
}

fn shaped(para: &Para) -> Option<Arc<parley::Layout<Ink>>> {
    SHAPED.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(&para.look).cloned()
}

fn remember_shaped(para: &Para, layout: &parley::Layout<Ink>) {
    if para.has_fields || para.look == 0 {
        return;
    }
    if let Some(kept) = SHAPED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        kept.insert(para.look, Arc::new(layout.clone()));
    }
}

/// What a paragraph's lines depend on besides the free room.
struct Setting<'a> {
    para: &'a Para,
    left: f32,
    first: f32,
    right: f32,
    /// The smallest useful stretch beside an object.
    least: f32,
    guess: f32,
}

impl Para {
    /// Its look with what page numbers show in it.
    pub(super) fn look_with(&self, fields: &(String, String)) -> u64 {
        if self.has_fields { hash_of(&(self.look, fields)) } else { self.look }
    }

    fn style(&self) -> &ParagraphStyle {
        &self.story.paragraphs[0]
    }

    fn setting(&self, engine: &mut Engine) -> Setting<'_> {
        let hang = self.marker.as_ref().map(|m| marker_of(engine, &self.story, 0, m).1);
        let (left, first, right) = indents(self.style(), hang);
        let size = self.story.runs.iter().map(|r| r.style.size.to_pt() as f32).fold(1.0, f32::max);
        Setting { para: self, left, first, right, least: (size * 2.5).max(14.0), guess: size * 1.2 }
    }

    /// Its layout with the lines broken by `breaker`.
    pub(super) fn broken(&self, engine: &mut Engine, first: f32, column: &dyn Fn(usize) -> f32, breaker: &dyn Fn(&mut parley::Layout<Ink>)) -> (parley::Layout<Ink>, Vec<TabFit>) {
        let style = self.style().clone();
        let text = &self.story.text;
        let setup = |layout: &mut parley::Layout<Ink>| {
            set_up(layout, &style, first);
            breaker(layout);
        };
        if text.contains('\t') {
            return tabbed(engine, &self.story, 0, text, &style, &|i| -column(i), &setup);
        }
        let mut layout = match shaped(self) {
            Some(known) => (*known).clone(),
            None => {
                let made = lay_out_paragraph(engine, &self.story, 0, text, style.clone(), &[]);
                remember_shaped(self, &made);
                made
            }
        };
        setup(&mut layout);
        (layout, Vec::new())
    }

    fn measured(&self, engine: &mut Engine, s: &Setting, width: f32, fields: &(String, String)) -> Arc<Measured> {
        let key = (self.look_with(fields), width.to_bits());
        if let Some(found) = MEASURED.with(|m| m.borrow().get(&key).cloned()) {
            return found;
        }
        let (made, fonts) = self.measure(engine, s, width);
        self.remember(key, Arc::new(made), fonts)
    }

    /// Its lines at a width, and the font files of its letters.
    fn measure(&self, engine: &mut Engine, s: &Setting, width: f32) -> (Measured, Vec<String>) {
        let room = (width - s.left - s.right).max(1.0);
        let (layout, _) = self.broken(engine, s.first, &|_| -s.left, &|l| l.break_all_lines(Some(room)));
        let mut fonts: Vec<String> = Vec::new();
        for run in layout.lines().flat_map(|l| l.runs().map(|r| r.font().data.id()).collect::<Vec<_>>()) {
            if let Some(key) = engine.keys.get(&run).filter(|k| !fonts.contains(k)) {
                fonts.push(key.clone());
            }
        }
        let measured = Measured {
            width,
            lines: layout.lines().map(|l| (l.metrics().line_height, l.text_range().end as u32)).collect(),
            caps: layout.lines().next().map_or(0.0, |l| l.metrics().baseline - line_caps(&l)),
            last_baseline: layout.lines().last().map_or(0.0, |l| l.metrics().block_max_coord - l.metrics().baseline),
        };
        (measured, fonts)
    }

    fn remember(&self, key: (u64, u32), made: Arc<Measured>, fonts: Vec<String>) -> Arc<Measured> {
        MEASURED.with(|m| {
            let mut m = m.borrow_mut();
            if m.len() >= MEASURED_KEPT {
                m.clear();
            }
            m.insert(key, made.clone());
        });
        // (Markers, numbers and tab leaders can have other fonts: those are
        // looked up in `for_fonts_of`.)
        if self.marker.is_none() && !self.has_fields && !self.story.text.contains('\t') {
            remember_fonts(self.look, Arc::new(fonts));
        }
        made
    }
}

/// Many new paragraphs (a pasted text, another font): all measured at once.
fn measure_new(engine: &mut Engine, paras: &[Para], width: f32) {
    let new: Vec<&Para> = MEASURED.with(|m| {
        let m = m.borrow();
        paras.iter().filter(|p| !p.has_fields && !m.contains_key(&(p.look, width.to_bits()))).collect()
    });
    // (All of them must fit into what is remembered.)
    if new.len() < 16 || paras.len() > MEASURED_KEPT / 2 {
        return;
    }
    let letters = new.iter().map(|p| p.story.text.len()).sum();
    let made = done::on_all_cores(engine, &new, letters, |engine, p| {
        let s = p.setting(engine);
        p.measure(engine, &s, width)
    });
    for (p, (m, fonts)) in new.into_iter().zip(made) {
        p.remember((p.look, width.to_bits()), Arc::new(m), fonts);
    }
}

/// Places a paragraph's lines from `from` on. `breaks`: after so many lines
/// the text goes on in the next column.
fn place_paragraph(engine: &mut Engine, s: &Setting, slots: &mut Slots, from: Place, breaks: &[usize]) -> (Vec<Spot>, Place) {
    if let Some(done) = place_plainly(engine, s, slots, from, breaks) {
        return done;
    }
    let spots: RefCell<Vec<Spot>> = RefCell::new(Vec::new());
    let end = std::cell::Cell::new(from);
    let slots = RefCell::new(slots);
    let hanging = s.para.style().indent_first.units() < 0;
    let breaker = |layout: &mut parley::Layout<Ink>| {
        let mut out: Vec<Spot> = Vec::new();
        let mut at = from;
        let mut guess = s.guess;
        let mut slots = slots.borrow_mut();
        let mut lines = layout.break_lines();
        lines.state_mut().set_layout_max_advance(f32::INFINITY);
        while !lines.is_done() {
            if breaks.contains(&out.len()) && !at.top && slots.has(at.slot + 1) {
                at = Place { slot: at.slot + 1, y: 0.0, top: true };
            }
            let last = !slots.has(at.slot + 1);
            let slot = slots.ready[at.slot].clone();
            let (x0, x1) = (slot.x + s.left, slot.x + slot.width - s.right);
            let row_state = lines.state().clone();
            let row = out.len();
            let stretches = slot.free(at.y, at.y + guess, x0, x1.max(x0 + 1.0), s.least);
            let mut higher = None;
            for &(l, r) in &stretches {
                if lines.is_done() {
                    break;
                }
                let state = lines.state().clone();
                // Lines after the first of a hanging paragraph start further
                // in; a second stretch of one row does not.
                let back = if hanging && out.len() > row { s.first.min(l - x0).max(0.0) } else { 0.0 };
                let (x, width) = (l - back, (r - l + back).max(1.0));
                lines.state_mut().set_line_x(x);
                lines.state_mut().set_line_max_advance(width);
                let Some(parley::layout::YieldData::LineBreak(line)) = lines.break_next() else { break };
                let height = (line.line_y_end - line.line_y_start) as f32;
                if height > guess + 0.01 {
                    higher = Some(height);
                    break;
                }
                // A word too long for a stretch beside an object: not there.
                let wide = line.metrics.advance - line.metrics.hanging_advance + line.metrics.indent;
                if wide > width + 0.01 && !(l == x0 && r >= x1) {
                    lines.revert_to(state);
                    continue;
                }
                out.push(Spot { slot: at.slot as u32, column_x: slot.x, x, width, y: at.y, height, end: 0 });
            }
            if let Some(height) = higher {
                // Taller than thought: the free room may be another at that height.
                lines.revert_to(row_state);
                out.truncate(row);
                guess = height;
                continue;
            }
            let height = out[row..].iter().map(|p| p.height).fold(0.0, f32::max);
            let placed = out.len() > row;
            if !last && at.y + if placed { height } else { guess } > slot.height + 0.01 {
                lines.revert_to(row_state);
                out.truncate(row);
                at = Place { slot: at.slot + 1, y: 0.0, top: true };
                guess = s.guess;
                continue;
            }
            if !placed {
                at.y += 1.0;
                continue;
            }
            at = Place { slot: at.slot, y: at.y + height, top: false };
            guess = height;
        }
        end.set(at);
        *spots.borrow_mut() = out;
    };
    // Tabs count from their column's left edge.
    let column = |i: usize| {
        let spots = spots.borrow();
        spots.get(i).map_or(0.0, |p| slots.borrow().ready[p.slot as usize].x)
    };
    let (layout, _) = s.para.broken(engine, s.first, &column, &breaker);
    let mut spots = spots.into_inner();
    let base: Vec<f32> = layout.lines().map(|l| l.metrics().baseline - l.metrics().block_min_coord).collect();
    for (spot, line) in spots.iter_mut().zip(layout.lines()) {
        spot.end = line.text_range().end as u32;
    }
    // Lines beside each other stand on one baseline.
    let mut i = 0;
    while i < spots.len() {
        let same = |p: &Spot| (p.slot, p.y) == (spots[i].slot, spots[i].y);
        let n = spots[i..].iter().take_while(|p| same(p)).count();
        if n > 1 {
            let deepest = base[i..i + n].iter().copied().fold(0.0, f32::max);
            for k in i..i + n {
                spots[k].y += deepest - base[k];
            }
        }
        i += n;
    }
    (spots, end.get())
}

/// The quick way, when nothing is in the way and all columns it goes
/// through are equally wide: its lines are known already.
fn place_plainly(engine: &mut Engine, s: &Setting, slots: &mut Slots, from: Place, breaks: &[usize]) -> Option<(Vec<Spot>, Place)> {
    slots.has(from.slot);
    let (width, fields) = (slots.ready[from.slot].width, slots.ready[from.slot].fields.clone());
    let m = s.para.measured(engine, s, width, &fields);
    debug_assert_eq!(m.width, width);
    let mut out = Vec::with_capacity(m.lines.len());
    let mut at = from;
    let room = (width - s.left - s.right).max(1.0);
    for (i, &(height, end)) in m.lines.iter().enumerate() {
        let forced = breaks.contains(&i) && !at.top;
        // More than one step only through frames too low for a single line.
        let mut next = forced;
        while (next || at.y + height > slots.ready[at.slot].height + 0.01) && slots.has(at.slot + 1) {
            // (Something in the way further down can still matter.)
            if slots.ready[at.slot].pushed(at.y, at.y + s.guess.max(height)) {
                return None;
            }
            at = Place { slot: at.slot + 1, y: 0.0, top: true };
            next = false;
            if slots.ready[at.slot].width != width {
                return None;
            }
        }
        let slot = &slots.ready[at.slot];
        if slot.pushed(at.y, at.y + s.guess.max(height)) {
            return None;
        }
        out.push(Spot { slot: at.slot as u32, column_x: slot.x, x: slot.x + s.left, width: room, y: at.y, height, end });
        at = Place { slot: at.slot, y: at.y + height, top: false };
    }
    Some((out, at))
}

/// The rows of a placed paragraph: (column, how many lines).
fn rows(spots: &[Spot]) -> Vec<(u32, usize)> {
    let mut out: Vec<(u32, usize)> = Vec::new();
    let mut before: Option<&Spot> = None;
    for p in spots {
        // Side by side: the next stretch starts to the right, no lower than
        // the row's bottom.
        let beside = before.is_some_and(|b| b.slot == p.slot && p.y < b.y + b.height * 0.5 && (p.x > b.x || p.y <= b.y));
        match out.last_mut() {
            Some(row) if beside => row.1 += 1,
            _ => out.push((p.slot, 1)),
        }
        before = Some(p);
    }
    out
}

/// Gives every line of a story its place. `trim`: the first line's capitals
/// stand at the frame's top.
pub(crate) fn place_story(doc: &Document, story: &Story, slots: &mut Slots, trim: bool) -> Vec<PlacedPara> {
    ENGINE.with(|cell| {
        let mut cell = cell.borrow_mut();
        let engine = cell.get_or_insert_with(Engine::new);
        for (k, bytes) in &doc.font_data {
            engine.register(k, bytes.clone());
        }
        let fonts = doc.font_data.keys().map(|k| k.as_str()).collect::<Vec<_>>().join(",");
        place_in(engine, &paragraphs_again(story, &fonts), slots, trim)
    })
}

/// A long text as it was placed last: a typed letter changes one paragraph,
/// and what follows mostly lands where it was.
struct LastPlaced {
    trim: bool,
    slots: Vec<Slot>,
    starts: Vec<Place>,
    out: Vec<PlacedPara>,
}

thread_local! {
    static LAST_PLACED: RefCell<Vec<LastPlaced>> = const { RefCell::new(Vec::new()) };
}

/// Texts with at least so many paragraphs are remembered.
const LONG: usize = 40;

#[cfg(test)]
pub(crate) fn forget_placed() {
    LAST_PLACED.with(|l| l.borrow_mut().clear());
}

fn place_in(engine: &mut Engine, paras: &[Para], slots: &mut Slots, trim: bool) -> Vec<PlacedPara> {
    if paras.len() < LONG {
        return place_from(engine, paras, slots, trim, None).0;
    }
    let had = slots.ready.len();
    let last = LAST_PLACED.with(|l| {
        let mut l = l.borrow_mut();
        l.iter().position(|e| e.trim == trim && e.slots == slots.ready).map(|i| l.remove(i))
    });
    let (out, starts) = place_from(engine, paras, slots, trim, last.as_ref());
    // (Not with columns added on trial.)
    if slots.ready.len() == had {
        LAST_PLACED.with(|l| {
            let mut l = l.borrow_mut();
            if l.len() >= 2 {
                l.remove(0);
            }
            l.push(LastPlaced { trim, slots: slots.ready.clone(), starts, out: out.clone() });
        });
    }
    out
}

/// Places the paragraphs one after the other; also where each was started.
/// With `last` (the same columns), what cannot have changed is taken over.
fn place_from(engine: &mut Engine, paras: &[Para], slots: &mut Slots, trim: bool, last: Option<&LastPlaced>) -> (Vec<PlacedPara>, Vec<Place>) {
    let mut out: Vec<PlacedPara> = Vec::with_capacity(paras.len());
    // Where each paragraph was started, and the ones sent to the next column.
    let mut starts: Vec<Place> = Vec::with_capacity(paras.len());
    let mut sent = vec![false; paras.len()];
    let mut at = Place { slot: 0, y: 0.0, top: true };
    let again = |old: &PlacedPara, new: &Para| PlacedPara { start: new.start, ..old.clone() };
    // The paragraphs at the end that are the same as before, and how much
    // further on they stand now.
    let (mut same_end, mut shift) = (paras.len(), 0isize);
    let mut from_start = 0;
    if let Some(last) = last.filter(|l| l.out.len() == l.starts.len()) {
        let old = &last.out;
        let ends = old.iter().rev().zip(paras.iter().rev()).take_while(|(a, b)| a.look == b.look).count();
        (same_end, shift) = (paras.len() - ends, old.len() as isize - paras.len() as isize);
        // Everything before the first change; but a heading goes along with
        // the text after it, which may have changed.
        let mut i = old.iter().zip(paras).take_while(|(a, b)| a.look == b.look).count().min(old.len().saturating_sub(1));
        while i > 0 && paras[i - 1].style().keep_next {
            i -= 1;
        }
        // (The first paragraph is placed anew: with it all begins.)
        if i > 0 {
            out.extend(old[..i].iter().zip(paras).map(|(o, n)| again(o, n)));
            starts.extend(&last.starts[..i]);
            at = last.starts[i];
            from_start = i;
        }
    }
    slots.has(0);
    if let Some(first) = slots.ready.first() {
        measure_new(engine, paras, first.width);
    }
    let mut i = from_start;
    while i < paras.len() {
        // Unchanged from here on, and starting where it did: so does all
        // the rest. (Not right after a heading, which could still move.)
        if let Some(last) = last.filter(|_| i > 0 && i > same_end && !sent[i] && !paras[i - 1].style().keep_next) {
            let k = (i as isize + shift) as usize;
            let column = |p: &PlacedPara| p.spots.last().map(|s| s.slot);
            if last.starts[k] == at && column(&last.out[k - 1]) == column(&out[i - 1]) {
                out.extend(last.out[k..].iter().zip(&paras[i..]).map(|(o, n)| again(o, n)));
                starts.truncate(i);
                starts.extend(&last.starts[k..]);
                return (out, starts);
            }
        }
        let para = &paras[i];
        let style = para.style();
        let s = para.setting(engine);
        starts.truncate(i);
        starts.push(at);
        let mut wants_next = false;
        // Where it must start: the next column, frame or page.
        if let (Some(starts_in), true) = (style.starts, i > 0) {
            let from = out[i - 1].spots.last().map_or(0, |p| p.slot as usize);
            let (frame, page) = (slots.ready[from].frame, slots.ready[from].page);
            let mut to = from + 1;
            while slots.has(to)
                && match starts_in {
                    StartsIn::Column => false,
                    StartsIn::Frame => slots.ready[to].frame == frame,
                    StartsIn::Page => slots.ready[to].page == page,
                }
            {
                to += 1;
            }
            wants_next = to >= slots.ready.len();
            if !wants_next && to > at.slot {
                at = Place { slot: to, y: 0.0, top: true };
            }
        }
        if sent[i] && !at.top && slots.has(at.slot + 1) {
            at = Place { slot: at.slot + 1, y: 0.0, top: true };
        }
        if !at.top {
            at.y += style.space_before.to_pt() as f32;
        }
        engine.fields = slots.ready[at.slot].fields.clone();
        if i == 0 && trim {
            let width = slots.ready[0].width;
            let fields = engine.fields.clone();
            at.y = -para.measured(engine, &s, width, &fields).caps;
        }
        let from = at;
        let (mut spots, mut end) = place_paragraph(engine, &s, slots, from, &[]);
        // No line of a paragraph alone at the foot or head of a column.
        let r = rows(&spots);
        if let (Some(first), Some(last)) = (r.first().map(|r| r.0), r.last().map(|r| r.0)) {
            if first != last {
                let in_first = r.iter().filter(|r| r.0 == first).count();
                let in_last = r.iter().filter(|r| r.0 == last).count();
                let before_last = r[r.len() - in_last - 1].0;
                let in_before = r.iter().filter(|r| r.0 == before_last).count();
                let started_at_top = from.top || first as usize != from.slot;
                let next = Place { slot: from.slot + 1, y: 0.0, top: true };
                if in_first == 1 && !started_at_top {
                    (spots, end) = place_paragraph(engine, &s, slots, next, &[]);
                } else if in_last == 1 && in_before >= 3 {
                    let keep: usize = r[..r.len() - 2].iter().map(|r| r.1).sum();
                    (spots, end) = place_paragraph(engine, &s, slots, from, &[keep]);
                } else if in_last == 1 && in_before == 2 && before_last == first && !started_at_top {
                    (spots, end) = place_paragraph(engine, &s, slots, next, &[]);
                }
            }
        }
        // Headings stay with the text after them: they go along to the
        // next column (unless they already start one).
        if i > 0 && style.starts.is_none() && paras[i - 1].style().keep_next {
            let before = out[i - 1].spots.last().map(|p| p.slot);
            if before.is_some() && before != spots.first().map(|p| p.slot) {
                let mut j = i - 1;
                while j > 0 && paras[j - 1].style().keep_next && paras[j].style().starts.is_none() {
                    j -= 1;
                }
                let first = out[j].spots.first().map_or(0, |p| p.slot as usize);
                if !sent[j] && !starts[j].top && first == starts[j].slot {
                    sent[j] = true;
                    at = starts[j];
                    out.truncate(j);
                    i = j;
                    continue;
                }
            }
        }
        at = end;
        at.y += style.space_after.to_pt() as f32;
        out.push(PlacedPara {
            start: para.start,
            story: para.story.clone(),
            marker: para.marker.clone(),
            fields: if para.has_fields { engine.fields.clone() } else { Default::default() },
            look: para.look,
            spots: Arc::new(spots),
            wants_next,
        });
        i += 1;
    }
    (out, starts)
}

/// The last line's baseline, above the text's bottom (for vertical trim).
pub(crate) fn below_last_baseline(doc: &Document, story: &Story, width: f32) -> f32 {
    let last = story.text.rfind('\n').map_or(0, |i| i + 1);
    let last = story.slice(last..story.text.len());
    ENGINE.with(|cell| {
        let mut cell = cell.borrow_mut();
        let engine = cell.get_or_insert_with(Engine::new);
        let fonts = doc.font_data.keys().map(|k| k.as_str()).collect::<Vec<_>>().join(",");
        let paras = paragraphs(&last, &fonts);
        let Some(para) = paras.last() else { return 0.0 };
        let s = para.setting(engine);
        para.measured(engine, &s, width, &Default::default()).last_baseline
    })
}

/// Lays out what one frame shows.
/// (`master_fields`: the numbers of the page a master's text is shown on.)
pub(super) fn lay_out_piece(engine: &mut Engine, piece: &Piece, master_fields: &(String, String)) -> (TextLayout, Vec<ParagraphLayout>) {
    let mut out = TextLayout::default();
    let mut kept = Vec::with_capacity(piece.paragraphs.len());
    engine.done.next(piece.paragraphs.iter().map(|p| p.story.text.len()).sum());
    for p in &piece.paragraphs {
        engine.fields = if piece.master { master_fields.clone() } else { p.fields.clone() };
        let para = Para { start: p.start, story: p.story.clone(), marker: p.marker.clone(), has_fields: has_fields(&p.story.text), look: p.look };
        // Its lines' places, counted from its first line (a paragraph that
        // only moves up or down stays as it is).
        let top = p.spots.first().map_or(0.0, |s| s.y);
        let slot = p.spots.first().map_or(0, |s| s.slot);
        let marker_at = piece.column(slot).map_or(0.0, |c| c.0) + para.style().indent_left.to_pt() as f32;
        let downs = downs(&p.spots);
        let places: Vec<_> = p.spots.iter().zip(&downs).map(|(s, d)| (s.slot - slot, d.to_bits(), s.x.to_bits(), s.width.to_bits(), s.column_x.to_bits(), piece.column(s.slot).is_some())).collect();
        let look = para.look_with(&engine.fields);
        let done = done::placed(engine, look, &(places, marker_at.to_bits()), p.story.text.len(), |engine| {
            let (layout, fits) = again(engine, &para, p);
            let marker = para.marker.as_ref().map(|m| marker_of(engine, &para.story, 0, m).0);
            let lines = shown(piece, p, &layout);
            let place = |i: usize| lines.get(i).zip(downs.get(i)).filter(|l| l.0.here).map(|(l, d)| (0.0, l.down - l.top + d));
            let mut own = TextLayout::default();
            emit(engine, &mut own, &p.story, 0, &p.story.text, &layout, &fits, marker.as_ref().map(|m| (m, marker_at)), &place);
            (layout, own)
        });
        done.add_to(&mut out, top);
        let lines = shown(piece, p, &done.layout);
        for line in lines.iter().filter(|l| l.here) {
            out.height = out.height.max(line.top + line.height);
        }
        kept.push(ParagraphLayout { start: p.start, len: p.story.text.len(), top: 0.0, left: 0.0, layout: done.layout.clone(), lines: Some(lines) });
    }
    out.width = piece.width;
    (out, kept)
}

/// The paragraph broken into the lines it was placed with.
fn again(engine: &mut Engine, para: &Para, p: &PieceParagraph) -> (parley::Layout<Ink>, Vec<TabFit>) {
    let first = para.setting(engine).first;
    let breaker = |layout: &mut parley::Layout<Ink>| {
        let mut lines = layout.break_lines();
        lines.state_mut().set_layout_max_advance(f32::INFINITY);
        let mut spots = p.spots.iter();
        let mut spot = spots.next();
        while !lines.is_done() {
            let Some(s) = spot else { break };
            lines.state_mut().set_line_x(s.x);
            lines.state_mut().set_line_max_advance(s.width);
            if lines.break_next().is_none() {
                break;
            }
            // (The last place serves any line left over: nothing is lost.)
            spot = spots.next().or(spot);
        }
    };
    let column = |i: usize| p.spots.get(i).map_or(0.0, |s| s.column_x);
    para.broken(engine, first, &column, &breaker)
}

/// How far each line is below the first one. Lines right under each other are
/// counted by their heights: far down a long text the places themselves are
/// rounded a little differently at every height.
fn downs(spots: &[Spot]) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::with_capacity(spots.len());
    let mut row = 0.0f32;
    for (i, s) in spots.iter().enumerate() {
        let Some(before) = i.checked_sub(1).map(|k| spots[k]) else {
            out.push(0.0);
            row = s.height;
            continue;
        };
        let last = out[i - 1];
        let down = if s.slot != before.slot {
            s.y - spots[0].y
        } else if (s.y - before.y).abs() < 0.05 {
            last
        } else if (s.y - before.y - row).abs() < 0.05 {
            last + row
        } else {
            s.y - spots[0].y
        };
        row = if down == last { row.max(s.height) } else { s.height };
        out.push(down);
    }
    out
}

/// Where the frame shows each of its lines.
fn shown(piece: &Piece, p: &PieceParagraph, layout: &parley::Layout<Ink>) -> Vec<Shown> {
    layout
        .lines()
        .enumerate()
        .map(|(i, line)| {
            let s = p.spots[i.min(p.spots.len() - 1)];
            let column = piece.column(s.slot);
            let (left, right) = column.unwrap_or((0.0, 0.0));
            Shown { here: column.is_some(), down: s.y - line.metrics().block_min_coord, top: s.y, height: s.height, left, right, column: s.slot }
        })
        .collect()
}

impl EditLayout {
    /// The lines shown in this frame, in reading order: (paragraph, line).
    fn shown_lines(&self) -> Vec<(usize, usize, Shown)> {
        let mut out = Vec::new();
        for (p, para) in self.paragraphs.iter().enumerate() {
            for (l, line) in para.lines.iter().flatten().enumerate() {
                if line.here {
                    out.push((p, l, *line));
                }
            }
        }
        out
    }

    pub(super) fn flows(&self) -> bool {
        self.paragraphs.iter().any(|p| p.lines.is_some())
    }

    /// The cursor position nearest to a point, on the best line for it: in
    /// its column, at its height, beside it.
    pub(super) fn flow_caret_at(&self, x: f32, y: f32) -> Caret {
        let away = |v: f32, a: f32, b: f32| (a - v).max(v - b).max(0.0);
        let best = self.shown_lines().into_iter().min_by(|a, b| {
            let score = |s: &(usize, usize, Shown)| {
                let m = self.line_metrics(s.0, s.1);
                (away(x, s.2.left, s.2.right), away(y, s.2.top, s.2.top + s.2.height), away(x, m.0, m.1))
            };
            score(a).partial_cmp(&score(b)).unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some((p, l, _)) = best else { return Caret::at(self.paragraphs.first().map_or(0, |p| p.start)) };
        self.caret_on_line(p, l, x)
    }

    fn line_metrics(&self, p: usize, l: usize) -> (f32, f32) {
        self.paragraphs[p].layout.lines().nth(l).map_or((0.0, 0.0), |l| (l.metrics().inline_min_coord, l.metrics().inline_max_coord))
    }

    fn caret_on_line(&self, p: usize, l: usize, x: f32) -> Caret {
        let para = &self.paragraphs[p];
        let Some(line) = para.layout.lines().nth(l) else { return Caret::at(para.start) };
        let middle = (line.metrics().block_min_coord + line.metrics().block_max_coord) / 2.0;
        self.caret_from(para, parley::Cursor::from_point(&para.layout, x, middle))
    }

    /// The line a cursor is on, when this frame shows it.
    fn flow_line_of(&self, caret: Caret) -> Option<(usize, usize, Shown, f32)> {
        let p = self.paragraph_of(caret.index)?;
        let para = &self.paragraphs[p];
        if caret.index < para.start || caret.index > para.start + para.len {
            return None;
        }
        let b = self.cursor_in(para, caret).geometry(&para.layout, 1.0);
        let middle = ((b.y0 + b.y1) / 2.0) as f32;
        let count = para.layout.len();
        let l = para.layout.lines().position(|l| middle < l.metrics().block_max_coord).unwrap_or(count.saturating_sub(1));
        let shown = *para.lines.as_ref()?.get(l)?;
        shown.here.then_some((p, l, shown, b.x0 as f32))
    }

    pub(super) fn flow_caret_line(&self, caret: Caret) -> Option<(f32, f32, f32)> {
        let (p, l, shown, x) = self.flow_line_of(caret)?;
        let line = self.paragraphs[p].layout.lines().nth(l)?;
        let g = self.cursor_in(&self.paragraphs[p], caret).geometry(&self.paragraphs[p].layout, 1.0);
        let _ = line;
        Some((x, g.y0 as f32 + shown.down, g.y1 as f32 + shown.down))
    }

    /// One line up or down inside this frame. `goal_x` counts from the
    /// column's left edge. None: past its first or last line.
    pub(super) fn flow_up_down(&self, caret: Caret, up: bool, goal_x: Option<f32>) -> (Option<Caret>, f32) {
        let Some((p, l, now, x)) = self.flow_line_of(caret) else { return (None, goal_x.unwrap_or(0.0)) };
        let goal = goal_x.unwrap_or(x - now.left);
        let lines = self.shown_lines();
        let Some(k) = lines.iter().position(|s| (s.0, s.1) == (p, l)) else { return (None, goal) };
        // The next row: the first line past this one that is not beside it.
        let beside = |a: &Shown, b: &Shown| a.column == b.column && a.top < b.top + b.height * 0.5 && b.top < a.top + a.height * 0.5;
        let other = if up { lines[..k].iter().rev().find(|s| !beside(&s.2, &now)) } else { lines[k + 1..].iter().find(|s| !beside(&s.2, &now)) };
        let Some(row) = other.map(|s| s.2) else { return (None, goal) };
        (Some(self.nearest_on_row(&lines, &row, goal)), goal)
    }

    fn nearest_on_row(&self, lines: &[(usize, usize, Shown)], row: &Shown, goal: f32) -> Caret {
        let x = row.left + goal;
        let beside = |s: &Shown| s.column == row.column && s.top < row.top + row.height * 0.5 && row.top < s.top + s.height * 0.5;
        let away = |s: &(usize, usize, Shown)| {
            let (a, b) = self.line_metrics(s.0, s.1);
            (a - x).max(x - b).max(0.0)
        };
        let best = lines.iter().filter(|s| beside(&s.2)).min_by(|a, b| away(a).total_cmp(&away(b)));
        best.map_or(Caret::default(), |s| self.caret_on_line(s.0, s.1, x))
    }

    /// The cursor coming into this frame from the one after (`from_below`)
    /// or before it, at `goal_x` from the column's left edge.
    pub fn enter(&self, from_below: bool, goal_x: f32) -> Option<Caret> {
        let lines = self.shown_lines();
        let row = if from_below { lines.last() } else { lines.first() }?.2;
        Some(self.nearest_on_row(&lines, &row, goal_x))
    }

    pub(super) fn flow_selection_rects(&self, range: std::ops::Range<usize>) -> Vec<TextRect> {
        let mut out = Vec::new();
        for p in &self.paragraphs {
            let Some(lines) = &p.lines else { continue };
            let (a, b) = (range.start.max(p.start), range.end.min(p.start + p.len));
            if a < b {
                let s = parley::Selection::new(
                    parley::Cursor::from_byte_index(&p.layout, a - p.start, parley::Affinity::Downstream),
                    parley::Cursor::from_byte_index(&p.layout, b - p.start, parley::Affinity::Upstream),
                );
                for (r, line) in s.geometry(&p.layout) {
                    if let Some(l) = lines.get(line).filter(|l| l.here) {
                        out.push((r.x0 as f32, r.y0 as f32 + l.down, r.x1 as f32, r.y1 as f32 + l.down));
                    }
                }
            }
            if range.end > p.start + p.len && range.start <= p.start + p.len {
                if let Some(l) = lines.last().filter(|l| l.here) {
                    let g = parley::Cursor::from_byte_index(&p.layout, p.len, parley::Affinity::Upstream).geometry(&p.layout, 1.0);
                    let w = ((g.y1 - g.y0) * 0.25) as f32;
                    out.push((g.x0 as f32, g.y0 as f32 + l.down, g.x0 as f32 + w, g.y1 as f32 + l.down));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_text_is_split_as_if_for_the_first_time() {
        let style = CharStyle::standard();
        let mut story = Story::plain("One\ntwo two\n\nfour\nfive five five\nsix", style.clone(), ParagraphStyle::standard());
        let bold = CharStyle { weight: 700, ..style.clone() };
        let mut before = paragraphs(&story, "f");
        let edits: [(std::ops::Range<usize>, &str, &CharStyle); 6] = [(0..0, "a", &style), (4..4, "new\n", &bold), (9..16, "", &style), (2..3, "x\ny", &bold), (12..12, "\n", &style), (0..5, "", &style)];
        for (range, text, style) in edits {
            story = story.replace(range, text, style);
            let again = paragraphs_like(&story, "f", &before);
            let fresh = paragraphs(&story, "f");
            assert_eq!(again.len(), fresh.len());
            for (a, b) in again.iter().zip(&fresh) {
                assert_eq!((a.start, a.look, &a.marker, a.has_fields, &a.story), (b.start, b.look, &b.marker, b.has_fields, &b.story), "{:?}", story.text);
            }
            before = again;
        }
    }
}
