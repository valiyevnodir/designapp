//! Linked text frames, columns and pages added for a text (Step 22).
//!
//! **One text, many frames.** The first frame of a linked text (its "head")
//! holds the whole story and the list of the frames after it (`Links`);
//! those hold no text of their own. So typing, styles, find and replace all
//! work on the head as on any text frame. A frame in the list that is not on
//! any page (deleted) is simply passed over: undo brings it back linked.
//!
//! **What a frame shows** is worked out by `place` after every change (the
//! end of `layout::relayout`) and kept beside it, never saved: a `Piece`,
//! the paragraphs it shows and the place of each of their lines. A frame
//! that is not linked, has one column and nothing in its way has none and
//! is laid out as before.
//!
//! **Pages for a long text** (`pages_needed`, `pages_too_many`) and handing the text on when its
//! first frame is deleted (`hand_on`) are commands of their own, joined to
//! the user's step by `history`.

use crate::edit::Command;
use crate::model::{for_each_object, Document, Id, Object, ObjectKind, Page};
use crate::text::flow::{place_story, Block, PlacedPara, Slot, Slots};
use crate::text::{Story, TextFrame, TextSizing};
use crate::units::Length;
use crate::wrap::{self, Obstacle};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// Columns, links and text wrap of a text frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextFlow {
    #[serde(skip_serializing_if = "is_one")]
    pub columns: u32,
    /// Between the columns.
    #[serde(skip_serializing_if = "is_standard_gap")]
    pub gap: Length,
    /// Objects with text wrap do not push this text.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ignore_wrap: bool,
    /// On the first frame of a linked text: how it goes on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<Links>,
    /// What this frame shows (worked out, never saved).
    #[serde(skip)]
    placed: Placed,
}

/// Where a text goes on after its first frame.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Links {
    /// The frames after the first one, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<Id>,
    /// Pages are added when the text is too long, and taken away again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub add_pages: bool,
}

/// Where a paragraph must start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StartsIn {
    /// The next column (of this frame, or the next frame's first).
    Column,
    /// The next linked frame.
    Frame,
    /// The next page with a frame of this text.
    Page,
}

pub const MAX_COLUMNS: u32 = 20;

fn is_one(v: &u32) -> bool {
    *v == 1
}

fn standard_gap() -> Length {
    Length::from_mm(5.0)
}

fn is_standard_gap(v: &Length) -> bool {
    *v == standard_gap()
}

impl Default for TextFlow {
    fn default() -> Self {
        TextFlow { columns: 1, gap: standard_gap(), ignore_wrap: false, links: None, placed: Placed(None) }
    }
}

impl TextFlow {
    /// Nothing to save.
    pub fn is_plain(&self) -> bool {
        *self == TextFlow::default()
    }

    /// What the frame shows, when its text flows.
    pub fn placed(&self) -> Option<&Arc<Piece>> {
        self.placed.0.as_ref()
    }
}

/// Worked out from the rest of the document, so two frames never differ by it.
#[derive(Clone, Default)]
struct Placed(Option<Arc<Piece>>);

impl PartialEq for Placed {
    fn eq(&self, _: &Placed) -> bool {
        true
    }
}

impl std::fmt::Debug for Placed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", if self.0.is_some() { "placed" } else { "-" })
    }
}

/// The part of a flowing text one frame shows.
#[derive(Debug)]
pub struct Piece {
    /// The frame holding the text (this one, or the first of its links).
    pub head: Id,
    /// Names exactly this look (for keeping its layout).
    pub(crate) stamp: u64,
    /// The same without where in the whole text its paragraphs start: a
    /// letter typed before them changes only the stamp (for the PDF, which
    /// draws the same either way).
    pub(crate) drawn: u64,
    pub(crate) paragraphs: Vec<PieceParagraph>,
    /// The frame's columns: their numbers along the text start here, and
    /// each one's left and right edge.
    first_column: u32,
    columns: Vec<(f32, f32)>,
    pub(crate) width: f32,
    /// The bytes of the text shown here.
    pub shown: Range<usize>,
    /// How far down the text reaches (points).
    pub bottom: f32,
    /// The last frame, and the text does not fit into it.
    pub too_long: bool,
    /// A paragraph must start in the next column, frame or page, and there
    /// is none.
    pub(crate) wants_next: bool,
    /// On a master: page numbers are those of the page it is shown on.
    pub(crate) master: bool,
    /// Is this text linked (more than one frame, or pages are added)?
    pub linked: bool,
}

impl Piece {
    pub(crate) fn first_column(&self) -> u32 {
        self.first_column
    }
}

#[derive(Debug)]
pub(crate) struct PieceParagraph {
    /// Where it starts in the whole text.
    pub start: usize,
    pub story: Arc<Story>,
    pub marker: Option<String>,
    pub fields: (String, String),
    /// All its lines, also those other frames show.
    pub spots: Arc<Vec<Spot>>,
    /// Names its letters and styles (for what is remembered about it).
    pub look: u64,
}

/// The place of one line (points from its frame's top-left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spot {
    /// The column, counted along the whole text, and its left edge.
    pub slot: u32,
    pub column_x: f32,
    pub x: f32,
    pub width: f32,
    pub y: f32,
    pub height: f32,
    /// Where the line ends in its paragraph (bytes).
    pub end: u32,
}

impl Piece {
    /// The edges of a column, if it is one of this frame's.
    pub(crate) fn column(&self, slot: u32) -> Option<(f32, f32)> {
        self.columns.get(slot.checked_sub(self.first_column)? as usize).copied()
    }

    /// Shows nothing.
    pub fn is_empty(&self) -> bool {
        self.paragraphs.is_empty()
    }
}

/// Where one text frame is, for placing.
struct Seat {
    page: usize,
    order: usize,
}

/// Can a frame with this many columns and links size itself?
fn grows(t: &TextFrame) -> bool {
    t.sizing == TextSizing::AutoHeight && t.flow.columns <= 1 && t.flow.links.is_none()
}

/// The columns of a frame. `blocks`: what pushes its text.
fn slots_of(t: &TextFrame, frame: usize, page: usize, fields: (String, String), blocks: Vec<Block>, linked: bool) -> Vec<Slot> {
    let n = t.flow.columns.clamp(1, MAX_COLUMNS);
    let (width, gap) = (t.width.to_pt(), if n > 1 { t.flow.gap.to_pt().max(0.0) } else { 0.0 });
    let one = ((width - gap * (n - 1) as f64) / n as f64).max(1.0);
    let height = if grows(t) && !linked { f32::INFINITY } else { t.height.to_pt() as f32 };
    let blocks = Arc::new(blocks);
    (0..n)
        .map(|i| Slot { frame, page, x: ((one + gap) * i as f64) as f32, width: one as f32, height, fields: fields.clone(), blocks: blocks.clone() })
        .collect()
}

/// What pushes the text of a frame, in the frame's own positions.
fn blocks_for(t: &TextFrame, order: usize, obstacles: &[Obstacle]) -> Vec<Block> {
    if t.flow.ignore_wrap {
        return Vec::new();
    }
    let kind = ObjectKind::Text(t.clone_without_text());
    let turned = crate::turn::matrix_pt(&kind);
    let (x, y) = (t.x.to_pt(), t.y.to_pt());
    let mut out = Vec::new();
    for o in obstacles.iter().filter(|o| o.order > order) {
        let area = match turned {
            None => o.area.clone(),
            Some(m) => match o.area.through(m.inverse()) {
                Some(a) => a,
                None => continue,
            },
        };
        let b = area.bounds();
        // Beside or above the frame: never in the way (below it, text that
        // spills out or a growing frame can still reach it).
        if b[2] <= x || b[0] >= x + t.width.to_pt() || b[3] <= y || (b[1] >= y + t.height.to_pt() && t.sizing == TextSizing::Fixed && t.flow.links.is_some()) {
            continue;
        }
        out.push(Block::new(area.moved(-x, -y), o.side, o.jump));
    }
    out
}

