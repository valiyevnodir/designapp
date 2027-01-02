//! Text frames whose size follows their text (auto width, auto height) grow
//! from the point chosen in the 3 x 3 grid: with "bottom right" chosen, a
//! longer text or bigger letters grow left and up. Worked out after a change
//! (`History`), as a move that joins the same step, so undo is exact.

use crate::edit::Command;
use crate::model::{for_each_object, Document, Id, Object, ObjectKind};
use crate::text::TextSizing;
use crate::units::Length;

type Point = (Length, Length);

/// Closer than this a point counts as the same one (rounding of a middle).
const SAME: i64 = 2;

#[derive(Debug, Default)]
pub struct Grow {
    /// The point that stays: column and row, 0 to 2 (0, 0 = the top left).
    pub from: (u8, u8),
    /// Where it was for the texts last changed: many small changes (typing)
    /// must not add up their rounding.
    held: Vec<(Id, Point)>,
}

/// The chosen point of a text frame on its page; None for anything that does
/// not change its size by itself, and for page numbers placed by the app. Of a mirrored frame the point that LOOKS
/// like it.
fn point(o: &Object, from: (u8, u8)) -> Option<Point> {
    let ObjectKind::Text(t) = &o.kind else { return None };
    if t.sizing == TextSizing::Fixed || o.auto_number.is_some() {
        return None;
    }
    let side = |v: u8, mirrored: bool| if mirrored { 2 - v.min(2) } else { v.min(2) } as i64;
    let x = t.x.units() * 2 + t.width.units() * side(from.0, t.turn.flip_x);
    let y = t.y.units() * 2 + t.height.units() * side(from.1, t.turn.flip_y);
    let p = kurbo::Point::new(x as f64 / 2.0, y as f64 / 2.0);
    let p = crate::turn::matrix_units(&o.kind).map_or(p, |m| m * p);
    Some((Length::from_units(p.x.round() as i64), Length::from_units(p.y.round() as i64)))
}

impl Grow {
    /// Before a change: the texts it can make grow, and their points as the
    /// change itself wants them.
    pub(crate) fn before(&self, doc: &Document, command: &Command) -> Vec<(Id, Point)> {
        let mut out = Vec::new();
        self.collect(doc, command, &mut out);
        out
    }

    fn collect(&self, doc: &Document, command: &Command, out: &mut Vec<(Id, Point)>) {
        let mut add = |o: &Object| out.extend(point(o, self.from).map(|p| (o.id, p)));
        match command {
            Command::Batch(all) => all.iter().for_each(|c| self.collect(doc, c, out)),
            Command::Replace { object } => for_each_object(std::slice::from_ref(object), &mut add),
            // (A named style can be used anywhere.)
            Command::SetTextStyles { .. } => doc.object_lists().for_each(|l| for_each_object(l, &mut add)),
            _ => {}
        }
    }

    /// After it: those that grew another way are moved. `undo` reverses the
    /// change; the result reverses both.
    pub(crate) fn hold(&mut self, doc: &mut Document, undo: Command, mut points: Vec<(Id, Point)>) -> Command {
        let near = |a: Length, b: Length| (a - b).units().abs() <= SAME;
        for (id, p) in &mut points {
            if let Some((_, h)) = self.held.iter().find(|(i, h)| i == id && near(h.0, p.0) && near(h.1, p.1)) {
                *p = *h;
            }
        }
        let moves: Vec<Command> = points
            .iter()
            .filter_map(|(id, p)| {
                let mut object = doc.find_object(*id)?.clone();
                let now = point(&object, self.from)?;
                let (dx, dy) = (p.0 - now.0, p.1 - now.1);
                if dx.units() == 0 && dy.units() == 0 {
                    return None;
                }
                if let ObjectKind::Text(t) = &mut object.kind {
                    (t.x, t.y) = (t.x + dx, t.y + dy);
                }
                Some(Command::Replace { object })
            })
            .collect();
        self.held = points;
        if moves.is_empty() {
            return undo;
        }
        match Command::Batch(moves).apply(doc) {
            Ok(back) => Command::Batch(vec![back, undo]),
            Err(_) => undo,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;
    use crate::turn::Turn;

    fn set_text(doc: &Document, id: Id, text: &str) -> Command {
        let mut object = doc.find_object(id).unwrap().clone();
        if let ObjectKind::Text(t) = &mut object.kind {
            let style = t.story.runs[0].style.clone();
            t.story = t.story.replace(0..t.story.text.len(), text, &style);
        }
        Command::Replace { object }
    }

    #[test]
    fn growing_text_keeps_the_chosen_point_and_undo_is_exact() {
        for sizing in [TextSizing::AutoWidth, TextSizing::AutoHeight] {
            for turn in [Turn::default(), Turn { angle: 30_000, ..Turn::default() }, Turn { angle: -90_000, flip_x: true, flip_y: false }] {
                for k in 0..9u8 {
                    let from = (k % 3, k / 3);
                    let mut doc = crate::text::sample_document();
                    let mut ids = Vec::new();
                    for_each_object(&doc.pages[0].objects, &mut |o| {
                        if matches!(o.kind, ObjectKind::Text(_)) {
                            ids.push(o.id);
                        }
                    });
                    let id = ids[0];
                    if let ObjectKind::Text(t) = &mut doc.find_object_mut(id).unwrap().kind {
                        (t.sizing, t.turn) = (sizing, turn);
                    }
                    let c = set_text(&doc, id, "One");
                    c.apply(&mut doc).unwrap();
                    let start = doc.clone();
                    let was = point(doc.find_object(id).unwrap(), from).unwrap();
                    let mut h = History::new();
                    h.grow.from = from;
                    let mut text = String::from("One");
                    for i in 0..60 {
                        text.push_str(if i % 9 == 8 { " and\n" } else { " mor" });
                        let c = set_text(&doc, id, &text);
                        if i == 0 { h.execute(&mut doc, c).unwrap() } else { h.execute_joined(&mut doc, c).unwrap() }
                    }
                    let now = point(doc.find_object(id).unwrap(), from).unwrap();
                    let off = (now.0 - was.0).units().abs().max((now.1 - was.1).units().abs());
                    assert!(off <= SAME, "{sizing:?} {turn:?} {from:?}: {off}");
                    let end = doc.clone();
                    assert!(h.undo(&mut doc).unwrap());
                    assert!(doc.pages == start.pages, "one undo takes it all back");
                    h.redo(&mut doc).unwrap();
                    assert!(doc.pages == end.pages);
                }
            }
        }
    }

    #[test]
    fn a_fixed_frame_and_a_moved_one_stay_where_they_are_put() {
        let mut doc = crate::text::sample_document();
        let mut h = History::new();
        h.grow.from = (2, 2);
        let ids: Vec<Id> = doc.pages[0].objects.iter().filter(|o| matches!(o.kind, ObjectKind::Text(_))).map(|o| o.id).collect();
        for id in ids {
            let mut object = doc.find_object(id).unwrap().clone();
            if let ObjectKind::Text(t) = &mut object.kind {
                (t.x, t.y) = (t.x + Length::from_mm(3.0), t.y + Length::from_mm(4.0));
            }
            h.execute(&mut doc, Command::Replace { object: object.clone() }).unwrap();
            assert_eq!(doc.find_object(id), Some(&object));
        }
    }
}
