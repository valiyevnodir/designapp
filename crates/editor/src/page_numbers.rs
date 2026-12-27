//! The "Page numbers" part of the right panel while a master is edited
//! (Step 21c-3): switch the master's page numbers on and off, choose their
//! place and their words. The frames themselves are placed by
//! `document::numbers`. Everything applies to all sides the master shows;
//! each change is one undo step.

use document::edit::{Command, Parent};
use document::model::{Document, Id, Object, ObjectKind, Page};
use document::numbers::{self, Across, AutoNumber};
use document::styles;
use document::text::{Story, TextFrame, TextSizing, VerticalAlign, VerticalTrim};
use document::units::Length;

/// What the panel shows (of the first number found).
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// Moved by hand: the edge it is closer to.
    pub bottom: bool,
    /// Moved by hand: as last chosen.
    pub across: Across,
    pub distance: Length,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Bottom(bool),
    Across(Across),
    /// None: the middle of the margin.
    Distance(Option<Length>),
    Text(String),
}

/// The pages holding the sides the edited master shows.
fn sides(doc: &Document) -> Vec<&Page> {
    let Some(m) = doc.editing.as_ref().and_then(|e| doc.master(e.master)) else { return Vec::new() };
    let ids: Vec<Id> = if m.one_page { vec![m.single().id] } else { vec![m.left.id, m.right.id] };
    ids.into_iter().filter_map(|id| doc.all_pages().find(|p| p.id == id)).collect()
}

fn found(doc: &Document) -> Vec<(&Page, &Object)> {
    sides(doc).into_iter().flat_map(|p| p.objects.iter().filter(|o| o.auto_number.is_some()).map(move |o| (p, o))).collect()
}

/// None: the edited master has no automatic page numbers.
pub fn read(doc: &Document) -> Option<State> {
    let all = found(doc);
    // The side in view may hide the other one (facing pages off).
    let &(page, o) = all.iter().find(|(p, _)| doc.pages.iter().any(|q| q.id == p.id)).or(all.first())?;
    let (ObjectKind::Text(t), Some(a)) = (&o.kind, o.auto_number) else { return None };
    let (bottom, distance) = numbers::place_now(doc, page, o)?;
    Some(State {
        bottom,
        across: a.across,
        distance,
        text: t.story.text.clone(),
    })
}

/// Page numbers on (with these words, at the bottom: outside with facing
/// pages, else in the middle) or off.
pub fn show(doc: &mut Document, on: bool, text: &str) -> Option<Command> {
    let there: Vec<Id> = found(doc).iter().map(|(_, o)| o.id).collect();
    if !on {
        return (!there.is_empty()).then(|| Command::Batch(there.into_iter().map(|id| Command::Delete { id }).collect()));
    }
    let places: Vec<(Id, usize)> = sides(doc).iter().map(|p| (p.id, p.objects.len())).collect();
    if !there.is_empty() || places.is_empty() {
        return None;
    }
    let mut commands = Vec::new();
    let ready = styles::page_number_style();
    let mut all = doc.text_styles.clone();
    let style = match all.iter().find(|s| s.id == ready.id || s.name == ready.name) {
        Some(s) => s.id.clone(),
        None => {
            all.push(ready.clone());
            commands.push(Command::SetTextStyles { styles: all.clone() });
            ready.id
        }
    };
    let mut look = styles::look_in(&all, &style);
    look.para.style = Some(style);
    let across = if doc.facing_pages { Across::Outside } else { Across::Center };
    for (page, index) in places {
        let zero = Length::from_units(0);
        let frame = TextFrame {
            flow: Default::default(), x: zero,
            y: zero,
            width: Length::from_mm(50.0),
            height: Length::from_mm(5.0),
            sizing: TextSizing::AutoHeight,
            valign: VerticalAlign::Top,
            trim: VerticalTrim::Standard,
            story: Story::plain(text, look.chars.clone(), look.para.clone()),
            turn: Default::default(),
        };
        let mut object = Object::new(doc.new_id(), ObjectKind::Text(frame));
        object.auto_number = Some(AutoNumber { bottom: true, across, distance: None, placed: None });
        commands.push(Command::Insert { parent: Parent::Page(page), index, object });
    }
    Some(Command::Batch(commands))
}