impl TextFrame {
    /// The frame's box and settings without its text (cheap to copy).
    fn clone_without_text(&self) -> TextFrame {
        TextFrame {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            sizing: self.sizing,
            valign: self.valign,
            trim: self.trim,
            story: Story { text: String::new(), runs: Vec::new(), paragraphs: Vec::new() },
            flow: TextFlow { links: self.flow.links.clone(), placed: Placed(None), ..self.flow },
            turn: self.turn,
        }
    }
}

/// Every text frame of the document, in drawing order: its page (or master side) and place there.
fn seats(doc: &Document) -> HashMap<Id, Seat> {
    let mut out = HashMap::new();
    for (i, list) in doc.object_lists().enumerate() {
        let mut order = 0;
        for_each_object(list, &mut |o| {
            if matches!(o.kind, ObjectKind::Text(_)) {
                out.insert(o.id, Seat { page: i, order });
            }
            order += 1;
        });
    }
    out
}

/// Fast ways to the text frames of a document (searching for each frame of
/// a long text among all pages would take the square of the time).
struct Frames<'a> {
    by_id: HashMap<Id, &'a TextFrame>,
    seats: HashMap<Id, Seat>,
}

impl<'a> Frames<'a> {
    fn of(doc: &'a Document) -> Frames<'a> {
        let mut by_id = HashMap::new();
        fn walk<'a>(list: &'a [Object], out: &mut HashMap<Id, &'a TextFrame>) {
            for o in list {
                if let ObjectKind::Text(t) = &o.kind {
                    out.insert(o.id, t);
                }
                walk(o.children(), out);
            }
        }
        for list in doc.object_lists() {
            walk(list, &mut by_id);
        }
        Frames { by_id, seats: seats(doc) }
    }

    /// The frames of a text that are there: the head, then its links.
    fn chain(&self, head: Id) -> Vec<Id> {
        let Some(t) = self.by_id.get(&head) else { return Vec::new() };
        let links = t.flow.links.iter().flat_map(|l| &l.frames).copied();
        std::iter::once(head).chain(links.filter(|id| self.by_id.contains_key(id) && *id != head)).collect()
    }
}

/// The objects in the way, page by page, looked up once.
struct Ways {
    any: bool,
    pages: HashMap<usize, Vec<Obstacle>>,
}

impl Ways {
    fn on(&mut self, doc: &Document, list: usize) -> &[Obstacle] {
        if !self.any {
            return &[];
        }
        self.pages.entry(list).or_insert_with(|| {
            if list < doc.pages.len() {
                wrap::obstacles_on(doc, list)
            } else {
                doc.object_lists().nth(list).map_or(Vec::new(), |l| wrap::obstacles_in(doc, l))
            }
        })
    }
}

/// Does any text of the document flow (links, columns, text wrap)?
/// Do these pages have flowing text nobody placed yet (a copy)?
pub(crate) fn unplaced(pages: &[crate::model::Page]) -> bool {
    let (mut flows, mut placed) = (false, false);
    for page in pages {
        for_each_object(&page.objects, &mut |o| {
            flows |= o.wrap.is_some() || text_of(o).is_some_and(|t| t.flow.columns > 1 || t.flow.links.is_some());
            placed |= text_of(o).is_some_and(|t| t.flow.placed.0.is_some());
        });
    }
    flows && !placed
}

fn needed(doc: &Document) -> bool {
    let mut found = false;
    for list in doc.object_lists() {
        for_each_object(list, &mut |o| {
            found |= o.wrap.is_some() || matches!(&o.kind, ObjectKind::Text(t) if t.flow.columns > 1 || t.flow.links.is_some() || t.flow.placed.0.is_some());
        });
    }
    found
}

fn page_fields(doc: &Document, page: usize) -> (String, String) {
    crate::text::on_page_at(doc, page, || crate::text::field_texts(doc))
}

/// The columns of all frames of a text.
fn chain_slots(doc: &Document, frames: &Frames, ways: &mut Ways, chain: &[Id]) -> Vec<Slot> {
    let linked = chain.len() > 1 || frames.by_id[&chain[0]].flow.links.is_some();
    let mut out = Vec::new();
    for (i, id) in chain.iter().enumerate() {
        let (t, seat) = (frames.by_id[id], &frames.seats[id]);
        let blocks = blocks_for(t, seat.order, ways.on(doc, seat.page));
        out.extend(slots_of(t, i, seat.page, page_fields(doc, seat.page), blocks, linked));
    }
    out
}

/// Works out what every frame of a flowing text shows. True when a frame
/// that grows with its text changed its height (then auto layout must run
/// again).
pub fn place(doc: &mut Document) -> bool {
    if !needed(doc) {
        return false;
    }
    let mut done: HashMap<Id, (Option<Arc<Piece>>, Option<Length>)> = HashMap::new();
    {
        let frames = Frames::of(doc);
        let mut ways = Ways { any: wrap::any(doc), pages: HashMap::new() };
        let linked: std::collections::HashSet<Id> =
            frames.by_id.iter().filter(|(_, t)| t.flow.links.is_some()).flat_map(|(id, _)| frames.chain(*id).into_iter().skip(1)).collect();
        for (&id, t) in &frames.by_id {
            if linked.contains(&id) {
                continue;
            }
            let chain = frames.chain(id);
            let slots = chain_slots(doc, &frames, &mut ways, &chain);
            let is_linked = t.flow.links.is_some();
            // Text on one line per paragraph never gives way.
            let wraps = slots.iter().any(|s| !s.blocks.is_empty()) && t.sizing != TextSizing::AutoWidth;
            let mut flows = is_linked || t.flow.columns > 1 || wraps;
            if flows && !is_linked && t.flow.columns <= 1 {
                // An object below a text that does not reach it changes nothing.
                let height = crate::text::on_page_at(doc, frames.seats[&id].page, || crate::text::layout_plain(doc, t)).height as f64;
                let top = slots[0].blocks.iter().map(|b| b.bounds()[1]).fold(f64::MAX, f64::min);
                flows = top < height.max(if grows(t) { 0.0 } else { t.height.to_pt() });
            }
            if !flows {
                done.insert(id, (None, None));
                continue;
            }
            let ends: Vec<f32> = slots.iter().map(|s| s.height).collect();
            let trim = t.trim == crate::text::VerticalTrim::CapToBaseline;
            let mut slots = Slots { ready: slots, more: &mut |_| Vec::new() };
            let placed = place_story(doc, &t.story, &mut slots, trim);
            let slots = slots.ready;
            let pieces = pieces(slots[0].page >= doc.pages.len(), &frames, &chain, id, &slots, &ends, placed, is_linked);
            for (frame, piece) in chain.iter().zip(pieces) {
                let height = (grows(t) && !is_linked).then(|| {
                    let below = if trim { crate::text::flow::below_last_baseline(doc, &t.story, slots[0].width) } else { 0.0 };
                    Length::from_pt((piece.bottom - below).max(0.0) as f64)
                });
                done.insert(*frame, (Some(Arc::new(piece)), height));
            }
        }
    }
    let mut grown = false;
    for list in doc.object_lists_mut() {
        put(list, &mut done, &mut grown);
    }
    grown
}

