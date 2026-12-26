//! Linking text frames, pages for a long text, and text wrap (Step 22): the
//! commands behind the marks on the canvas, the panel and the menu. How the
//! text then runs is `document::flow`.

use document::edit::{Command, Parent};
use document::flow::{self, Links, StartsIn};
use document::history::History;
use document::model::{Document, Id, Object, ObjectKind};
use document::text::{TextFrame, TextSizing};
use document::units::Length;
use document::wrap::{Wrap, WrapKind, WrapSide};

fn text(doc: &Document, id: Id) -> Option<&TextFrame> {
    flow::text_frame(doc, id)
}

fn with_text(doc: &Document, id: Id, change: impl FnOnce(&mut TextFrame)) -> Option<Object> {
    let mut object = doc.find_object(id)?.clone();
    let ObjectKind::Text(t) = &mut object.kind else { return None };
    change(t);
    Some(object)
}

/// Can text be linked here? (On masters every page would show the same
/// part, so not there.)
pub fn can_link(doc: &Document) -> bool {
    doc.editing.is_none()
}

/// Can the text of `from` go on in `to`? Not into a frame of the same text,
/// nor into the middle of another one.
pub fn can_go_on_in(doc: &Document, from: Id, to: Id) -> bool {
    can_link(doc)
        && from != to
        && text(doc, from).is_some()
        && text(doc, to).is_some()
        && flow::head_of(doc, to) == to
        && flow::head_of(doc, from) != to
        && !crate::layers::is_locked(doc, to)
}

/// The text of `from` goes on in `to`, before the frames it went on in so
/// far. Text that was in `to` is added at the end.
pub fn link(doc: &Document, from: Id, to: Id) -> Option<Command> {
    if !can_go_on_in(doc, from, to) {
        return None;
    }
    let head = flow::head_of(doc, from);
    let chain = flow::chain_of(doc, from);
    let joining = flow::chain_of(doc, to);
    let more = text(doc, to)?.story.clone();
    let old = text(doc, head)?.flow.links.clone().unwrap_or_default();
    let add_pages = old.add_pages || text(doc, to)?.flow.links.as_ref().is_some_and(|l| l.add_pages);
    let k = chain.iter().position(|f| *f == from)?;
    let frames: Vec<Id> = chain[1..=k].iter().chain(&joining).chain(&chain[k + 1..]).copied().collect();
    let whole = with_text(doc, head, |t| {
        if t.story.text.is_empty() && !more.text.is_empty() {
            t.story = more.clone();
        } else if !more.text.is_empty() {
            let end = t.story.text.len();
            let style = t.story.style_at(end.saturating_sub(1)).cloned().unwrap_or_else(document::text::CharStyle::standard);
            t.story = t.story.replace(end..end, "\n", &style);
            let end = t.story.text.len();
            // (Its paragraphs keep their own settings, the first one too.)
            t.story = t.story.replace_with(end..end, &more);
            let first = t.story.paragraphs.len().saturating_sub(more.paragraphs.len());
            for (p, own) in t.story.paragraphs[first..].iter_mut().zip(&more.paragraphs) {
                *p = own.clone();
            }
        }
        t.sizing = TextSizing::Fixed;
        t.flow.links = Some(Links { frames, add_pages });
    })?;
    let target = with_text(doc, to, |t| {
        t.sizing = TextSizing::Fixed;
        t.story = flow::no_text(&t.story);
        t.flow.links = None;
    })?;
    Some(Command::Batch(vec![Command::Replace { object: target }, Command::Replace { object: whole }]))
}

/// A frame just drawn to go on with the text of `from`: a click makes one
/// as big as that frame.
pub fn fit_new_frame(doc: &Document, from: Id, new: Id) -> Option<Command> {
    let like = text(doc, from)?;
    let (width, height) = (like.width, like.height);
    let object = with_text(doc, new, |t| {
        match t.sizing {
            TextSizing::AutoWidth => (t.width, t.height) = (width, height),
            TextSizing::AutoHeight => t.height = height,
            TextSizing::Fixed => {}
        }
        t.sizing = TextSizing::Fixed;
    })?;
    Some(Command::Replace { object })
}