/// Change the place or the words. Choosing a place also takes numbers moved
/// by hand back to an automatic place, from what the panel shows: the edge
/// they are closer to and their distance from it.
pub fn change(doc: &Document, change: &Change) -> Option<Command> {
    let mut commands = Vec::new();
    for (page, o) in found(doc) {
        let mut new = o.clone();
        let (ObjectKind::Text(t), Some(a)) = (&mut new.kind, &mut new.auto_number) else { continue };
        match change {
            Change::Text(text) => {
                let (Some(run), Some(para)) = (t.story.runs.first(), t.story.paragraphs.first()) else { continue };
                t.story = Story::plain(text, run.style.clone(), para.clone());
            }
            place => {
                let by_hand = !numbers::is_automatic(o);
                if by_hand && a.placed.is_some_and(|p| p.y != t.y) {
                    if let Some((bottom, distance)) = numbers::place_now(doc, page, o) {
                        a.bottom = bottom;
                        a.distance = Some(distance);
                    }
                }
                match *place {
                    Change::Bottom(b) => a.bottom = b,
                    Change::Across(x) => a.across = x,
                    Change::Distance(d) => a.distance = d,
                    Change::Text(_) => {}
                }
                if by_hand {
                    t.sizing = TextSizing::AutoHeight;
                    t.turn = Default::default();
                    a.placed = None;
                }
            }
        }
        if new != *o {
            commands.push(Command::Replace { object: new });
        }
    }
    (!commands.is_empty()).then_some(Command::Batch(commands))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::masters::{self, Sides};
    use document::history::History;
    use document::text::{TextAlign, PAGE_COUNT, PAGE_NUMBER};

    fn mm(v: f64) -> Length {
        Length::from_mm(v)
    }

    fn frame(o: &Object) -> &TextFrame {
        match &o.kind {
            ObjectKind::Text(t) => t,
            _ => panic!("not text"),
        }
    }

    /// Three facing pages using a one-page master, which is being edited.
    fn edited() -> (Document, History, Id) {
        let mut doc = Document::new();
        let size = doc.page_size;
        for _ in 0..3 {
            doc.add_page(size.width, size.height);
        }
        doc.facing_pages = true;
        doc.margins.inside = mm(30.0);
        doc.margins.outside = mm(10.0);
        let mut history = History::default();
        let (c, id) = masters::new_master(&mut doc, true);
        history.execute(&mut doc, c).unwrap();
        for i in 0..3 {
            let c = masters::set_master(&doc, i, Some(id)).unwrap();
            history.execute(&mut doc, c).unwrap();
        }
        assert!(doc.start_editing(id));
        (doc, history, id)
    }

    fn run(doc: &mut Document, history: &mut History, c: Option<Command>) {
        history.execute(doc, c.unwrap()).unwrap();
    }

    #[test]
    fn numbers_sit_outside_on_both_sides_and_follow_margins_and_page_size() {
        let (mut doc, mut history, _) = edited();
        assert_eq!(read(&doc), None);
        let c = show(&mut doc, true, &PAGE_NUMBER.to_string());
        run(&mut doc, &mut history, c);
        let s = read(&doc).unwrap();
        assert_eq!((s.bottom, s.across), (true, Across::Outside));
        assert!(doc.text_styles.iter().any(|s| s.name == "Page number"));
        doc.leave_editing();
        // A right page: right edge at the outside margin; a left page: left.
        let right = frame(&doc.master_objects(0)[0]).clone();
        let left = frame(&doc.master_objects(1)[0]).clone();
        assert_eq!((right.x, right.width, right.story.paragraphs[0].align), (mm(30.0), mm(170.0), TextAlign::Right));
        assert_eq!((left.x, left.width, left.story.paragraphs[0].align), (mm(10.0), mm(170.0), TextAlign::Left));
        assert_eq!(left.y, right.y);
        // In the middle of the bottom margin.
        // (the digits, not the box; the trim makes no difference).
        assert_eq!(right.trim, VerticalTrim::Standard);
        let l = document::text::layout(&doc, &right);
        let below = (doc.page_size.height - right.y).to_pt() - l.last_baseline as f64;
        let above = (right.y - (doc.page_size.height - doc.margins.bottom)).to_pt() + l.cap_top as f64;
        assert!((below - above).abs() < 0.001, "{below} {above}");
        let mut trimmed = doc.clone();
        let id = trimmed.masters[0].right.objects[0].id;
        if let Some(Object { kind: ObjectKind::Text(t), .. }) = trimmed.find_master_object_mut(id) {
            t.trim = VerticalTrim::CapToBaseline;
        }
        numbers::place_all(&mut trimmed);
        let t = frame(&trimmed.master_objects(0)[0]).clone();
        assert!((t.y.to_pt() - right.y.to_pt() - l.cap_top as f64).abs() < 0.001);
        // Saved, read back, and the same.
        let back = document::load::from_pdf_bytes(&document::pdf::to_pdf_bytes(&doc).unwrap()).unwrap();
        assert_eq!(back.masters, doc.masters);
        // The bottom margin and the page size change: it follows; undo is exact.
        let before = doc.clone();
        let mut m = doc.margins;
        m.bottom = mm(40.0);
        run(&mut doc, &mut history, Some(Command::SetMargins { page: None, margins: Some(m) }));
        let moved = frame(&doc.master_objects(0)[0]).clone();
        assert!(moved.y < right.y);
        history.undo(&mut doc).unwrap();
        assert_eq!(doc.masters, before.masters);
        let a5 = document::model::Size { width: mm(148.5), height: mm(210.0) };
        run(&mut doc, &mut history, Some(Command::SetDocumentPageSize { size: a5 }));
        let small = frame(&doc.master_objects(0)[0]).clone();
        assert_eq!(small.width, mm(108.5));
        assert!(small.y + small.height < mm(210.0) && small.y > mm(195.0));
        history.undo(&mut doc).unwrap();
        assert_eq!(doc.masters, before.masters);
        // Detached from a left page it stays where that page showed it.
        let c = masters::detach(&mut doc, 1).unwrap();
        run(&mut doc, &mut history, Some(c));
        let own = &doc.pages[1].objects[0];
        assert_eq!((frame(own).x, own.auto_number), (left.x, None));
    }

    #[test]
    fn a_number_moved_by_hand_stays_until_a_place_is_chosen() {
        let (mut doc, mut history, _) = edited();
        let c = show(&mut doc, true, &PAGE_NUMBER.to_string());
        run(&mut doc, &mut history, c);
        let o = doc.pages[0].objects[0].clone();
        let was = read(&doc).unwrap().distance;
        run(&mut doc, &mut history, Some(Command::Move { ids: vec![o.id], dx: mm(-7.0), dy: mm(-20.0) }));
        let hand = frame(&doc.pages[0].objects[0]).clone();
        assert_eq!(hand.x, frame(&o).x - mm(7.0));
        // Recognized: still near the bottom, 20 mm higher; across as chosen.
        let s = read(&doc).unwrap();
        assert_eq!((s.bottom, s.across), (true, Across::Outside));
        assert_eq!(s.distance, was + mm(20.0));
        // Dragged into the upper half: the top.
        let mut up = doc.clone();
        Command::Move { ids: vec![o.id], dx: mm(0.0), dy: mm(-200.0) }.apply(&mut up).unwrap();
        assert!(!read(&up).unwrap().bottom);
        // A place across chosen: back in line, at the height it was given.
        let mut back = doc.clone();
        change(&back, &Change::Across(Across::Outside)).unwrap().apply(&mut back).unwrap();
        assert_eq!((frame(&back.pages[0].objects[0]).x, read(&back).unwrap().distance), (frame(&o).x, s.distance));
        let m = document::model::Margins::all(mm(25.0));
        run(&mut doc, &mut history, Some(Command::SetMargins { page: None, margins: Some(m) }));
        assert_eq!(frame(&doc.pages[0].objects[0]).y, hand.y);
        // Other words keep the place; a place chosen brings it back.
        let words = format!("Page {PAGE_NUMBER} of {PAGE_COUNT}");
        let c = change(&doc, &Change::Text(words.clone()));
        run(&mut doc, &mut history, c);
        assert_eq!((frame(&doc.pages[0].objects[0]).x, read(&doc).unwrap().text), (hand.x, words));
        let c = change(&doc, &Change::Bottom(false));
        run(&mut doc, &mut history, c);
        let c = change(&doc, &Change::Across(Across::Center));
        run(&mut doc, &mut history, c);
        let c = change(&doc, &Change::Distance(Some(mm(8.0))));
        run(&mut doc, &mut history, c);
        let t = frame(&doc.pages[0].objects[0]);
        assert_eq!((t.x, t.story.paragraphs[0].align), (mm(25.0), TextAlign::Center));
        assert_eq!(read(&doc).unwrap().distance, mm(8.0));
        // Off: gone.
        let c = show(&mut doc, false, "");
        run(&mut doc, &mut history, c);
        assert!(doc.pages[0].objects.is_empty());
        while history.can_undo() {
            history.undo(&mut doc).unwrap();
        }
        assert!(doc.saved_form().masters.is_empty());
    }

    #[test]
    fn a_two_page_master_gets_a_number_on_each_side() {
        let (mut doc, mut history, id) = edited();
        let c = show(&mut doc, true, &PAGE_NUMBER.to_string());
        run(&mut doc, &mut history, c);
        let c = masters::set_sides(&mut doc, id, Sides::Two);
        doc.leave_editing();
        run(&mut doc, &mut history, c);
        let m = doc.master(id).unwrap();
        assert_eq!(frame(&m.left.objects[0]).x, mm(10.0));
        assert_eq!(frame(&m.left.objects[0]).story.paragraphs[0].align, TextAlign::Left);
        assert_eq!(frame(&m.right.objects[0]).x, mm(30.0));
        assert!(doc.start_editing(id));
        let c = change(&doc, &Change::Across(Across::Inside));
        run(&mut doc, &mut history, c);
        assert_eq!(frame(&doc.pages[0].objects[0]).story.paragraphs[0].align, TextAlign::Right);
        assert_eq!(frame(&doc.pages[1].objects[0]).story.paragraphs[0].align, TextAlign::Left);
    }
}