fn put(list: &mut [Object], done: &mut HashMap<Id, (Option<Arc<Piece>>, Option<Length>)>, grown: &mut bool) {
    for o in list {
        if let ObjectKind::Text(t) = &mut o.kind {
            let (piece, height) = done.remove(&o.id).unwrap_or_default();
            // The same as before: the old one stays (with its layout).
            let same = matches!((&t.flow.placed.0, &piece), (Some(a), Some(b)) if a.stamp == b.stamp && a.shown == b.shown);
            if !same {
                // No longer in anything's way: it gets its ordinary height.
                *grown |= piece.is_none() && t.flow.placed.0.is_some() && t.sizing != TextSizing::Fixed;
                t.flow.placed = Placed(piece);
            }
            if let Some(h) = height.filter(|h| *h != t.height) {
                // Like `layout::size_text_frames`: a turned frame grows from
                // its own top-left corner.
                crate::layout::resize_text(t, t.width, h);
                *grown = true;
            }
        }
        if let Some(children) = o.children_mut() {
            put(children, done, grown);
        }
    }
}

/// The placed text cut into what each frame shows.
#[allow(clippy::too_many_arguments)]
fn pieces(master: bool, frames: &Frames, chain: &[Id], head: Id, slots: &[Slot], ends: &[f32], placed: Vec<PlacedPara>, linked: bool) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::with_capacity(chain.len());
    let mut hashers: Vec<std::hash::DefaultHasher> = Vec::with_capacity(chain.len());
    let mut drawn: Vec<std::hash::DefaultHasher> = Vec::with_capacity(chain.len());
    for (i, id) in chain.iter().enumerate() {
        let first = slots.iter().position(|s| s.frame == i).unwrap_or(0);
        let columns: Vec<(f32, f32)> = slots.iter().filter(|s| s.frame == i).map(|s| (s.x, s.x + s.width)).collect();
        let mut h = std::hash::DefaultHasher::new();
        (id.get(), first, columns.len()).hash(&mut h);
        drawn.push(h.clone());
        hashers.push(h);
        out.push(Piece {
            head,
            stamp: 0,
            drawn: 0,
            paragraphs: Vec::new(),
            first_column: first as u32,
            columns,
            width: frames.by_id[id].width.to_pt() as f32,
            shown: 0..0,
            bottom: 0.0,
            too_long: false,
            wants_next: false,
            master,
            linked,
        });
    }
    for p in placed {
        if p.wants_next {
            out.iter_mut().for_each(|x| x.wants_next = true);
        }
        let spots = p.spots;
        let mut from = 0;
        let mut last: Option<usize> = None;
        let mut hash = std::hash::DefaultHasher::new();
        (p.look, &p.fields).hash(&mut hash);
        for s in spots.iter() {
            (s.slot, s.x.to_bits(), s.width.to_bits(), s.y.to_bits()).hash(&mut hash);
        }
        let hash = hash.finish();
        for s in spots.iter() {
            let slot = s.slot as usize;
            let k = slots[slot].frame;
            let piece = &mut out[k];
            if last != Some(k) {
                if piece.paragraphs.is_empty() {
                    piece.shown = p.start + from as usize..p.start + from as usize;
                }
                piece.paragraphs.push(PieceParagraph { start: p.start, story: p.story.clone(), marker: p.marker.clone(), fields: p.fields.clone(), spots: spots.clone(), look: p.look });
                (p.start, hash).hash(&mut hashers[k]);
                (hash, from).hash(&mut drawn[k]);
                last = Some(k);
            }
            piece.shown.end = p.start + s.end as usize;
            piece.bottom = piece.bottom.max(s.y + s.height);
            // Half a point over the edge is only rounding.
            piece.too_long |= slot + 1 == slots.len() && s.y + s.height > ends[slot] + 0.5;
            from = s.end;
        }
    }
    let mut at = 0;
    for ((piece, h), d) in out.iter_mut().zip(hashers).zip(drawn) {
        if piece.paragraphs.is_empty() {
            piece.shown = at..at;
        }
        at = piece.shown.end;
        piece.stamp = h.finish();
        piece.drawn = d.finish();
    }
    out
}

// --- Questions about linked texts -------------------------------------------

fn text_of(o: &Object) -> Option<&TextFrame> {
    match &o.kind {
        ObjectKind::Text(t) => Some(t),
        _ => None,
    }
}

pub fn text_frame(doc: &Document, id: Id) -> Option<&TextFrame> {
    doc.find_object(id).and_then(text_of)
}

/// The frame holding the text that `id` shows (itself for an ordinary one).
pub fn head_of(doc: &Document, id: Id) -> Id {
    text_frame(doc, id).and_then(|t| t.flow.placed()).map_or(id, |p| p.head)
}

/// All frames of the text `id` belongs to that are on a page, in order.
pub fn chain_of(doc: &Document, id: Id) -> Vec<Id> {
    let head = head_of(doc, id);
    let Some(links) = text_frame(doc, head).and_then(|t| t.flow.links.as_ref()) else { return vec![head] };
    if links.frames.len() < 8 {
        return std::iter::once(head).chain(links.frames.iter().copied().filter(|f| text_frame(doc, *f).is_some())).collect();
    }
    Frames::of(doc).chain(head)
}

/// Is this frame one of several showing one text (or can become one)?
pub fn is_linked(doc: &Document, id: Id) -> bool {
    text_frame(doc, head_of(doc, id)).is_some_and(|t| t.flow.links.is_some())
}

/// The frames of the text `id` belongs to that show the byte `at`: usually
/// one, two at the place where the text goes from one to the next.
pub fn frames_showing(doc: &Document, id: Id, at: usize) -> Vec<Id> {
    let chain = chain_of(doc, id);
    if chain.len() == 1 {
        return chain;
    }
    let found: Vec<Id> = chain
        .iter()
        .copied()
        .filter(|f| text_frame(doc, *f).and_then(|t| t.flow.placed()).is_some_and(|p| !p.is_empty() && p.shown.start <= at && at <= p.shown.end + 1))
        .collect();
    if found.is_empty() { chain.last().copied().into_iter().collect() } else { found }
}

/// The part of its text a frame shows, as a text of its own.
pub fn shown_story(doc: &Document, id: Id) -> Option<Story> {
    let t = text_frame(doc, id)?;
    match t.flow.placed().filter(|p| p.linked) {
        None => Some(t.story.clone()),
        Some(p) => {
            let whole = &text_frame(doc, p.head)?.story;
            let end = p.shown.end.min(whole.text.len());
            Some(cut(whole, p.shown.start.min(end)..end))
        }
    }
}

/// A piece of a text that can stand alone (never without a style to type in).
fn cut(whole: &Story, range: Range<usize>) -> Story {
    let mut range = crate::text::floor_boundary(&whole.text, range.start)..crate::text::floor_boundary(&whole.text, range.end);
    // The line feed at its end goes with what follows.
    if whole.text[range.clone()].ends_with('\n') {
        range.end -= 1;
    }
    let mut out = whole.slice(range.clone());
    if out.runs.is_empty() {
        let style = whole.style_at(range.start).cloned().unwrap_or_else(crate::text::CharStyle::standard);
        out.runs = vec![crate::text::Run { len: 0, style }];
    }
    if let Some(p) = out.paragraphs.first_mut() {
        p.starts = None;
    }
    out
}