/// The frame leaves its text, which runs on past it: nothing is lost, the
/// frame is empty then.
pub fn unlink(doc: &Document, id: Id) -> Option<Command> {
    let head = flow::head_of(doc, id);
    let chain = flow::chain_of(doc, id);
    if chain.len() < 2 {
        return None;
    }
    let links = text(doc, head)?.flow.links.clone()?;
    if id != head {
        let frames: Vec<Id> = chain[1..].iter().copied().filter(|f| *f != id).collect();
        let links = (!frames.is_empty() || links.add_pages).then_some(Links { frames, add_pages: links.add_pages });
        return Some(Command::SetLinks { id: head, links });
    }
    let story = text(doc, head)?.story.clone();
    let empty = with_text(doc, head, |t| {
        t.story = flow::no_text(&t.story);
        t.flow.links = None;
    })?;
    let rest = chain[2..].to_vec();
    let next = with_text(doc, chain[1], |t| {
        t.story = story;
        t.flow.links = (!rest.is_empty() || links.add_pages).then_some(Links { frames: rest, add_pages: links.add_pages });
    })?;
    Some(Command::Batch(vec![Command::Replace { object: empty }, Command::Replace { object: next }]))
}

/// Are pages added when this text is too long?
pub fn adds_pages(doc: &Document, id: Id) -> bool {
    text(doc, flow::head_of(doc, id)).and_then(|t| t.flow.links.as_ref()).is_some_and(|l| l.add_pages)
}

/// Switches that on or off (off: pages already there stay).
pub fn set_adds_pages(doc: &Document, id: Id, on: bool) -> Option<Command> {
    let head = flow::head_of(doc, id);
    if adds_pages(doc, id) == on || (on && !can_link(doc)) {
        return None;
    }
    let mut links = text(doc, head)?.flow.links.clone().unwrap_or_default();
    links.add_pages = on;
    let links = (on || !links.frames.is_empty()).then_some(links);
    let object = with_text(doc, head, |t| {
        t.sizing = TextSizing::Fixed;
        t.flow.links = links;
    })?;
    Some(Command::Replace { object })
}

/// "Fill pages with text": an empty text frame inside the page's margins,
/// with the page's own columns, that adds pages as the text grows. It lies
/// below everything on the page, so objects there can push its text.
pub fn fill_pages(doc: &mut Document, page: usize) -> Option<(Command, Id)> {
    if !can_link(doc) || page >= doc.pages.len() {
        return None;
    }
    let grid = document::aids::grid_of(doc, page);
    let id = doc.new_id();
    let mut like = flow::TextFlow::default();
    if grid.columns > 1 {
        like.columns = grid.columns.min(flow::MAX_COLUMNS);
        like.gap = grid.column_gap;
    }
    let look = document::styles::look(doc, document::styles::NORMAL);
    let story = document::text::Story::plain("", look.chars, look.para);
    let mut object = flow::frame_in_margins(doc, page, id, &like, story);
    let ObjectKind::Text(t) = &mut object.kind else { return None };
    if t.width <= Length::ZERO || t.height <= Length::ZERO {
        return None;
    }
    t.flow.links = Some(Links { frames: Vec::new(), add_pages: true });
    Some((Command::Insert { parent: Parent::Page(doc.pages[page].id), index: 0, object }, id))
}

// --- Text wrap ----------------------------------------------------------------

/// A change to the text wrap of the selected objects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WrapChange {
    /// None: off.
    Kind(Option<WrapKind>),
    Side(WrapSide),
    /// Top, right, bottom, left; or all four.
    Distance(usize, Length),
    AllDistances(Length),
    /// Percent.
    Solid(u8),
    SkipWhite(bool),
}