/// Before an object is copied: the linked frames in it (and inside it)
/// become frames of their own with the text they show.
pub fn separate(doc: &Document, object: &mut Object) {
    let linked = text_of(object).is_some_and(|t| t.flow.placed().is_some_and(|p| p.linked) || t.flow.links.is_some());
    if linked {
        let story = shown_story(doc, object.id);
        if let (ObjectKind::Text(t), Some(story)) = (&mut object.kind, story) {
            t.story = story;
            t.flow.links = None;
            t.flow.placed = Placed(None);
        }
    }
    if let Some(children) = object.children_mut() {
        for c in children {
            separate(doc, c);
        }
    }
}

/// Pages copied with new IDs (`new_ids`: old to new): their linked frames
/// point at the copies.
pub(crate) fn renamed(pages: &mut [crate::model::Page], new_ids: &std::collections::HashMap<Id, Id>) {
    fn walk(objects: &mut [Object], new_ids: &std::collections::HashMap<Id, Id>) {
        for o in objects {
            if let ObjectKind::Text(t) = &mut o.kind {
                for f in t.flow.links.iter_mut().flat_map(|l| &mut l.frames) {
                    *f = new_ids.get(f).copied().unwrap_or(*f);
                }
                t.flow.placed = Placed(None);
            }
            if let Some(children) = o.children_mut() {
                walk(children, new_ids);
            }
        }
    }
    for page in pages {
        page.added_for = page.added_for.and_then(|f| new_ids.get(&f).copied());
        walk(&mut page.objects, new_ids);
    }
}

// --- Changes that follow from the user's ------------------------------------

/// The texts that go on in other frames: first frames.
pub(crate) fn heads(doc: &Document) -> Vec<Id> {
    let mut out = Vec::new();
    for page in doc.all_pages() {
        for_each_object(&page.objects, &mut |o| {
            if text_of(o).is_some_and(|t| t.flow.links.is_some()) {
                out.push(o.id);
            }
        });
    }
    out
}

/// The first frame of a linked text was deleted: the next one still there
/// gets the text and goes on with the rest. `gone` is the deleted frame.
pub(crate) fn hand_on(doc: &Document, gone: &TextFrame) -> Option<Command> {
    let links = gone.flow.links.as_ref()?;
    let k = links.frames.iter().position(|f| text_frame(doc, *f).is_some())?;
    let mut object = doc.find_object(links.frames[k])?.clone();
    let ObjectKind::Text(t) = &mut object.kind else { return None };
    t.story = gone.story.clone();
    let rest = links.frames[k + 1..].to_vec();
    t.flow.links = (!rest.is_empty() || links.add_pages).then_some(Links { frames: rest, add_pages: links.add_pages });
    Some(Command::Replace { object })
}

/// The first frames of linked texts that a change took away: `undo`, which
/// reverses it, would put them back.
pub(crate) fn lost_heads(doc: &Document, undo: &Command) -> Vec<TextFrame> {
    fn look(doc: &Document, list: &[Object], out: &mut Vec<TextFrame>) {
        for_each_object(list, &mut |o| {
            if let Some(t) = text_of(o).filter(|t| t.flow.links.is_some()) {
                if doc.find_object(o.id).is_none() {
                    out.push(t.clone());
                }
            }
        });
    }
    let mut out = Vec::new();
    match undo {
        Command::Batch(all) => all.iter().for_each(|c| out.extend(lost_heads(doc, c))),
        Command::Insert { object, .. } => look(doc, std::slice::from_ref(object), &mut out),
        Command::InsertPage { page, .. } => look(doc, &page.objects, &mut out),
        _ => {}
    }
    out
}

/// The frame of a page made for a text: inside the margins, with the
/// columns of the frame before it.
pub fn frame_in_margins(doc: &Document, index: usize, id: Id, like: &TextFlow, story: Story) -> Object {
    let b = crate::aids::margin_box(doc, index);
    let frame = TextFrame {
        x: b.left,
        y: b.top,
        width: b.right - b.left,
        height: b.bottom - b.top,
        sizing: TextSizing::Fixed,
        valign: Default::default(),
        trim: Default::default(),
        story,
        flow: TextFlow { links: None, placed: Placed(None), ..*like },
        turn: Default::default(),
    };
    Object::new(id, ObjectKind::Text(frame))
}

/// An empty story in a style (what a frame after the first holds).
pub fn no_text(like: &Story) -> Story {
    let style = like.runs.first().map_or_else(crate::text::CharStyle::standard, |r| r.style.clone());
    Story::plain("", style, crate::text::ParagraphStyle::standard())
}

/// The commands that make the pages for texts that are too long and add
/// pages, or take away the ones no longer needed. None when all is right.
/// (On the saved form: no master being edited.)
pub(crate) fn settle_pages(doc: &mut Document) -> Option<Command> {
    for head in heads(doc) {
        let Some(t) = text_frame(doc, head) else { continue };
        if !t.flow.links.as_ref().is_some_and(|l| l.add_pages) {
            continue;
        }
        let chain = chain_of(doc, head);
        let last = *chain.last()?;
        let too_long = text_frame(doc, last).and_then(|t| t.flow.placed()).is_some_and(|p| p.too_long || p.wants_next);
        let command = if too_long { pages_needed(doc, head, &chain) } else { pages_too_many(doc, head, &chain) };
        if command.is_some() {
            return command;
        }
    }
    None
}

/// The most pages one change adds.
const MOST_PAGES: usize = 20_000;

fn pages_needed(doc: &mut Document, head: Id, chain: &[Id]) -> Option<Command> {
    let last = *chain.last()?;
    let from = crate::pages::page_of_object(doc, last)?;
    // Pages tried on a copy: the text says how many it takes.
    let blank = crate::pages::blank_like(doc, from);
    let like = text_frame(doc, last)?.flow.clone_settings();
    let beside = beside_margins(doc, last, from);
    let empty = no_text(&text_frame(doc, head)?.story);
    let count = {
        let frames = Frames::of(doc);
        let mut ways = Ways { any: wrap::any(doc), pages: HashMap::new() };
        let ready = chain_slots(doc, &frames, &mut ways, chain);
        let had = ready.len();
        // Two pages after the last one, one for each side of a spread.
        let mut trial = doc.clone();
        for i in 0..2 {
            trial.pages.insert(from + 1 + i, Page { id: doc.pages[from].id, ..blank.clone() });
        }
        let room: Vec<Vec<Slot>> = (0..2)
            .map(|i| {
                let page = from + 1 + i;
                let object = frame_like(&trial, page, last, &like, empty.clone(), &beside);
                let ObjectKind::Text(t) = &object.kind else { return Vec::new() };
                let ways = if ways.any { master_obstacles(&trial, page) } else { Vec::new() };
                slots_of(t, 0, page, page_fields(&trial, page), blocks_for(t, 0, &ways), true)
            })
            .collect();
        let first = chain.len();
        let mut more = |frame: usize| -> Vec<Slot> {
            let k = frame - first;
            if k >= MOST_PAGES {
                return Vec::new();
            }
            room[k % 2].iter().map(|s| Slot { frame, page: from + 1 + k, ..s.clone() }).collect()
        };
        let mut slots = Slots { ready, more: &mut more };
        let t = text_frame(doc, head)?;
        let placed = place_story(doc, &t.story, &mut slots, t.trim == crate::text::VerticalTrim::CapToBaseline);
        let reached = placed.iter().filter_map(|p| p.spots.last()).map(|s| s.slot as usize).max()?;
        let count = if reached < had { 0 } else { slots.ready[reached].frame + 1 - first };
        // Pages with no room for text (tiny margins box, something over all
        // of it): adding more would never end.
        let used: std::collections::HashSet<usize> =
            placed.iter().flat_map(|p| p.spots.iter()).map(|s| slots.ready[s.slot as usize].frame).filter(|f| *f >= first).collect();
        if used.len() * 2 < count || count >= MOST_PAGES {
            return None;
        }
        count
    };
    // (Rounding can say it fits after all: one page then.)
    let count = count.max(1);
    let mut commands = Vec::with_capacity(count + 1);
    let mut links = text_frame(doc, head)?.flow.links.clone()?;
    links.frames.retain(|f| chain.contains(f));
    // Margins depend on the side a page is on: measured on a copy.
    let mut trial = doc.clone();
    for i in 0..2.min(count) {
        trial.pages.insert(from + 1 + i, blank.clone());
    }
    for i in 0..count {
        let (page_id, frame_id) = (doc.new_id(), doc.new_id());
        let object = frame_like(&trial, from + 1 + i % 2.min(count), frame_id, &like, empty.clone(), &beside);
        links.frames.push(frame_id);
        let page = Page { id: page_id, objects: vec![object], added_for: Some(frame_id), ..blank.clone() };
        commands.push(Command::InsertPage { index: from + 1 + i, page });
    }
    commands.push(Command::SetLinks { id: head, links: Some(links) });
    Some(Command::Batch(commands))
}