/// The wrap of the selected objects: None when they differ.
pub fn wrap_of(doc: &Document, ids: &[Id]) -> Option<Option<Wrap>> {
    let mut all = ids.iter().filter_map(|id| doc.find_object(*id)).map(|o| o.wrap);
    let first = all.next()?;
    all.all(|w| w == first).then_some(first)
}

/// Changes it, as a step or (`join`) as part of the latest one.
pub fn change_wrap(doc: &mut Document, history: &mut History, ids: &[Id], change: WrapChange, join: bool) -> bool {
    let mut commands = Vec::new();
    for object in ids.iter().filter_map(|id| doc.find_object(*id)) {
        let mut wrap = object.wrap;
        match (change, &mut wrap) {
            (WrapChange::Kind(None), w) => *w = None,
            (WrapChange::Kind(Some(k)), Some(w)) => w.kind = k,
            (WrapChange::Kind(Some(k)), w) => *w = Some(Wrap::new(k)),
            (_, None) => {}
            (WrapChange::Side(s), Some(w)) => w.side = s,
            (WrapChange::Distance(i, l), Some(w)) => w.distance[i.min(3)] = l.max(Length::ZERO),
            (WrapChange::AllDistances(l), Some(w)) => w.distance = [l.max(Length::ZERO); 4],
            (WrapChange::Solid(v), Some(w)) => w.solid = v.min(99),
            (WrapChange::SkipWhite(on), Some(w)) => w.skip_white = on,
        }
        if wrap != object.wrap {
            commands.push(Command::Replace { object: Object { wrap, ..object.clone() } });
        }
    }
    if commands.is_empty() {
        return false;
    }
    let command = if commands.len() == 1 { commands.remove(0) } else { Command::Batch(commands) };
    if join { history.execute_joined(doc, command) } else { history.execute(doc, command) }.is_ok()
}

// --- Marks on the canvas --------------------------------------------------------

/// What the mark at the bottom right of a text frame shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkMark {
    /// The text ends here.
    End,
    /// It goes on in another frame.
    GoesOn,
    /// There is more text than fits.
    TooLong,
}

/// The mark of a text frame (None for a frame that grows with its text).
pub fn mark_of(doc: &Document, id: Id) -> Option<LinkMark> {
    let t = text(doc, id)?;
    match t.flow.placed().filter(|p| p.linked || t.flow.columns > 1) {
        Some(p) if p.too_long => Some(LinkMark::TooLong),
        Some(p) if p.linked => {
            let links = text(doc, p.head)?.flow.links.as_ref()?;
            let after = match links.frames.iter().position(|f| *f == id) {
                Some(k) => &links.frames[k + 1..],
                None => &links.frames[..],
            };
            Some(if after.iter().any(|f| text(doc, *f).is_some()) { LinkMark::GoesOn } else { LinkMark::End })
        }
        _ if t.sizing == TextSizing::Fixed => {
            let height = document::text::layout_for(doc, id, t).height as f64;
            Some(if height > t.height.to_pt() + 0.5 { LinkMark::TooLong } else { LinkMark::End })
        }
        _ => Some(LinkMark::End),
    }
}

/// The frames right before and after this one in its text.
pub fn neighbours(doc: &Document, id: Id) -> (Option<Id>, Option<Id>) {
    let chain = flow::chain_of(doc, id);
    let Some(k) = chain.iter().position(|f| *f == id) else { return (None, None) };
    (k.checked_sub(1).map(|i| chain[i]), chain.get(k + 1).copied())
}

/// The corners of a text frame on its page: top left, top right, bottom
/// right, bottom left (points; a turned frame's own).
pub fn corners(doc: &Document, id: Id) -> Option<[(f64, f64); 4]> {
    let o = doc.find_object(id)?;
    let b = document::turn::own_box(&o.kind)?;
    let pt = Length::from_units(1).to_pt();
    Some(document::turn::turned_corners(&o.kind, &b).map(|(x, y)| (x * pt, y * pt)))
}

/// What "start on the next ..." stands for in menus.
pub const BREAKS: [StartsIn; 3] = [StartsIn::Column, StartsIn::Frame, StartsIn::Page];