/// How far a frame's edges are from its page's margins, and whether that is
/// a left page: the next pages get theirs at the same distances (owner,
/// 26 Dec: a frame made smaller stays so on added pages).
struct BesideMargins {
    edges: [Length; 4],
    left_page: bool,
}

fn beside_margins(doc: &Document, id: Id, page: usize) -> BesideMargins {
    let left_page = crate::pages::side(doc, page) == crate::pages::Side::Left;
    let m = crate::aids::margin_box(doc, page);
    let edges = match text_frame(doc, id) {
        Some(t) if t.turn.is_none() => [t.x - m.left, t.y - m.top, t.x + t.width - m.right, t.y + t.height - m.bottom],
        _ => [Length::ZERO; 4],
    };
    BesideMargins { edges, left_page }
}

/// `frame_in_margins`, its edges as far from the margins as `beside` says
/// (mirrored on the other side of a spread).
fn frame_like(doc: &Document, index: usize, id: Id, like: &TextFlow, story: Story, beside: &BesideMargins) -> Object {
    let mut object = frame_in_margins(doc, index, id, like, story);
    let [l, top, r, b] = beside.edges;
    let swapped = (crate::pages::side(doc, index) == crate::pages::Side::Left) != beside.left_page;
    let (l, r) = if swapped { (Length::ZERO - r, Length::ZERO - l) } else { (l, r) };
    if let ObjectKind::Text(t) = &mut object.kind {
        let (width, height) = (t.width + r - l, t.height + b - top);
        if width > Length::ZERO && height > Length::ZERO {
            (t.x, t.y, t.width, t.height) = (t.x + l, t.y + top, width, height);
        }
    }
    object
}

/// What pushes text on a page with nothing of its own.
fn master_obstacles(doc: &Document, page: usize) -> Vec<Obstacle> {
    let mut empty = wrap::obstacles_on(doc, page);
    empty.retain(|o| o.order == usize::MAX);
    empty
}

/// Pages added for the text at its end that it does not reach any more,
/// with nothing else on them.
fn pages_too_many(doc: &Document, head: Id, chain: &[Id]) -> Option<Command> {
    let mut commands = Vec::new();
    let mut left = chain.len();
    let mut pages = doc.pages.len();
    for id in chain.iter().skip(1).rev() {
        let empty = text_frame(doc, *id).and_then(|t| t.flow.placed()).is_some_and(|p| p.is_empty());
        let page = doc.pages.iter().find(|p| p.added_for == Some(*id));
        let untouched = |p: &Page| matches!(p.objects.as_slice(), [o] if o.id == *id) && p.guides.is_empty() && p.guide_grid.is_none() && p.section.is_none();
        let Some(page) = page.filter(|p| empty && pages > 1 && untouched(p)) else { break };
        commands.push(Command::DeletePage { id: page.id });
        left -= 1;
        pages -= 1;
    }
    if commands.is_empty() {
        return None;
    }
    let add_pages = text_frame(doc, head)?.flow.links.as_ref().is_some_and(|l| l.add_pages);
    commands.push(Command::SetLinks { id: head, links: Some(Links { frames: chain[1..left].to_vec(), add_pages }) });
    Some(Command::Batch(commands))
}