/// A linked frame before its place or size is changed (`follow_frame`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameBefore {
    id: Id,
    page: usize,
    /// Left, top, right, bottom.
    edges: [Length; 4],
}

fn edges(t: &TextFrame) -> [Length; 4] {
    [t.x, t.y, t.x + t.width, t.y + t.height]
}

/// The one selected frame, when its text has several.
pub fn frame_before(doc: &Document, ids: &[Id]) -> Option<FrameBefore> {
    let [id] = *ids else { return None };
    let t = text(doc, id)?;
    (flow::chain_of(doc, id).len() > 1).then_some(())?;
    Some(FrameBefore { id, page: document::pages::page_of_object(doc, id)?, edges: edges(t) })
}

/// The other frames of the text move and grow like the changed one, as part
/// of the same undo step: each edge by the same distance; on the other side
/// of a spread left and right are swapped, so margins stay mirrored. Turned
/// frames, and ones that would get too small, stay as they are.
pub fn follow_frame(doc: &mut Document, history: &mut History, before: &FrameBefore) -> bool {
    use document::pages::{side, Side};
    let (Some(t), Some(page)) = (text(doc, before.id), document::pages::page_of_object(doc, before.id)) else { return false };
    let now = edges(t);
    if page != before.page || now == before.edges || !t.turn.is_none() {
        return false;
    }
    let by: Vec<Length> = now.iter().zip(before.edges).map(|(a, b)| *a - b).collect();
    let left = side(doc, page) == Side::Left;
    let least = Length::from_mm(1.0);
    let mut commands = Vec::new();
    // (The pages once: looking for each frame among all of them would take
    // the square of the time in a book.)
    let chain: std::collections::HashSet<Id> = flow::chain_of(doc, before.id).into_iter().collect();
    for (i, p) in doc.pages.iter().enumerate() {
        let swapped = (side(doc, i) == Side::Left) != left;
        let (dl, dr) = if swapped { (Length::ZERO - by[2], Length::ZERO - by[0]) } else { (by[0], by[2]) };
        document::model::for_each_object(&p.objects, &mut |o| {
            let ObjectKind::Text(t) = &o.kind else { return };
            if o.id == before.id || !chain.contains(&o.id) || !t.turn.is_none() || o.locked {
                return;
            }
            let e = edges(t);
            let (l, top, r, b) = (e[0] + dl, e[1] + by[1], e[2] + dr, e[3] + by[3]);
            if r - l < least || b - top < least {
                return;
            }
            let mut o = o.clone();
            if let ObjectKind::Text(t) = &mut o.kind {
                (t.x, t.y, t.width, t.height) = (l, top, r - l, b - top);
            }
            commands.push(Command::Replace { object: o });
        });
    }
    !commands.is_empty() && history.execute_joined(doc, Command::Batch(commands)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use document::text::{Caret, CaretMove, CharStyle, ParagraphStyle, Story};
    use crate::text_edit::TextEdit;

    #[test]
    fn a_frames_place_and_size_follow_on_all_pages_mirrored_in_spreads() {
        for facing in [false, true] {
            let mut doc = Document::sample_pages(1);
            let mut h = History::new();
            doc.facing_pages = facing;
            let (c, id) = fill_pages(&mut doc, 0).unwrap();
            h.execute(&mut doc, c).unwrap();
            let mut e = TextEdit::new(&doc, id, 0, false).unwrap();
            e.paste_text(&mut doc, &mut h, &"some words in a line of text\n".repeat(400));
            let boxes = |doc: &Document| -> Vec<[Length; 4]> { flow::chain_of(doc, id).iter().map(|f| edges(text(doc, *f).unwrap())).collect() };
            let old = boxes(&doc);
            let pages = doc.pages.len();
            // The third page's frame: 20 mm narrower at its right, 5 mm lower, 40 mm less at the foot.
            let third = flow::chain_of(&doc, id)[2];
            let before = frame_before(&doc, &[third]).unwrap();
            let mut o = doc.find_object(third).unwrap().clone();
            let ObjectKind::Text(t) = &mut o.kind else { unreachable!() };
            (t.y, t.width, t.height) = (t.y + mm(5.0), t.width - mm(20.0), t.height - mm(45.0));
            h.execute(&mut doc, Command::Replace { object: o }).unwrap();
            assert!(follow_frame(&mut doc, &mut h, &before));
            let new = boxes(&doc);
            assert!(new.len() > old.len(), "less room: pages added");
            for (i, b) in new.iter().enumerate() {
                // (An added page: like the one before it on the same side.)
                let was = if i < old.len() { old[i] } else { old[if i % 2 == 0 { 2 } else { 1 }] };
                let mirrored = facing && i % 2 == 1;
                let want = if mirrored { [was[0] + mm(20.0), was[1] + mm(5.0), was[2], was[3] - mm(40.0)] } else { [was[0], was[1] + mm(5.0), was[2] - mm(20.0), was[3] - mm(40.0)] };
                assert_eq!(*b, want, "page {i}, facing {facing}");
            }
            assert!(h.undo(&mut doc).unwrap());
            assert_eq!((boxes(&doc), doc.pages.len()), (old, pages), "one undo step");
        }
    }

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn add(doc: &mut Document, x: f64, y: f64, w: f64, h: f64, t: &str) -> Id {
        let id = doc.new_id();
        let frame = TextFrame {
            x: mm(x),
            y: mm(y),
            width: mm(w),
            height: mm(h),
            sizing: TextSizing::Fixed,
            valign: Default::default(),
            trim: Default::default(),
            story: Story::plain(t, CharStyle::standard(), ParagraphStyle::standard()),
            flow: Default::default(),
            turn: Default::default(),
        };
        let (parent, index) = (Parent::Page(doc.pages[0].id), doc.pages[0].objects.len());
        Command::Insert { parent, index, object: Object::new(id, ObjectKind::Text(frame)) }.apply(doc).unwrap();
        id
    }

    fn story_of(doc: &Document, id: Id) -> String {
        text(doc, id).unwrap().story.text.clone()
    }

    fn long() -> String {
        vec!["several words to fill the lines"; 40].join(" ")
    }

    #[test]
    fn linking_joins_texts_and_unlinking_loses_nothing() {
        let mut doc = Document::sample_pages(1);
        let mut h = History::new();
        let a = add(&mut doc, 10.0, 10.0, 50.0, 30.0, &long());
        let b = add(&mut doc, 70.0, 10.0, 50.0, 30.0, "own text");
        let c = add(&mut doc, 130.0, 10.0, 50.0, 100.0, "");
        assert_eq!(mark_of(&doc, a), Some(LinkMark::TooLong));
        let step = link(&doc, a, c).unwrap();
        h.execute(&mut doc, step).unwrap();
        assert_eq!((mark_of(&doc, a), flow::chain_of(&doc, c)), (Some(LinkMark::GoesOn), vec![a, c]));
        assert!(link(&doc, a, c).is_none() && link(&doc, c, a).is_none(), "no circles");
        // Between the two; its own text goes to the end.
        let step = link(&doc, a, b).unwrap();
        h.execute(&mut doc, step).unwrap();
        assert_eq!(flow::chain_of(&doc, b), vec![a, b, c]);
        assert_eq!(story_of(&doc, a), format!("{}\nown text", long()));
        let whole = doc.pages.clone();
        // The middle one leaves, then the first.
        let step = unlink(&doc, b).unwrap();
        h.execute(&mut doc, step).unwrap();
        assert_eq!((flow::chain_of(&doc, a), story_of(&doc, b)), (vec![a, c], String::new()));
        let step = unlink(&doc, a).unwrap();
        h.execute(&mut doc, step).unwrap();
        assert_eq!((story_of(&doc, a), story_of(&doc, c)), (String::new(), format!("{}\nown text", long())));
        h.undo(&mut doc).unwrap();
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.pages, whole);
    }

    #[test]
    fn typing_goes_on_through_the_frames_and_pages() {
        let mut doc = Document::sample_pages(1);
        let mut h = History::new();
        let (step, id) = fill_pages(&mut doc, 0).unwrap();
        h.execute(&mut doc, step).unwrap();
        assert_eq!(doc.pages[0].objects[0].id, id, "below everything");
        let mut e = TextEdit::new(&doc, id, 0, false).unwrap();
        for _ in 0..12 {
            e.insert(&mut doc, &mut h, &long());
            e.new_paragraph(&mut doc, &mut h);
        }
        assert!(doc.pages.len() >= 3, "{}", doc.pages.len());
        assert_eq!(document::pages::page_of_object(&doc, e.shown), Some(doc.pages.len() - 1), "the cursor is on the last page");
        // Up from the second page's first line: the first page's last.
        let chain = flow::chain_of(&doc, id);
        let start = text(&doc, chain[1]).unwrap().flow.placed().unwrap().shown.start;
        (e.caret, e.anchor) = (Caret::at(start + 3), start + 3);
        e.find_shown(&doc);
        assert_eq!(e.shown, chain[1]);
        e.move_caret(&doc, CaretMove::Up, false);
        assert_eq!(e.shown, chain[0]);
        e.move_caret(&doc, CaretMove::Down, false);
        assert_eq!((e.shown, e.caret.index), (chain[1], start + 3));
        // A break: the rest starts on the next page; Backspace takes it back.
        let pages = doc.pages.len();
        (e.caret, e.anchor) = (Caret::at(5), 5);
        assert!(e.start_next(&mut doc, &mut h, StartsIn::Page));
        assert_eq!(text(&doc, id).unwrap().flow.placed().unwrap().shown.end, 5);
        assert_eq!(e.shown, chain[1]);
        assert!(doc.pages.len() >= pages);
        e.backspace(&mut doc, &mut h, false);
        assert_eq!(e.shown, id);
        // All text away: one page again, and its frame stays.
        e.select_all(&doc);
        e.delete(&mut doc, &mut h, false);
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(e.shown, id);
    }

    #[test]
    fn wrap_changes_are_joined_while_dragging() {
        let mut doc = Document::sample_pages(1);
        let mut h = History::new();
        let id = doc.pages[0].objects[0].id;
        assert!(change_wrap(&mut doc, &mut h, &[id], WrapChange::Kind(Some(WrapKind::Box)), false));
        assert!(change_wrap(&mut doc, &mut h, &[id], WrapChange::Distance(1, mm(5.0)), false));
        assert!(change_wrap(&mut doc, &mut h, &[id], WrapChange::Distance(1, mm(6.0)), true));
        assert_eq!(wrap_of(&doc, &[id]).unwrap().unwrap().distance[1], mm(6.0));
        h.undo(&mut doc).unwrap();
        assert_eq!(wrap_of(&doc, &[id]).unwrap().unwrap().distance[1], mm(3.0));
        h.undo(&mut doc).unwrap();
        assert_eq!(wrap_of(&doc, &[id]), Some(None));
    }

    #[test]
    fn a_copy_has_the_text_its_frame_shows() {
        let mut doc = Document::sample_pages(1);
        let a = add(&mut doc, 10.0, 10.0, 50.0, 30.0, &long());
        let b = add(&mut doc, 70.0, 10.0, 50.0, 30.0, "");
        link(&doc, a, b).unwrap().apply(&mut doc).unwrap();
        let shown = text(&doc, b).unwrap().flow.placed().unwrap().shown.clone();
        let (c, ids) = crate::clipboard::duplicate(&mut doc, &[b], Default::default()).unwrap();
        c.apply(&mut doc).unwrap();
        assert_eq!(story_of(&doc, ids[0]).trim(), long()[shown].trim());
        assert!(!flow::is_linked(&doc, ids[0]));
    }
}