impl TextFlow {
    fn clone_settings(&self) -> TextFlow {
        TextFlow { links: None, placed: Placed(None), ..*self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Parent;
    use crate::history::History;
    use crate::model::{BoxShape, Color, Style};
    use crate::text::{layout, CharStyle, ParagraphStyle};
    use crate::wrap::{Wrap, WrapKind, WrapSide};

    fn one_page() -> Document {
        let mut doc = Document::sample();
        doc.pages.truncate(1);
        doc.pages[0].objects.clear();
        doc
    }

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn words(n: usize) -> String {
        (0..n).map(|i| ["lorem", "ipsum", "dolor", "sit", "amet,", "consectetur", "elit"][(i * 5 + i / 7) % 7]).collect::<Vec<_>>().join(" ")
    }

    fn story(text: &str) -> Story {
        Story::plain(text, CharStyle::standard(), ParagraphStyle::standard())
    }

    fn frame(x: f64, y: f64, w: f64, h: f64, text: &str) -> TextFrame {
        TextFrame {
            x: mm(x),
            y: mm(y),
            width: mm(w),
            height: mm(h),
            sizing: TextSizing::Fixed,
            valign: Default::default(),
            trim: Default::default(),
            story: story(text),
            flow: Default::default(),
            turn: Default::default(),
        }
    }

    fn add(doc: &mut Document, page: usize, kind: ObjectKind) -> Id {
        let id = doc.new_id();
        let (parent, index) = (Parent::Page(doc.pages[page].id), doc.pages[page].objects.len());
        Command::Insert { parent, index, object: Object::new(id, kind) }.apply(doc).unwrap();
        id
    }

    fn text(doc: &Document, id: Id) -> &TextFrame {
        text_frame(doc, id).unwrap()
    }

    /// The letters a frame draws, without spaces.
    fn drawn(doc: &Document, id: Id) -> String {
        let l = layout(doc, text(doc, id));
        let mut out = String::new();
        for r in &l.runs {
            r.texts.iter().for_each(|t| out.push_str(t.1));
        }
        out.retain(|c| !c.is_whitespace());
        out
    }

    fn bare(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    }

    fn linked(text: &str) -> (Document, Vec<Id>) {
        let mut doc = one_page();
        let ids = vec![
            add(&mut doc, 0, ObjectKind::Text(frame(10.0, 10.0, 60.0, 40.0, text))),
            add(&mut doc, 0, ObjectKind::Text(frame(80.0, 10.0, 50.0, 40.0, ""))),
            add(&mut doc, 0, ObjectKind::Text(frame(10.0, 60.0, 60.0, 200.0, ""))),
        ];
        Command::SetLinks { id: ids[0], links: Some(Links { frames: ids[1..].to_vec(), add_pages: false }) }.apply(&mut doc).unwrap();
        (doc, ids)
    }

    #[test]
    fn remembered_paragraphs_are_the_same_as_new_ones() {
        // Edited step by step here; laid out from nothing on another thread
        // (which has an engine of its own and remembers nothing).
        let mut seed = 3u64;
        let mut random = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for linked_text in [false, true] {
            let long: String = (0..400).map(|i| format!("{}\n", words(5 + i * 7 % 90))).collect();
            let (mut doc, ids) = if linked_text {
                linked(&long)
            } else {
                let mut doc = one_page();
                let id = add(&mut doc, 0, ObjectKind::Text(frame(10.0, 10.0, 90.0, 200.0, &long)));
                (doc, vec![id])
            };
            let o = block(&mut doc, 40.0, 40.0, 30.0, 30.0, Wrap::new(WrapKind::Shape), true);
            for step in 0..12 {
                match step % 3 {
                    0 => crate::edit::translate_object(doc.find_object_mut(o).unwrap(), mm(random(9) as f64 + 0.37), mm(random(30) as f64 + 0.41)),
                    _ => {
                        let ObjectKind::Text(t) = &mut doc.find_object_mut(ids[0]).unwrap().kind else { unreachable!() };
                        let at = random(t.story.text.len());
                        let style = t.story.runs[0].style.clone();
                        t.story = t.story.replace(at..at, if step % 2 == 0 { "\n" } else { "word " }, &style);
                    }
                }
                crate::layout::relayout(&mut doc);
                for id in &ids {
                    let here = layout(&doc, text(&doc, *id));
                    let mut other = doc.clone();
                    let id = *id;
                    let fresh = std::thread::spawn(move || {
                        crate::layout::relayout(&mut other);
                        layout(&other, text(&other, id))
                    });
                    let fresh = fresh.join().unwrap();
                    assert_eq!(here.runs.len(), fresh.runs.len());
                    assert!((here.height - fresh.height).abs() < 0.01);
                    for (a, b) in here.runs.iter().zip(&fresh.runs) {
                        assert_eq!((&a.font_key, &a.texts, a.glyphs.len()), (&b.font_key, &b.texts, b.glyphs.len()));
                        for (g, h) in a.glyphs.iter().zip(&b.glyphs) {
                            assert!(g.0 == h.0 && (g.1 - h.1).abs() < 0.002 && (g.2 - h.2).abs() < 0.02, "{g:?} {h:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_text_runs_through_its_frames_and_loses_nothing() {
        let t = format!("{}\n\n{}\n{}", words(60), words(90), words(20));
        let (doc, ids) = linked(&t);
        let parts: Vec<String> = ids.iter().map(|i| drawn(&doc, *i)).collect();
        assert_eq!(parts.concat(), bare(&t));
        assert!(parts.iter().all(|p| !p.is_empty()), "{parts:?}");
        for id in &ids {
            let l = layout(&doc, text(&doc, *id));
            assert!(l.height <= text(&doc, *id).height.to_pt() as f32 + 0.5, "{}", l.height);
            assert_eq!(head_of(&doc, *id), ids[0]);
        }
        // Nothing left over, and what each frame shows adds up to the text.
        assert!(!text(&doc, ids[2]).flow.placed().unwrap().too_long);
        let ranges: Vec<_> = ids.iter().map(|i| text(&doc, *i).flow.placed().unwrap().shown.clone()).collect();
        assert_eq!((ranges[0].start, ranges[2].end), (0, t.len()));
        // Saved and opened again: the same.
        let again = crate::load::from_pdf_bytes(&crate::pdf::to_pdf_bytes(&doc).unwrap()).unwrap();
        assert_eq!(again.pages, doc.pages);
        assert_eq!(ids.iter().map(|i| drawn(&again, *i)).collect::<Vec<_>>(), parts);
    }

    #[test]
    fn the_last_frame_says_when_the_text_is_too_long() {
        let (doc, ids) = linked(&words(1500));
        assert!(text(&doc, ids[2]).flow.placed().unwrap().too_long);
        assert_eq!(ids.iter().map(|i| drawn(&doc, *i)).collect::<String>(), bare(&words(1500)), "it spills out, nothing is lost");
    }

    /// Laid out by the new way with nothing in the way, a text looks exactly
    /// as by the old one (tabs, lists, indents, alignment, spacing).
    #[test]
    fn one_frame_with_an_empty_link_looks_like_an_ordinary_one() {
        let mut doc = one_page();
        let t = format!("{}\n{}\nName\t12\n\n{}", words(40), words(30), words(25));
        let mut f = frame(10.0, 10.0, 70.0, 250.0, &t);
        let p = &mut f.story.paragraphs;
        p[0].align = crate::text::TextAlign::Justify;
        p[0].indent_first = mm(5.0);
        p[0].space_after = mm(3.0);
        p[1].indent_left = mm(8.0);
        p[1].indent_first = mm(-4.0);
        p[1].indent_right = mm(3.0);
        p[1].space_before = mm(2.0);
        p[4].align = crate::text::TextAlign::Center;
        let id = add(&mut doc, 0, ObjectKind::Text(f));
        let before = layout(&doc, text(&doc, id));
        Command::SetLinks { id, links: Some(Links::default()) }.apply(&mut doc).unwrap();
        let after = layout(&doc, text(&doc, id));
        assert!(text(&doc, id).flow.placed().is_some());
        let all = |l: &crate::text::TextLayout| l.runs.iter().flat_map(|r| r.glyphs.clone()).collect::<Vec<_>>();
        let (a, b) = (all(&before), all(&after));
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(&b) {
            assert!(a.0 == b.0 && (a.1 - b.1).abs() < 0.02 && (a.2 - b.2).abs() < 0.02, "{a:?} {b:?}");
        }
    }

    #[test]
    fn columns_fill_one_after_the_other() {
        let mut doc = one_page();
        let mut f = frame(10.0, 10.0, 130.0, 60.0, &words(150));
        f.flow.columns = 3;
        let id = add(&mut doc, 0, ObjectKind::Text(f));
        assert_eq!(drawn(&doc, id), bare(&words(150)));
        let l = layout(&doc, text(&doc, id));
        let one = mm(40.0).to_pt() as f32;
        let step = mm(45.0).to_pt() as f32;
        for r in &l.runs {
            for g in &r.glyphs {
                let column = (g.1 / step).floor();
                assert!(g.1 >= -0.5 && g.1 - column * step <= one + 0.5, "a letter in the gap: {}", g.1);
            }
        }
    }

    fn block(doc: &mut Document, x: f64, y: f64, w: f64, h: f64, wrap: Wrap, circle: bool) -> Id {
        let b = BoxShape { x: mm(x), y: mm(y), width: mm(w), height: mm(h), corner: Default::default(), style: Style::fill(Color { r: 0, g: 0, b: 0 }), turn: Default::default() };
        let id = doc.new_id();
        let mut object = Object::new(id, if circle { ObjectKind::Ellipse(b) } else { ObjectKind::Rect(b) });
        object.wrap = Some(wrap);
        let (parent, index) = (Parent::Page(doc.pages[0].id), doc.pages[0].objects.len());
        Command::Insert { parent, index, object }.apply(doc).unwrap();
        id
    }

    #[test]
    fn text_goes_round_an_object_on_both_sides() {
        let t = format!("{}\n{}", words(140), words(80));
        for (side, circle) in [(WrapSide::Both, false), (WrapSide::Left, false), (WrapSide::Right, false), (WrapSide::Both, true)] {
            let mut doc = one_page();
            let id = add(&mut doc, 0, ObjectKind::Text(frame(10.0, 10.0, 150.0, 200.0, &t)));
            let kind = if circle { WrapKind::Shape } else { WrapKind::Box };
            block(&mut doc, 60.0, 25.0, 40.0, 40.0, Wrap { side, ..Wrap::new(kind) }, circle);
            assert_eq!(drawn(&doc, id), bare(&t), "{side:?}");
            let l = layout(&doc, text(&doc, id));
            // In the frame: the object is at 50..90 mm across, 15..55 down.
            let (mut left, mut right) = (0, 0);
            for g in l.runs.iter().flat_map(|r| &r.glyphs) {
                let (x, y) = (g.1 / mm(1.0).to_pt() as f32, g.2 / mm(1.0).to_pt() as f32);
                if (18.0..52.0).contains(&y) {
                    let half = if circle { (20.0f32.powi(2) - (y - 35.0).powi(2)).max(0.0).sqrt() } else { 20.0 };
                    assert!(x < 70.0 - half || x > 70.0 + half, "{side:?} {circle}: a letter at {x} {y}");
                    if x < 70.0 { left += 1 } else { right += 1 }
                }
            }
            assert_eq!((left > 0, right > 0), (side != WrapSide::Right, side != WrapSide::Left), "{side:?}");
        }
    }

    #[test]
    fn jump_leaves_the_whole_height_free_and_only_text_below_is_pushed() {
        let mut doc = one_page();
        let id = add(&mut doc, 0, ObjectKind::Text(frame(10.0, 10.0, 150.0, 200.0, &words(200))));
        block(&mut doc, 60.0, 25.0, 40.0, 40.0, Wrap::new(WrapKind::Jump), false);
        let above = add(&mut doc, 0, ObjectKind::Text(frame(10.0, 10.0, 150.0, 200.0, &words(200))));
        let heights = |doc: &Document, id| layout(doc, text(doc, id)).runs.iter().flat_map(|r| r.glyphs.clone()).map(|g| g.2 as f64 / mm(1.0).to_pt()).collect::<Vec<_>>();
        assert!(heights(&doc, id).iter().all(|y| *y < 15.0 || *y > 55.0));
        assert!(heights(&doc, above).iter().any(|y| *y > 20.0 && *y < 50.0), "text above the object stays");
        // A frame can ignore objects.
        let mut object = doc.find_object(id).unwrap().clone();
        let ObjectKind::Text(t) = &mut object.kind else { panic!() };
        t.flow.ignore_wrap = true;
        Command::Replace { object }.apply(&mut doc).unwrap();
        assert!(heights(&doc, id).iter().any(|y| *y > 20.0 && *y < 50.0));
    }

    #[test]
    fn a_growing_frame_gets_taller_when_text_is_pushed() {
        let mut doc = one_page();
        let mut f = frame(10.0, 10.0, 150.0, 10.0, &words(200));
        f.sizing = TextSizing::AutoHeight;
        let id = add(&mut doc, 0, ObjectKind::Text(f));
        let plain = text(&doc, id).height;
        let b = block(&mut doc, 60.0, 15.0, 60.0, 20.0, Wrap::new(WrapKind::Box), false);
        let pushed = text(&doc, id).height;
        assert!(pushed > plain, "{plain:?} {pushed:?}");
        Command::Delete { id: b }.apply(&mut doc).unwrap();
        assert_eq!(text(&doc, id).height, plain);
    }

    fn book(doc: &mut Document, history: &mut History, t: &str) -> Id {
        let id = doc.new_id();
        let mut object = frame_in_margins(doc, 0, id, &TextFlow::default(), story(t));
        let ObjectKind::Text(f) = &mut object.kind else { panic!() };
        f.flow.links = Some(Links { frames: Vec::new(), add_pages: true });
        let parent = Parent::Page(doc.pages[0].id);
        history.execute(doc, Command::Insert { parent, index: 0, object }).unwrap();
        id
    }

    fn set_text(doc: &mut Document, history: &mut History, id: Id, t: &str, joined: bool) {
        let mut object = doc.find_object(id).unwrap().clone();
        let ObjectKind::Text(f) = &mut object.kind else { panic!() };
        f.story = story(t);
        let c = Command::Replace { object };
        if joined { history.execute_joined(doc, c) } else { history.execute(doc, c) }.unwrap();
    }

    #[test]
    fn pages_come_and_go_with_the_text() {
        let mut doc = one_page();
        doc.facing_pages = true;
        let mut history = History::new();
        let id = book(&mut doc, &mut history, "short");
        assert_eq!(doc.pages.len(), 1);
        let short = doc.clone();
        let long = words(6000);
        set_text(&mut doc, &mut history, id, &long, false);
        assert!(doc.pages.len() > 5, "{}", doc.pages.len());
        let chain = chain_of(&doc, id);
        assert_eq!(chain.len(), doc.pages.len());
        assert_eq!(chain.iter().map(|i| drawn(&doc, *i)).collect::<String>(), bare(&long));
        let last = text(&doc, *chain.last().unwrap()).flow.placed().unwrap();
        assert!(!last.too_long && !last.is_empty(), "exactly as many pages as needed");
        let full = doc.clone();
        // Opened again, nothing changes.
        assert_eq!(crate::load::from_pdf_bytes(&crate::pdf::to_pdf_bytes(&doc).unwrap()).unwrap().pages, doc.pages);
        // Shorter: the pages go. One step each to undo.
        set_text(&mut doc, &mut history, id, "short", false);
        assert_eq!(doc.pages.len(), 1);
        history.undo(&mut doc).unwrap();
        assert_eq!(doc.pages, full.pages);
        history.undo(&mut doc).unwrap();
        assert_eq!(doc.pages, short.pages);
        history.redo(&mut doc).unwrap();
        assert_eq!(doc.pages, full.pages);
        // A page with something else on it stays.
        let n = doc.pages.len();
        add(&mut doc, n - 1, ObjectKind::Text(frame(0.0, 0.0, 20.0, 20.0, "mine")));
        set_text(&mut doc, &mut history, id, "short", false);
        assert_eq!(doc.pages.len(), n);
    }

    #[test]
    fn typing_over_a_page_end_is_one_step() {
        let mut doc = one_page();
        let mut history = History::new();
        let id = book(&mut doc, &mut history, "short");
        let short = doc.clone();
        set_text(&mut doc, &mut history, id, &words(500), false);
        for n in (600..3000).step_by(200) {
            set_text(&mut doc, &mut history, id, &words(n), true);
        }
        assert!(doc.pages.len() > 2);
        history.undo(&mut doc).unwrap();
        assert_eq!(doc.pages, short.pages);
    }

    #[test]
    fn deleting_a_frame_never_deletes_text() {
        let t = words(200);
        let (mut doc, ids) = linked(&t);
        let mut history = History::new();
        let before = doc.clone();
        history.execute(&mut doc, Command::Delete { id: ids[1] }).unwrap();
        assert_eq!(drawn(&doc, ids[0]) + &drawn(&doc, ids[2]), bare(&t));
        history.execute(&mut doc, Command::Delete { id: ids[0] }).unwrap();
        assert_eq!(drawn(&doc, ids[2]), bare(&t), "the last frame has it all");
        history.undo(&mut doc).unwrap();
        history.undo(&mut doc).unwrap();
        assert_eq!(doc, before);
        assert_eq!(ids.iter().map(|i| drawn(&doc, *i)).collect::<String>(), bare(&t));
    }

    #[test]
    fn a_copied_page_has_its_own_text() {
        let t = words(200);
        let (mut doc, ids) = linked(&t);
        let shown = drawn(&doc, ids[1]);
        let page = crate::pages::duplicate(&mut doc, 0);
        let copies: Vec<Id> = page.objects.iter().map(|o| o.id).collect();
        Command::InsertPage { index: 1, page }.apply(&mut doc).unwrap();
        assert_eq!(drawn(&doc, copies[1]), shown);
        assert_eq!(head_of(&doc, copies[1]), copies[1]);
        assert_eq!(drawn(&doc, ids[1]), shown);
    }

    /// Every cursor place of a linked text is found again by a click there.
    #[test]
    fn the_cursor_finds_its_way_in_columns_and_round_objects() {
        let t = format!("{}\n\n{}", words(50), words(120));
        let mut doc = one_page();
        let mut f = frame(10.0, 10.0, 120.0, 40.0, &t);
        f.flow.columns = 2;
        let a = add(&mut doc, 0, ObjectKind::Text(f));
        let b = add(&mut doc, 0, ObjectKind::Text(frame(10.0, 60.0, 150.0, 200.0, "")));
        Command::SetLinks { id: a, links: Some(Links { frames: vec![b], add_pages: false }) }.apply(&mut doc).unwrap();
        block(&mut doc, 60.0, 70.0, 40.0, 30.0, Wrap::new(WrapKind::Box), false);
        let mut found = 0;
        for id in [a, b] {
            let l = crate::text::layout_for(&doc, id, text(&doc, id));
            for (i, _) in t.char_indices() {
                let caret = crate::text::Caret::at(i);
                let Some((x, y0, y1)) = l.caret_line(caret) else { continue };
                found += 1;
                let back = l.caret_at(x, (y0 + y1) / 2.0);
                let again = l.caret_line(back).unwrap();
                assert!((again.0 - x).abs() < 0.1 && (again.1 - y0).abs() < 0.1, "{i}: {x} {y0} -> {again:?}");
            }
        }
        assert!(found >= t.len(), "{found} of {}", t.len());
    }

    fn lines_in(doc: &Document, id: Id) -> usize {
        let l = layout(doc, text(doc, id));
        let mut ys: Vec<i32> = l.runs.iter().flat_map(|r| &r.glyphs).map(|g| (g.2 * 10.0) as i32).collect();
        ys.sort();
        ys.dedup();
        ys.len()
    }

    /// Short lines, so the number of lines is known: 14.4 pt each.
    #[test]
    fn no_line_stands_alone_and_headings_stay_with_their_text() {
        let lines = |n: usize| vec!["consecteturconsectetur"; n].join(" ");
        let with = |t: &str, height_lines: f64, keep: Option<usize>| {
            let mut doc = one_page();
            let mut f = frame(10.0, 10.0, 50.0, 10.0, t);
            f.height = Length::from_pt(14.4 * height_lines + 2.0);
            if let Some(k) = keep {
                f.story.paragraphs[k].keep_next = true;
            }
            let a = add(&mut doc, 0, ObjectKind::Text(f));
            let b = add(&mut doc, 0, ObjectKind::Text(frame(80.0, 10.0, 50.0, 100.0, "")));
            Command::SetLinks { id: a, links: Some(Links { frames: vec![b], add_pages: false }) }.apply(&mut doc).unwrap();
            (lines_in(&doc, a), lines_in(&doc, b))
        };
        assert_eq!(with(&lines(6), 4.0, None), (4, 2));
        assert_eq!(with(&lines(5), 4.0, None), (3, 2), "the last line does not go alone");
        assert_eq!(with(&format!("{}\n{}", lines(3), lines(4)), 4.0, None), (3, 4), "the first line does not stay alone");
        assert_eq!(with(&format!("{}\nHeading\n{}", lines(3), lines(4)), 4.0, Some(1)), (3, 5), "the heading goes along");
        assert_eq!(with(&format!("{}\nHeading\n{}", lines(3), lines(4)), 4.0, None), (4, 4));
    }

    #[test]
    fn a_paragraph_can_start_on_the_next_page() {
        let mut doc = one_page();
        let mut history = History::new();
        let id = book(&mut doc, &mut history, "one\ntwo\nthree");
        let mut object = doc.find_object(id).unwrap().clone();
        let ObjectKind::Text(f) = &mut object.kind else { panic!() };
        f.story.paragraphs[1].starts = Some(StartsIn::Page);
        history.execute(&mut doc, Command::Replace { object }).unwrap();
        assert_eq!(doc.pages.len(), 2);
        let chain = chain_of(&doc, id);
        assert_eq!((drawn(&doc, chain[0]).as_str(), drawn(&doc, chain[1]).as_str()), ("one", "twothree"));
    }

    #[test]
    fn a_changed_long_text_lands_exactly_as_if_placed_for_the_first_time() {
        let mut doc = one_page();
        for _ in 0..5 {
            let page = crate::pages::blank_like(&mut doc, 0);
            Command::InsertPage { index: 1, page }.apply(&mut doc).unwrap();
        }
        // 90 paragraphs of 1 to 60 words; some are headings, some start a
        // column, some have space around them.
        let text = (0..90).map(|i| words(1 + (i * 37) % 60)).collect::<Vec<_>>().join("\n");
        let mut first = frame(10.0, 10.0, 120.0, 180.0, &text);
        for (i, p) in first.story.paragraphs.iter_mut().enumerate() {
            p.keep_next = i % 9 == 3 || i % 27 == 4;
            p.starts = (i % 31 == 30).then_some(StartsIn::Column);
            p.space_after = mm((i % 3) as f64);
        }
        first.flow.columns = 2;
        let head = add(&mut doc, 0, ObjectKind::Text(first));
        let rest: Vec<Id> = (1..6).map(|page| add(&mut doc, page, ObjectKind::Text(frame(10.0, 10.0, 60.0 + 10.0 * page as f64, 150.0, "")))).collect();
        Command::SetLinks { id: head, links: Some(Links { frames: rest, add_pages: false }) }.apply(&mut doc).unwrap();
        let shown = |doc: &Document| -> Vec<(u64, u64, std::ops::Range<usize>, u32)> {
            chain_of(doc, head).iter().filter_map(|id| text_frame(doc, *id)?.flow.placed()).map(|p| (p.stamp, p.drawn, p.shown.clone(), p.bottom.to_bits())).collect()
        };
        let mut x = 7u64;
        let mut random = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n.max(1) as u64) as usize
        };
        for round in 0..160 {
            let mut o = doc.find_object(head).unwrap().clone();
            let ObjectKind::Text(t) = &mut o.kind else { panic!() };
            let len = t.story.text.len();
            let a = random(len);
            let b = (a + [0, 0, 1, 40, 300][random(5)]).min(len);
            let new = ["x", "\n", " and more words", "", "one\ntwo\nthree"][random(5)];
            let style = t.story.style_at(a).cloned().unwrap_or_else(CharStyle::standard);
            t.story = t.story.replace(a..b, new, &style);
            if round % 10 == 9 {
                let k = random(t.story.paragraphs.len());
                t.story.paragraphs[k].keep_next ^= true;
            }
            Command::Replace { object: o }.apply(&mut doc).unwrap();
            let quick = shown(&doc);
            let mut fresh = doc.clone();
            crate::text::forget_placed();
            place(&mut fresh);
            assert_eq!(quick, shown(&fresh), "round {round}");
        }
    }
}
